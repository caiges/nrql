use anyhow::{Context, Result};
use chrono::DateTime;
use clap::Parser;
use colored::Colorize;
use serde::{Deserialize, Serialize};

#[derive(Parser, Debug)]
#[command(name = "nrlogs")]
#[command(about = "Query logs from New Relic", long_about = None)]
struct Args {
    /// New Relic API key
    #[arg(short = 'k', long, env = "NEW_RELIC_API_KEY")]
    api_key: String,

    /// New Relic account ID
    #[arg(short = 'a', long, env = "NEW_RELIC_ACCOUNT_ID")]
    account_id: String,

    /// NRQL query or log filter (e.g., "level:error" or full NRQL)
    #[arg(short = 'q', long)]
    query: String,

    /// Time range in minutes (default: 60)
    #[arg(short = 't', long, default_value = "60")]
    time_range: u32,

    /// Maximum number of results (default: 100)
    #[arg(short = 'l', long, default_value = "100")]
    limit: u32,

    /// Output format: text, json
    #[arg(short = 'o', long, default_value = "text")]
    output: String,
}

#[derive(Debug, Serialize)]
struct GraphQLRequest {
    query: String,
    variables: serde_json::Value,
}

#[derive(Debug, Deserialize)]
struct GraphQLResponse {
    data: Option<ResponseData>,
    errors: Option<Vec<GraphQLError>>,
}

#[derive(Debug, Deserialize)]
struct GraphQLError {
    message: String,
}

#[derive(Debug, Deserialize)]
struct ResponseData {
    actor: Actor,
}

#[derive(Debug, Deserialize)]
struct Actor {
    account: Account,
}

#[derive(Debug, Deserialize)]
struct Account {
    nrql: NrqlResult,
}

#[derive(Debug, Deserialize)]
struct NrqlResult {
    results: Vec<serde_json::Value>,
}

struct NewRelicClient {
    client: reqwest::Client,
    api_key: String,
    account_id: String,
}

impl NewRelicClient {
    fn new(api_key: String, account_id: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            api_key,
            account_id,
        }
    }

    async fn query_logs(&self, nrql: &str) -> Result<Vec<serde_json::Value>> {
        let graphql_query = r#"
            query($accountId: Int!, $nrql: Nrql!) {
                actor {
                    account(id: $accountId) {
                        nrql(query: $nrql) {
                            results
                        }
                    }
                }
            }
        "#;

        let account_id: i64 = self
            .account_id
            .parse()
            .context("Invalid account ID - must be a number")?;

        let request = GraphQLRequest {
            query: graphql_query.to_string(),
            variables: serde_json::json!({
                "accountId": account_id,
                "nrql": nrql
            }),
        };

        let response = self
            .client
            .post("https://api.newrelic.com/graphql")
            .header("Content-Type", "application/json")
            .header("API-Key", &self.api_key)
            .json(&request)
            .send()
            .await
            .context("Failed to send request to New Relic API")?;

        let status = response.status();
        if !status.is_success() {
            let error_text = response.text().await.unwrap_or_default();
            anyhow::bail!("API request failed with status {}: {}", status, error_text);
        }

        let graphql_response: GraphQLResponse = response
            .json()
            .await
            .context("Failed to parse API response")?;

        if let Some(errors) = graphql_response.errors {
            let error_messages: Vec<String> = errors.iter().map(|e| e.message.clone()).collect();
            anyhow::bail!("GraphQL errors: {}", error_messages.join(", "));
        }

        let results = graphql_response
            .data
            .context("No data in response")?
            .actor
            .account
            .nrql
            .results;

        Ok(results)
    }
}

fn build_nrql_query(filter: &str, time_range: u32, limit: u32) -> String {
    // If it looks like a full NRQL query, use it as-is
    if filter.to_uppercase().contains("SELECT") {
        return filter.to_string();
    }

    // Otherwise, build a log query with the filter as a WHERE clause
    let where_clause = if filter.is_empty() {
        String::new()
    } else {
        format!("WHERE message LIKE '%{}%' OR log_summary LIKE '%{}%'", filter, filter)
    };

    format!(
        "SELECT timestamp, message, level, log_summary FROM Log {} SINCE {} minutes ago LIMIT {}",
        where_clause, time_range, limit
    )
}

fn format_timestamp(value: &serde_json::Value) -> String {
    if let Some(ts) = value.as_i64() {
        // New Relic timestamps are in milliseconds
        if let Some(dt) = DateTime::from_timestamp_millis(ts) {
            return dt.format("%Y-%m-%d %H:%M:%S UTC").to_string();
        }
    }
    value.to_string()
}

fn print_log_entry(entry: &serde_json::Value) {
    let timestamp = entry
        .get("timestamp")
        .map(format_timestamp)
        .unwrap_or_else(|| "N/A".to_string());

    let level = entry
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("INFO");

    let message = entry
        .get("message")
        .or_else(|| entry.get("log_summary"))
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| {
            // If no message field, show the whole entry
            ""
        });

    let level_colored = match level.to_uppercase().as_str() {
        "ERROR" => level.red().bold(),
        "WARN" | "WARNING" => level.yellow(),
        "DEBUG" => level.blue(),
        "TRACE" => level.dimmed(),
        _ => level.green(),
    };

    if message.is_empty() {
        // Print the whole entry as JSON if no message found
        println!(
            "{} [{}] {}",
            timestamp.dimmed(),
            level_colored,
            serde_json::to_string_pretty(entry).unwrap_or_default()
        );
    } else {
        println!("{} [{}] {}", timestamp.dimmed(), level_colored, message);
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let client = NewRelicClient::new(args.api_key, args.account_id);

    let nrql = build_nrql_query(&args.query, args.time_range, args.limit);

    eprintln!("{}", format!("Executing NRQL: {}", nrql).dimmed());

    let results = client.query_logs(&nrql).await?;

    if results.is_empty() {
        println!("No logs found matching your query.");
        return Ok(());
    }

    match args.output.as_str() {
        "json" => {
            println!("{}", serde_json::to_string_pretty(&results)?);
        }
        _ => {
            println!(
                "{}",
                format!("Found {} log entries:", results.len()).green()
            );
            println!();
            for entry in &results {
                print_log_entry(entry);
            }
        }
    }

    Ok(())
}
