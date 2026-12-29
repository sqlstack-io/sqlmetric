# Semantic views

A semantic view is a curated set of metrics and dimensions. `--view sales` asks one: its default
filters apply, `--metrics` and `--group-by` may name only its metrics and dimensions, and without
them it reads all of them, as MetricFlow's `mf query --saved-query` does. `--group-by` without
`--metrics` lists the dimensions' values: the groups where one of the view's metrics has a value, under
its default filters and `rls`, so a caller sees only values it could see in a grouped query.

`--sql` asks a view in SQL instead, such as
`--sql "SELECT order__channel, orders.revenue FROM sales WHERE order__status = 'returned' GROUP BY 1"`:
it selects metrics and dimensions by name and groups by every dimension it selects. `ORDER BY`
takes selected names or positions, each with `DESC` for largest first, and `LIMIT` keeps the first
rows, as `--order` and `--limit` do.

## Row-level rules

A view's `rls` rules restrict every query of it to the caller's rows, and no filter or query form
removes them:

```toml
[semantic_view.regional_sales]
metrics = ["orders.revenue"]
dimensions = ["metric_time", "customer__region__region_name"]
rls = ["customer__region__region_name = @@CTX:region"]
```

`@@CTX:region` reads the caller context, which `--context region=EMEA` sets on the command line.
The value is bound as a literal of its type: text is quoted, and a JSON number or boolean such as
`--context store_id=12` keeps its type, while `--context store_code="12"` stays text. A value is
never read as SQL, and a query that lacks a value its view needs is refused with `SM014`, naming
the value.

A view's query filters by a metric only per row: `--where "order__orders.revenue > 100"` names the
primary entity of the view's one model and one of the view's metrics with a value on each row: a
`sum`, `sum_boolean`, `count`, `average`, `min` or `max` metric, or a `count_distinct` of the
model's primary key, whose value on a row its own filter drops is NULL. Such a filter reads each row's own value,
so the view's `rls` and default filters still decide which rows are read, and a row they hide
neither matches nor changes the answer. Every other metric filter, such as
`customer__orders.order_count >= 3`, is refused in a view's query, since it would aggregate rows the
view's rules hide.

## Exports

A view with an `export`, such as `export = { materialized = "table", schema = "bi_exports" }`,
can be written to the warehouse as a table or view. `compile --view sales --export`
prints the statements that write it: `CREATE SCHEMA IF NOT EXISTS`, then `CREATE OR REPLACE TABLE
"bi_exports"."sales" AS` (or `VIEW`) over the whole view, its metrics by its dimensions after its
default filters. `--json` also lists the relations the export reads, which a scheduler rebuilds it
after.

`SM016` refuses a view without an export, a view whose `rls` rules or default filters read
`@@CTX`, which no exported relation can apply per caller, and an export that would replace a
relation the project reads. A MetricFlow saved query's export is read the same way and named by
its alias, or else by its export's name.

## Answering agents over MCP

`sqlmetric dev` and `sqlmetric serve` answer MCP clients, such as AI agents, at `/mcp`. Both offer
three tools over the views a caller may read:

| Tool | Argument | Answer |
| --- | --- | --- |
| `search_metrics` | `query` | The views, metrics and dimensions whose name, label or description contains the query. |
| `describe_view` | `view` | A view's metrics and dimensions with their types, and the grains of its metric time. |
| `query_metrics` | `sql` | The columns and up to 1000 rows of one semantic SQL query, answered as `--sql` answers it with the caller's context. |

`query_metrics` takes the same semantic SQL as `--sql`, such as
`SELECT order__channel, orders.revenue FROM sales GROUP BY 1`, so a view's `rls` and default
filters apply. It refuses anything else, such as `SUM(orders.revenue)` or a join, naming the part it
refuses and showing the form it takes. Each value comes back as text.

### On your own machine

```bash
sqlmetric dev --target shop.duckdb
```

