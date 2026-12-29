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
primary entity of the view's one model and one of the view's metrics with a value on each row, as
[Reading a view's rows](#reading-a-views-rows) lists them. Such a filter reads each row's own value,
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

## Listing views to SQL clients

`sqlmetric dev --target shop.duckdb` lists the project's semantic views to Postgres clients on
127.0.0.1, at port 5433 unless `--port` says otherwise. Each view is a table in schema `public` of
database `sqlmetric`, and its columns are metric time at each grain the view answers, such as
`metric_time__month`, then its dimensions and its metrics, named as `--sql` names them and typed
as the warehouse returns them. Models and warehouse tables are not listed.

Each release is tested with pgjdbc, the JDBC driver Metabase uses, with SQLAlchemy and psycopg,
which Superset uses, with Npgsql 4.0.17, the .NET driver Power BI Desktop and Excel bundle, with psql,
and with a native Rust Postgres driver: listing tables and columns, plain queries, and prepared queries with bound parameters. In psql, `\l`, `\dt`, `\dt+`, `\d <view>`, `\dT`, `\dn`, `\df` and `\du` work; `\d+` does not yet. The server reports PostgreSQL 17.12, so `\l` needs psql 17 or newer. A
metric whose warehouse type is wider than any Postgres integer, such as DuckDB's `HUGEINT`, is
listed as `numeric`.

Metabase 0.66.3.4 and Superset 6.1.0 run against the server every night and for each minor
release, and their checks fail when a question gets no answer, a count or filter list answers
other values, or a preview answers other rows than the recorded ones, compared by their count and
digest.
Power BI Desktop 2.161.851.0 and Tableau Desktop 2026.3 were run against the server by hand at
those versions.
Every release replays the statements the four tools' default flows sent: connecting, syncing,
Count of rows, a chart's default `COUNT(*)` metric, opening a table and previews of its rows,
grouped charts and filter lists. It also tests Npgsql 4.0.17, the driver Power BI Desktop bundles.
In Power BI Desktop,
connect with the PostgreSQL database connector and load a view in DirectQuery mode: the Navigator
lists the views and their fields, its preview reads a view's first rows, and bar charts, count
cards, slicers and numeric range slicers on a metric answer. Import mode has not been tested. In Tableau
Desktop, connect with the PostgreSQL connector: opening a view lists its fields, its count of
records reads the view's row count, and filter lists and filtered counts answer. Each release also
replays the 7 catalog queries Tableau Desktop sends, from Cube's cubesql tests.

Excel is in beta, since no release has been tested with the app itself: each release tests the
Npgsql 4.0.17 driver it bundles (tables, columns, plain and prepared queries) and replays the 8
catalog queries Excel sends, from cubesql.

A `numeric` value is written with the places PostgreSQL 17 writes it with: `7.0 / 2` reads
`3.5000000000000000`, `'1.50'::numeric` reads `1.50`, and a sum, difference, product, quotient,
`avg`, `round`, `CASE` or `UNION` of such values keeps PostgreSQL's places in each row, in text and
in binary. Where `DISTINCT` or `GROUP BY` puts equal values written with different places in one
row, such as `1.5` and `1.50`, the server writes it with the most places; PostgreSQL writes
whichever it meets first. `min` and `max` over such ties may pick either. `sqrt`, `ln`, `exp` and `power` of a quotient or `avg`, and a quotient
needing more than 40 decimal places, are refused rather than answered at another scale.

When a query joins relations and a condition or column can fail, such as `10 / x`, the server
computes it in its own join order, one of the orders PostgreSQL's planner may pick; an `EXISTS` or
`IN` subquery that PostgreSQL turns into a semi-join counts as a join. PostgreSQL leaves the order
undefined and may skip a condition another order would compute, so the error from such a condition
can differ from the one PostgreSQL raises, or from PostgreSQL answering: the server may raise where
PostgreSQL answers, or answer where it raises. The rows never differ.

The server answers `timestamp with time zone` values in UTC. A session may set another `TimeZone`,
as pgjdbc does from its machine's zone, and every query that reads no such value is answered as
usual; one that casts to, truncates, extracts from or answers a `timestamp with time zone` is refused
until the session sets `TIME ZONE 'UTC'`.

The server signs no one in, so it listens on this machine only. `--context` sets the caller context
for every client. A view whose `rls` reads a value the context lacks is left out, with a warning
naming it. The server refuses every statement but a query, a session setting, a transaction or a
cursor.

A view answers aggregates of its metrics grouped by its dimensions, such as
`SELECT metric_time__month, SUM("orders.revenue") FROM sales GROUP BY 1`. Each such aggregate
becomes one metric query of the view, planned and run as `sqlmetric query --view` would, so the
view's default filters and `rls` apply and the rows are the same. Each group holds one row of each
metric, so an aggregate of a metric returns the metric itself, and a metric takes only the
aggregates that return its own value:

| Metric | Aggregates it takes |
|---|---|
| `min` | `SUM`, `MIN` |
| `max` | `SUM`, `MAX` |
| one with a value on each row of a view of one model, as [Reading a view's rows](#reading-a-views-rows) lists them | `SUM`, `MIN`, `MAX` |
| any other, such as a ratio, a derived metric, or any metric of a view of several models | `SUM` |

BI tools wrap a number in `SUM` by default. `MIN` and `MAX` of a metric with a value on each row,
other than a `min` metric's `MIN` and a `max` metric's `MAX`, read the range of those values on the
view's rows in each group: `MIN("orders.revenue")` on `sales` is the smallest order's revenue.
Tableau's range filter on "All values" and Power BI's numeric range slicer read that range, then
filter with a `WHERE` on the metric.
A `WHERE` on such a metric keeps the rows whose value it holds for before any metric is computed,
so `SELECT SUM("orders.average_order_value") FROM sales WHERE "orders.revenue" BETWEEN 100 AND 300`
reads the average order value of the orders between 100 and 300. A row the metric's own filter
drops reads NULL, so a comparison drops it and `IS NULL` keeps it. A metric with a time
offset, such as a year-over-year growth, needs a metric time column in the same query, so a chart of
it groups by `metric_time__day` or a coarser grain. A `GROUP BY` of dimensions with no metric,
as BI tools send to fill a filter's list, returns the groups where one of the view's metrics has a value,
and so does `SELECT DISTINCT` of dimensions. `COUNT(*)` reads the view's metric that counts its rows: its one
`count` or `count_distinct` of its own model's primary key, `sum` of `1`, or `count` of a constant,
and counts the rows the view keeps under its default filters, `rls` and the query's `WHERE`, without that metric's own
filter. `COUNT(*)` on `sales` counts every order of a customer who is not an employee, cancelled ones too, while
`SUM("orders.order_count")` leaves cancelled orders out. A group with no rows counts `0`. A view with no such metric, or with more than one, refuses `COUNT(*)`
and names the metric to add or the `SUM` of each candidate to select instead. Subqueries, aliases, casts, `ORDER BY`
and `LIMIT` around the aggregate run on its result. A group-by may also bucket metric time as BI
tools do: `date_trunc('month', metric_time__day)` reads metric time by month, and
`EXTRACT(YEAR FROM metric_time__day)` by year. Truncating weeks to months, or taking the month of the
year, would put rows of several buckets in one group, so those are refused. A cast in a group-by is
allowed to text, from metric time to a date or timestamp, and from a year to a number. A `WHERE` on
dimensions becomes the query's filter; it takes columns, literals, comparisons, `AND`, `OR`, `NOT`, `IN`, `BETWEEN`, `LIKE`,
`IS NULL` and casts. A query that reads a view may call only these pure scalar functions: `abs`,
`ceil`, `floor`, `round`, `trunc`, `signum`, `power`, `sqrt`, `cbrt`, `exp`, `ln`, `log`, `log2`,
`log10`, `greatest`, `least`, `coalesce`, `nullif`, `nvl`, `nvl2`, `lower`, `upper`, `trim`, `btrim`,
`ltrim`, `rtrim`, `length`, `substr`, `substring`, `left`, `right`, `lpad`, `rpad`, `replace`,
`reverse`, `concat`, `concat_ws`, `starts_with`, `ends_with`, `strpos`, `split_part`, `initcap`,
`date_trunc`, `date_part`, `EXTRACT`, `date_bin`, `make_date`, `to_date`, `to_char` and
`to_timestamp`, plus the clock (`now()`, `current_date`, `current_time`), which is read once per
query; `version()`, `current_database()` and other session functions are refused. Catalog
queries that read no view keep every function, so clients can list tables and columns.

Anything that would compute a metric from rows is refused: another aggregate of a metric, such as
`AVG` or `COUNT`, `COUNT(*)` with `FILTER`, and in `WHERE`, `MIN` or `MAX` a metric with no value on
a row. The server never re-aggregates a ratio or counts a fanned-out join; select metrics grouped by
dimensions instead.

### Reading a view's rows

A query of a view's columns with no aggregate, such as `SELECT * FROM sales LIMIT 2000` or a BI
tool's table preview, reads the view's rows one by one when all its metrics read one model with a
primary entity. It returns one row per row of that model the view keeps under its default filters,
`rls` and the query's `WHERE` on dimensions and on metrics with a value on each row: `sales`
returns one row per order. Each row holds its
dimensions and each metric's value on that row, chosen so that `SUM` over the rows of a sum or
count metric's column is the metric, and `AVG`, `MIN` or `MAX` of an average, min or max metric's
column is the metric:

| Metric | Value on a row its own filter keeps |
|---|---|
| `sum`, `sum_boolean` | its expression, a boolean as `1` or `0` |
| `count`, or `count_distinct` of the model's primary key | `1`, or `0` for a `count` of a NULL |
| `average`, `min`, `max` | its expression |
| any other: `count_distinct` of another column, a median or percentile, a ratio, a derived metric, a time offset or a cumulative metric | NULL |

A row the metric's own filter drops, such as a cancelled order for `orders.revenue`, reads NULL.
The metrics in the last row read NULL on every row because no value of one row adds up to them:
two orders of one customer would each count that customer once, and a sum of ratios is not the
ratio. A query aggregating the rows of a subquery that reads the view's rows, such as
`SELECT SUM("orders.average_order_value") FROM (SELECT * FROM sales LIMIT 10) t`, aggregates those
values, so its sum of a ratio is NULL; select `SUM` of the metric from the view itself to read the
metric. Cube instead renders a measure in an ungrouped query as its `sql` without aggregation (see
[Cube's query format](https://docs.cube.dev/reference/core-data-apis/queries)), so its `count`
measure reads the key column itself. SQLMetric reads `1`, so a BI tool's `SUM` over the rows
gives the count.

A view whose metrics read several models, such as `finance`, has no single row grain, so its rows
are refused. So are those of a view with no metric counting its model's rows, which the refusal
names, and of a view read beside another relation in `FROM`.

`sqlmetric dev` sends a view's rows as the warehouse computes them, so a read of every row of a
large view starts answering at once and holds only a few batches of rows in memory at a time. An
`ORDER BY`, window function or set operation that dev computes over the rows reads them all first
and holds them in memory; `DISTINCT` and aggregates hold each distinct row or group. With `--cache`, an answer the cache keeps is held
whole, so a large read is better sent without it.

The server keeps each answer as a Parquet file and reads it back for the same query, so a
dashboard that refreshes doesn't re-run the warehouse. An answer is kept per query, caller
context and version of the target's data, so two contexts never share an answer. A rebuild of the
DuckDB file is a new version, and the next query reads the new data. The server opens the target
only while a query runs, so a rebuild can write to it between queries. A cursor, or a result the
client has not read to the end, keeps the target open until it is read or closed. Answers to queries that read
the clock or random values, such as `current_date`, are never kept, and neither are answers read
within two seconds of a change to the file.

Only the DuckDB file and its write-ahead log are versioned. When a view reads data kept outside
them, such as Parquet files or an attached database, a change there isn't seen until the answer
expires: pass `--cache-ttl` or `--no-cache` for such targets. A column whose type changes while the
server runs fails the next query until you restart `sqlmetric dev`.

Answers go to `sqlmetric` in your cache directory (`$XDG_CACHE_HOME`, else `~/.cache`), or to
`--cache-dir`. `--cache-size` caps the cache in megabytes (1024 by default) and removes the least
recently read answers first. `--cache-ttl` drops an answer after that many seconds, and
`--no-cache` answers every query from the target. Problems writing the cache, such as a full disk,
are printed as warnings and don't fail the query.

To see what a BI tool sends, pass `--log-queries <file>`. The server appends one JSON line for each
statement a client sends, before deciding whether to answer it, so refused statements are logged
too:

```json
{"client":"127.0.0.1:52144","protocol":"simple","sql":"SELECT 1 AS one"}
{"client":"127.0.0.1:52144","protocol":"parse","sql":"SELECT $1::TEXT AS channel"}
{"client":"127.0.0.1:52144","protocol":"execute","sql":"SELECT $1::TEXT AS channel","params":["web"]}
```

`protocol` is `simple` for a simple query, and `parse` and `execute` for the two steps of a
prepared one; `params` holds the values bound at `execute`, as text. `client` tells the sessions
of several clients apart. A NULL parameter is `null`.

The SQL is the statement after the server parsed it and applied its compatibility rewrites for
Postgres clients, which can change a catalog query or replace a well-known one. It replays against
the server, but it isn't a byte-for-byte copy of what the client sent. Nothing in a simple query
holding a statement that doesn't parse is logged, and a prepared query logs only its first
statement. A log the server creates is readable only by you on Linux and macOS, since it holds
every query and value. Give each server its own log file. When a line can't be written, such as on
a full disk, the statement fails with the reason.

## Serving signed-in clients

`sqlmetric serve` serves the same views as `sqlmetric dev`, but each client signs in with a token
as its password and reads the views its own caller context allows:

```bash
sqlmetric serve --target shop.duckdb --tokens tokens.toml \
  --listen 0.0.0.0:5432 --tls-cert server.crt --tls-key server.key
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

A client connects with any user name and its token as the password, such as
`psql "host=metrics.internal dbname=sqlmetric user=analyst sslmode=require"` with `PGPASSWORD` set
to the token. A password that is no caller's token is refused with `28P01`. Each caller lists and
reads only its own views: a view whose `rls` reads a value its context lacks is left out for that
caller, and the cache keeps each context's answers apart. The server prints and logs callers by
name, never by token or hash.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--tokens FILE` | required | The callers who may sign in. |
| `--listen ADDRESS:PORT` | `127.0.0.1:5432` | Where to listen. |
| `--http ADDRESS:PORT` | none | Also answer MCP clients at `/mcp` on this address. |
| `--tls-cert FILE`, `--tls-key FILE` | none | The PEM certificate chain and key. With them, every client must connect over TLS. |
| `--sqb-server URL`, `--location ID`, `--sqb-target NAME` | none | Read the project from a SQLBuild server's target, as below. |
| `--follow-seconds SECONDS` | `30` | How often to read the project from `--sqb-server` again. |

`--target`, the cache flags and `--log-queries` work as they do for `dev`.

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

- When the target publishes a new snapshot, clients that sign in after it read its views. Clients
  already signed in keep the views they signed in to until they reconnect.
- When a read fails, or the new semantic layer has errors or leaves every caller without a view,
  the server keeps serving the views it read before, reports why on stderr, and tries again at the
  next read.
- Nothing read from SQLBuild is written to disk.

### MCP clients

With `--http`, `sqlmetric serve` also answers MCP clients, such as AI agents, at `/mcp` over
HTTP, or HTTPS with `--tls-cert`. A client signs in with a bearer token, a token of the tokens file,
and reads the same views as that caller does over the Postgres wire protocol, through the same
engine, `rls` rules and cache. Three tools answer it:

| Tool | Argument | Answer |
| --- | --- | --- |
| `search_metrics` | `query` | The views, metrics and dimensions whose name, label or description contains the query. |
| `describe_view` | `view` | A view's metrics and dimensions with their types, and the grains of its metric time. |
| `query_metrics` | `sql` | The rows of one `SELECT` over the views, up to 1,000. |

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
- An `[oauth]` table needs `--http`; `sqlmetric serve` refuses to start without it.
- At most 4 `query_metrics` calls run at once; another is refused with 53300 until one ends.
