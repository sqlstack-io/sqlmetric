# Semantic views

A semantic view is a curated set of metrics and dimensions. `--view sales` asks one: its default
filters apply, `--metrics` and `--group-by` may name only its metrics and dimensions, and without
them it reads all of them, as MetricFlow's `mf query --saved-query` does. `--group-by` without
`--metrics` lists the dimensions' values: the groups where one of the view's metrics has a value, under
its default filters and `rls`, so a caller sees only values it could see in a grouped query.

`--sql` asks a view in SQL instead, such as
`--sql "SELECT order__channel, revenue FROM sales WHERE order__status = 'returned' GROUP BY 1"`:
it selects metrics and dimensions by name and groups by every dimension it selects.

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
can be written to the warehouse for BI tools that read tables. `compile --view sales --export`
prints the statements that write it: `CREATE SCHEMA IF NOT EXISTS`, then `CREATE OR REPLACE TABLE
"bi_exports"."sales" AS` (or `VIEW`) over the whole view, its metrics by its dimensions after its
default filters. `--json` also lists the relations the export reads, which a scheduler rebuilds it
after.

`SM016` refuses a view without an export, a view whose `rls` rules or default filters read
`@@CTX`, which no exported relation can apply per caller, and an export that would replace a
relation the project reads. A MetricFlow saved query's export is read the same way and named by
its alias, or else by its export's name.

## Answering agents over MCP

`sqlmetric dev` and `sqlmetric serve` answer MCP clients, such as AI agents, over HTTP at `/mcp`.
`dev` is for one person's own machine and needs no sign-in; `serve` signs each caller in with a
bearer token and answers other machines over HTTPS.

### On your own machine

```bash
sqlmetric dev --target shop.duckdb --context region=EMEA
```

`sqlmetric dev` needs no sign-in and listens only on loopback: it answers at
`http://127.0.0.1:5433/mcp`, or at the port `--port` names, and takes no address to listen on. Point
your MCP client at that URL as an HTTP server. A request is answered only when its `Host` header,
and its `Origin` header when it has one, name `127.0.0.1`, `localhost` or `[::1]`, so a web page
from another site cannot query it through your browser. To answer other machines, run
`sqlmetric serve`.

`--context` sets the caller context `@@CTX` reads for every request and every tool. A view whose
`rls` reads a value the context lacks is left out, with a warning naming it.

### The tools

| Tool | Argument | Answer |
| --- | --- | --- |
| `search_metrics` | `query` | The views, metrics and dimensions whose name, label or description contains the query; an empty query lists them all. |
| `describe_view` | `view` | A view's metrics and dimensions with their types, and the grains of its metric time. |
| `query_metrics` | `sql` | The columns and rows of one semantic SQL query, up to 1,000 rows, each value as text. |

`query_metrics` takes the same semantic SQL as `sqlmetric query --sql` and answers the same rows,
with the caller's context, so the view's default filters and `rls` apply:

```sql
SELECT orders.channel, orders.revenue FROM sales WHERE metric_time__month >= DATE '2024-01-01' GROUP BY 1
```

It selects metrics and dimensions by name, quoted or not, from one view. Each metric is already
aggregated at the grain of the selected dimensions, so a metric is never wrapped in `SUM` or another
aggregate. `GROUP BY` lists the selected dimensions, by name, by position or as `ALL`, and is left
out when only metrics are selected. `WHERE` filters dimensions with comparisons, `IN`, `BETWEEN`,
`LIKE`, `IS NULL`, `AND`, `OR` and `NOT`. A join, a subquery, `HAVING`, `DISTINCT`, `ORDER BY`,
`LIMIT`, `WITH` or an aggregate is refused, and the refusal names the part and shows the form
`query_metrics` takes. Rows come back sorted by their values.

At most 4 `query_metrics` calls run at once; another is refused until one ends, and a call that
runs past 60 seconds is refused.

### Caching

