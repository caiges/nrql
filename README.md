# nrlogs

A CLI tool for querying logs from New Relic using the NerdGraph API.

## Installation

```bash
cargo build --release
# Binary will be at target/release/nrlogs
```

## Usage

```bash
# Set credentials via environment variables
export NEW_RELIC_API_KEY="your-api-key"
export NEW_RELIC_ACCOUNT_ID="your-account-id"

# Simple text filter (searches message and log_summary fields)
nrlogs -q "error"

# Full NRQL query
nrlogs -q "SELECT * FROM Log WHERE level = 'ERROR' SINCE 1 hour ago"

# Custom time range and limit
nrlogs -q "timeout" -t 120 -l 50

# JSON output
nrlogs -q "error" -o json
```

## Options

| Option | Short | Environment Variable | Description |
|--------|-------|---------------------|-------------|
| `--api-key` | `-k` | `NEW_RELIC_API_KEY` | New Relic API key |
| `--account-id` | `-a` | `NEW_RELIC_ACCOUNT_ID` | New Relic account ID |
| `--query` | `-q` | | Log filter or NRQL query |
| `--time-range` | `-t` | | Time range in minutes (default: 60) |
| `--limit` | `-l` | | Max results (default: 100) |
| `--output` | `-o` | | Output format: `text` or `json` |

## Query Types

**Simple filter** - When the query doesn't contain `SELECT`, it's treated as a text filter:
```bash
nrlogs -q "connection timeout"
# Becomes: SELECT timestamp, message, level, log_summary FROM Log
#          WHERE message LIKE '%connection timeout%' OR log_summary LIKE '%connection timeout%'
#          SINCE 60 minutes ago LIMIT 100
```

**Full NRQL** - Queries containing `SELECT` are passed directly to New Relic:
```bash
nrlogs -q "SELECT * FROM Log WHERE level = 'ERROR' FACET service.name SINCE 1 day ago"
```

## Output

Text output displays logs with color-coded levels:
- **ERROR** - red
- **WARN** - yellow
- **DEBUG** - blue
- **INFO** - green
