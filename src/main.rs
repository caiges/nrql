use anyhow::{Context, Result};
use clap::Parser;
use colored::Colorize;
use serde::{Deserialize, Serialize};

#[derive(Parser, Debug)]
#[command(name = "nrql")]
#[command(about = "Execute NRQL queries against New Relic", long_about = None)]
struct Args {
    /// New Relic API key
    #[arg(short = 'k', long, env = "NEW_RELIC_API_KEY")]
    api_key: String,

    /// New Relic account ID
    #[arg(short = 'a', long, env = "NEW_RELIC_ACCOUNT_ID")]
    account_id: String,

    /// NRQL query to execute
    query: String,

    /// Output format: table, json, csv
    #[arg(short = 'o', long, default_value = "table")]
    output: OutputFormat,
}

#[derive(Debug, Clone, clap::ValueEnum)]
enum OutputFormat {
    Table,
    Json,
    Csv,
    Text,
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

    async fn query(&self, nrql: &str) -> Result<Vec<serde_json::Value>> {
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

fn get_columns(results: &[serde_json::Value]) -> Vec<String> {
    let mut columns = std::collections::HashSet::new();
    for row in results {
        if let Some(obj) = row.as_object() {
            for key in obj.keys() {
                columns.insert(key.clone());
            }
        }
    }
    let mut cols: Vec<String> = columns.into_iter().collect();
    cols.sort();
    // Move common columns to front
    let priority = ["timestamp", "name", "message", "level"];
    for p in priority.iter().rev() {
        if let Some(pos) = cols.iter().position(|x| x == *p) {
            let col = cols.remove(pos);
            cols.insert(0, col);
        }
    }
    cols
}

fn format_value(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "".to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        _ => value.to_string(),
    }
}

fn print_table(results: &[serde_json::Value]) {
    if results.is_empty() {
        println!("No results.");
        return;
    }

    let columns = get_columns(results);
    if columns.is_empty() {
        println!(
            "{}",
            serde_json::to_string_pretty(results).unwrap_or_default()
        );
        return;
    }

    // Calculate column widths
    let mut widths: Vec<usize> = columns.iter().map(|c| c.len()).collect();
    for row in results {
        if let Some(obj) = row.as_object() {
            for (i, col) in columns.iter().enumerate() {
                if let Some(val) = obj.get(col) {
                    let len = format_value(val).chars().count();
                    widths[i] = widths[i].max(len.min(50)); // Cap at 50 chars
                }
            }
        }
    }

    // Print header
    let header: Vec<String> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{:width$}", c, width = widths[i]))
        .collect();
    println!("{}", header.join(" | ").bold());

    // Print separator
    let sep: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
    println!("{}", sep.join("-+-"));

    // Print rows
    for row in results {
        if let Some(obj) = row.as_object() {
            let cells: Vec<String> = columns
                .iter()
                .enumerate()
                .map(|(i, col)| {
                    let val = obj.get(col).map(format_value).unwrap_or_default();
                    let truncated: String = val.chars().take(50).collect();
                    format!("{:width$}", truncated, width = widths[i])
                })
                .collect();
            println!("{}", cells.join(" | "));
        }
    }

    println!();
    println!("{}", format!("{} rows", results.len()).dimmed());
}

fn print_csv(results: &[serde_json::Value]) {
    if results.is_empty() {
        return;
    }

    let columns = get_columns(results);

    // Print header
    println!("{}", columns.join(","));

    // Print rows
    for row in results {
        if let Some(obj) = row.as_object() {
            let cells: Vec<String> = columns
                .iter()
                .map(|col| {
                    let val = obj.get(col).map(format_value).unwrap_or_default();
                    // Escape CSV values
                    if val.contains(',') || val.contains('"') || val.contains('\n') {
                        format!("\"{}\"", val.replace('"', "\"\""))
                    } else {
                        val
                    }
                })
                .collect();
            println!("{}", cells.join(","));
        }
    }
}

fn print_text(results: &[serde_json::Value]) {
    if results.is_empty() {
        println!("No results.");
        return;
    }

    for (i, row) in results.iter().enumerate() {
        if i > 0 {
            println!();
        }
        if let Some(obj) = row.as_object() {
            for (key, value) in obj {
                let formatted = format_value(value);
                println!("{}: {}", key.bold(), formatted);
            }
        } else {
            println!("{}", format_value(row));
        }
    }

    eprintln!();
    eprintln!("{}", format!("{} rows", results.len()).dimmed());
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let client = NewRelicClient::new(args.api_key, args.account_id);

    eprintln!("{}", format!("Executing: {}", args.query).dimmed());

    let results = client.query(&args.query).await?;

    match args.output {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&results)?);
        }
        OutputFormat::Csv => {
            print_csv(&results);
        }
        OutputFormat::Table => {
            print_table(&results);
        }
        OutputFormat::Text => {
            print_text(&results);
        }
    }

    Ok(())
}