The server keeps each answer as a Parquet file and reads it back for the same query, so an agent
asking again doesn't re-run the warehouse. An answer is kept per query, caller context and version
of the target's data, so two contexts never share an answer. A rebuild of the DuckDB file is a new
version, and the next query reads the new data. The server opens the target only while a query
runs, so a rebuild can write to it between queries. Answers read within two seconds of a change to
the file are never kept.

Only the DuckDB file and its write-ahead log are versioned. When a view reads data kept outside
them, such as Parquet files or an attached database, a change there isn't seen until the answer
expires: pass `--cache-ttl` or `--no-cache` for such targets.

Answers go to `sqlmetric` in your cache directory (`$XDG_CACHE_HOME`, else `~/.cache`), or to
`--cache-dir`. `--cache-size` caps the cache in megabytes (1024 by default) and removes the least
recently read answers first. `--cache-ttl` drops an answer after that many seconds, and
`--no-cache` answers every query from the target. Problems writing the cache, such as a full disk,
are printed as warnings and don't fail the query.

## Serving signed-in callers

`sqlmetric serve` answers the same tools, but each request signs in with a bearer token and reads
the views its own caller context allows:

```bash
sqlmetric serve --target shop.duckdb --tokens tokens.toml \
  --http 0.0.0.0:8443 --tls-cert server.crt --tls-key server.key
```

The tokens file names each caller under the SHA-256 of its token, in hex, so the file never holds a
token. `context` is the caller context `@@CTX` reads, as `--context` sets it for `dev`; its values
are text, whole numbers or booleans:

```toml
# printf %s "$TOKEN" | sha256sum
[tokens.9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08]
name = "emea-analysts"
context = { region = "EMEA" }
```

A request sends its token as `Authorization: Bearer <token>`; one without a caller's token is
refused with 401. Each caller lists and reads only its own views: a view whose `rls` reads a value
its context lacks is left out for that caller, and the cache keeps each context's answers apart.
The server prints callers by name, never by token or hash.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--http ADDRESS:PORT` | required | Where to answer MCP clients, at `/mcp`. |
| `--tokens FILE` | required | The callers who may sign in. |
| `--tls-cert FILE`, `--tls-key FILE` | none | The PEM certificate chain and key. With them, every request must come over HTTPS. |
| `--sqb-server URL`, `--location ID`, `--sqb-target NAME` | none | Read the project from a SQLBuild server's target, as below. |
| `--follow-seconds SECONDS` | `30` | How often to read the project from `--sqb-server` again. |

`--target` and the cache flags work as they do for `dev`.

**Details**

- An address other than a loopback address is refused without `--tls-cert` and `--tls-key`, since
  tokens would cross the network in the clear.
- The tokens file is read at startup; restart the server after changing it.

### Following a SQLBuild server

Instead of reading the project directory, `sqlmetric serve` can read the semantic layer a SQLBuild
server published for a target, and follow it as the target publishes new snapshots:

```bash
SQLMETRIC_SQB_KEY="$SERVICE_ACCOUNT_KEY" sqlmetric serve --target shop.duckdb --tokens tokens.toml \
  --sqb-server https://sqb.example.com --location "$LOCATION_ID" --sqb-target prod
```

The server signs in to SQLBuild with the service-account key in `SQLMETRIC_SQB_KEY`. The account
needs view on every node of the target. It reads the semantic document of the target's current
snapshot at start, and fails to start when it cannot. It then asks again every `--follow-seconds`,
30 by default, sending back the ETag it holds, so an unchanged snapshot costs one short request.

- When the target publishes a new snapshot, the requests after it read its views.
- When a read fails, or the new semantic layer has errors or leaves every caller without a view,
  the server keeps serving the views it read before, reports why on stderr, and tries again at the
  next read.
- Nothing read from SQLBuild is written to disk.

### Signing in through OAuth

To let clients sign in through OAuth, add an `[oauth]` table naming the authorization server whose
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
- At most 4 `query_metrics` calls run at once; another is refused until one ends.