`sqlmetric dev` needs no sign-in and listens only on loopback, at `http://127.0.0.1:5433/mcp`
unless `--port` says otherwise. It answers only a request whose `Host`, and `Origin` when there is
one, name this machine, so a web page from elsewhere cannot reach it. `--context region=EMEA` sets
the caller context for every request; a view whose `rls` reads a value the context lacks is left
out, with a warning naming it.

### For other people

`sqlmetric serve` answers at `--http`, over HTTP, or HTTPS with a certificate. Each request signs
in with a bearer token and sees the views its own caller context allows:

```bash
sqlmetric serve --target shop.duckdb --tokens tokens.toml --http 127.0.0.1:8080
```

The tokens file names each caller under the SHA-256 of its token, in hex, so the file never holds a
token. `context` is the caller context `@@CTX` reads, as `--context` sets it on the command line;
its values are text, whole numbers or booleans:

```toml
# printf %s "$TOKEN" | sha256sum
[tokens.9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08]
name = "emea-analysts"
context = { region = "EMEA" }
```

A request sends its token as `Authorization: Bearer <token>`; one without a caller's token is
refused with 401. Each caller lists only its own views: a view whose `rls` reads a value its
context lacks is left out for that caller. The server prints callers by name, never by token or
hash.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--target FILE` | required | The DuckDB database holding the project's relations, opened read-only. |
| `--tokens FILE` | required | The callers who may sign in. |
| `--http ADDRESS:PORT` | required | Where MCP clients are answered, at `/mcp`, such as `127.0.0.1:8080`. |
| `--tls-cert FILE`, `--tls-key FILE` | none | The PEM certificate chain and key. With them, every request must come over HTTPS. |

- An address other than a loopback address is refused without `--tls-cert` and `--tls-key`, since
  tokens would cross the network in the clear.
- The tokens file is read at startup; restart the server after changing it.

### Caching answers

`dev` and `serve` keep each answer in a result cache, so an identical query is read from it until
the target's data changes. Callers with different contexts never share an entry.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--no-cache` | off | Answer every query from the target. |
| `--cache-dir DIR` | `sqlmetric` in the user's cache directory, such as `~/.cache/sqlmetric` | Where the cache keeps its Parquet files. |
| `--cache-size MB` | 1024 | The most megabytes kept; the least recently read answers go first. |
| `--cache-ttl SECONDS` | none | How long an answer stays after it is written. |

### Following a SQLBuild project

`serve` can read the project from a SQLBuild server instead of the project directory, so requests
after a new snapshot read its views without a restart:

```bash
SQLMETRIC_SQB_KEY=... sqlmetric serve --target shop.duckdb --tokens tokens.toml \
  --http 127.0.0.1:8080 --sqb-server https://sqb.example.com --location LOCATION_ID --sqb-target prod
```

It reads the semantic layer `--sqb-target`'s current snapshot published at `--location`, again every
`--follow-seconds` (30 by default), signing in with the service-account key in `SQLMETRIC_SQB_KEY`.

### Signing in through OAuth

To let MCP clients sign in through OAuth, add an `[oauth]` table naming the authorization server whose
access tokens the server accepts:

```toml
[oauth]
issuer = "https://auth.example.com/"
resource = "https://metrics.example.com/mcp"
jwks_uri = "https://auth.example.com/.well-known/jwks.json"

[oauth.context]
region = "region"
```

The server then publishes its protected resource metadata at
`/.well-known/oauth-protected-resource/mcp`, which points clients to the issuer. An access token
signs in when the issuer signed it with a key published at `jwks_uri`, its `iss` is the issuer, its
`aud` holds `resource`, and it has not expired. Its `sub` claim names the caller, or the claim
`name_claim` names, and `[oauth.context]` names the claim each context key is read from. A token
missing one of these claims is refused.

- The token's algorithm must be one its signing key is for. Symmetric keys and `none` are refused.
- When a token names a key the server has not seen, it fetches the keys again, at most once every
  10 seconds, so a rotated key signs in without a restart.
- A tokens file with an `[oauth]` table may name no caller under `[tokens]`.
