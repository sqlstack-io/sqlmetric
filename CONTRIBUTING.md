# Contributing to SQLMetric

## Setup

You need [rustup](https://rustup.rs), which installs the toolchain `rust-toolchain.toml` pins,
and [uv](https://docs.astral.sh/uv/) for the repository checks.

```bash
uv sync
make help
```

## Checks

Several checks below drive the PostgreSQL door, `sqlmetric dev --postgres`. The PostgreSQL door is
a hidden path kept under test, not a supported way to use SQLMetric.

| Target | What it runs |
| --- | --- |
| `make check` | Formatting, Clippy and the Rust tests, for quick checks while you work. |
| `make test-crate CRATE=sqlmetric` | One crate's tests. |
| `make python-api` | Builds the `sqlmetric` Python module into `python/src/sqlmetric` and runs its API tests, which compare its SQL with the command line's. |
| `make test-drivers PGJDBC_JAR=<jar>` | The pgjdbc, SQLAlchemy/psycopg, Npgsql and psql tests against `sqlmetric dev`; needs Java 17 or later, the pgjdbc jar, the .NET 10 SDK, psql 17 and `uv sync`. CI runs them. |
| `make test-postgres-fuzz POSTGRES=<conninfo> [SEEDS=1-20]` | Generated queries on `sqlmetric dev` beside PostgreSQL 17, failing when dev answers a query PostgreSQL raises an error on or answers other rows, beyond the differences `tests/replay/postgres_fuzz.toml` lists with their tickets or join-order proofs. A pull request adding an entry says so in its description. CI runs seeds 1-2 when the engine changes, and seeds 1-20 nightly. |
| `make gate` | The merge gate: Fensu, Clippy, every test, the content guard and the oldest-toolchain build. |

Library and binary code returns errors as values and never panics; Clippy rejects `unwrap`,
`expect` and `panic!` outside tests.

## The MetricFlow comparison

`tests/projects/shop_metricflow` is a dbt project with seeded shop data. `make shop-data`
regenerates the seeds from a fixed seed, and a test checks the committed seeds match. Every query
in `tests/parity/queries.toml` has MetricFlow's answer recorded in `tests/parity/metricflow/`, and
sqlmetric must return the same rows. An entry with `saved_query` asks MetricFlow
that saved query and sqlmetric the view of the same name; its `metrics` and `group_by` give the
columns. Comparing against the recorded answers needs no Python; only
recording them does. To record them again after changing the data or the queries, install the versions in
`tests/projects/shop_metricflow/requirements.txt` and run:

```bash
python3 -m venv /tmp/metricflow && /tmp/metricflow/bin/pip install -r tests/projects/shop_metricflow/requirements.txt
make metricflow-results MF_BIN=/tmp/metricflow/bin            # write the answers
make metricflow-results MF_BIN=/tmp/metricflow/bin CHECK=1    # fail if any answer changed
```

## The BI query-replay corpus

`tests/replay/cubesql.toml` holds the catalog queries BI tools such as Power BI, Excel, Tableau,
Metabase and Superset send, taken from the introspection tests of Cube's cubesql, with the columns
PostgreSQL 17 answers each with. A test replays every query on `sqlmetric dev` and fails when one
no longer gets its recorded outcome, so a change that makes a query answer, or answer with
PostgreSQL's column names, updates its `dev` line.

`tests/replay/postgres.toml` holds hand-written queries whose answers `sqlmetric dev` should give
exactly as PostgreSQL does, such as casts, date arithmetic, `to_char` and `pg_catalog` lookups,
with the columns and text rows PostgreSQL 17 answers each with, or the SQLSTATE it refuses it
with. Its test compares whole rows, sent over the simple protocol as psql sends them. To add a
query, write its `name`, `sql` and `dev = "fails"`, record PostgreSQL's answer, then set `dev` to
the outcome the replay test reports.

Replaying needs no PostgreSQL; only recording does. To record PostgreSQL's answers again, and with
`CUBE` cubesql's queries too, run:

```bash
git clone --depth 1 https://github.com/cube-js/cube.git /tmp/cube
make bi-replay POSTGRES="host=localhost dbname=postgres"                           # only postgres.toml
make bi-replay CUBE=/tmp/cube POSTGRES="host=localhost dbname=postgres"            # both corpora
make bi-replay CUBE=/tmp/cube POSTGRES="host=localhost dbname=postgres" CHECK=1    # fail if one changed
```

`tests/replay/bi_flows.toml` holds the statements Metabase and Superset send in their default flows
on the shop project's `sales` view, with what `sqlmetric dev` does with each, and a test replays
them. The BI flows workflow runs nightly, on the release pull request of each minor release, and
on a pull request that changes its own files, `crates/sqlmetric-engine` or `crates/sqlmetric-serve`.
It runs the recorded versions of both tools in Docker against `dev` and fails when:

- a flow's question gets no answer;
- Count of rows, the count by channel or a filter list answers other values;
- a table preview answers another number of rows or columns, or the SQL Lab preview another
  number of rows, whatever their values;
- Metabase syncs the view's columns with other names, order or types;
- a recorded statement's outcome changes;
- or a tool sends a new statement that `dev` refuses.

Statements sent with parameters are listed but not replayed, statements naming another view are
left out, and a new statement `dev` answers is only a notice. Its `BI flows gate` job fails when
the flows were due and did not pass. Its `bi-flows` artifact holds the statements the tools sent.

## The recorded pg_catalog

`sqlmetric dev` answers `pg_catalog` from PostgreSQL 17's own catalog, recorded in
`crates/sqlmetric-serve/src/dev/pg_catalog`: one file per relation, its columns with their PostgreSQL
types, then its rows as the text PostgreSQL writes them. Dev adds its database and semantic views
to them. The recorder reads `template1`, a new database's catalog, as a user that may read
`pg_authid`, and names the bootstrap superuser `postgres` whoever ran initdb:

```bash
make pg-catalog-data POSTGRES="host=localhost dbname=postgres"            # record it again
make pg-catalog-data POSTGRES="host=localhost dbname=postgres" CHECK=1    # fail if it changed
```

## Pull requests

Branches are named `<type>/<kebab-case>`, such as `feat/time-spine`, and titles follow
[Conventional Commits](https://www.conventionalcommits.org). CI's Verify job must pass: every
pull request runs the clutter guard, and any change beyond the docs also runs the checks and
tests. Run `make gate` on the final head as well, since it also builds the library on the oldest
supported toolchain.

Test fixtures are synthetic: shops, orders, customers and products, with `example.com` for any
address.

## Releases

Release Please keeps a release pull request open on main, built from the Conventional Commits
since the last release: `feat` and `fix` commits are listed in `CHANGELOG.md`, and the pull
request bumps the workspace version. Merging it tags the release, such as `v0.1.0`, and creates
its GitHub release, and then `publish.yml` builds the `sqlmetric-cli` wheels from that tag and
uploads them to PyPI through trusted publishing. Before 1.0, a `feat` raises the minor version and a `fix` the patch, and the
version guard fails any pull request that would release 1.0 or later.
