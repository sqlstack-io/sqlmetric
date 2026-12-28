SHELL := /bin/bash

# The oldest toolchain the library must build on, from Cargo.toml's rust-version.
MSRV := $(shell sed -nE 's/^rust-version = "([0-9.]+)"/\1/p' Cargo.toml)

# Library and binary code reports failures as values and never panics; tests may.
NO_PANIC_LINTS := -D clippy::unwrap_used -D clippy::expect_used -D clippy::panic \
  -D clippy::unreachable -D clippy::todo -D clippy::unimplemented

# The `sqlmetric` Python package, the module `make python-module` builds into it, and its API tests.
PYTHON_PACKAGE := python/src/sqlmetric
PYTHON_API_TESTS := tests/unit/python

.PHONY: help format check rust-lint test test-crate test-python python-module python-api python-check fensu clutter-guard distribution-notices msrv test-postgres-fuzz shop-data metricflow-results bi-replay pg-catalog-data gate

help: ## List the targets.
	@grep -E '^[a-z0-9-]+:.*## ' $(MAKEFILE_LIST) | sed -E 's/:.*## /\t/' | column -t -s $$'\t'

format: ## Format the Rust and Python code.
	cargo fmt --all
	uv run ruff format .

check: ## The quick development check: formatting, clippy and the Rust tests.
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	cargo test --workspace --locked -q

rust-lint: ## Formatting and clippy, with no panics in library and binary code.
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	cargo clippy --workspace --lib --bins --locked -- -D warnings $(NO_PANIC_LINTS)

test: ## Every Rust test.
	cargo test --workspace --locked -q

test-drivers: ## The Postgres driver tests against sqlmetric dev: make test-drivers PGJDBC_JAR=<postgresql jar>; needs Java 17+, the .NET 10 SDK, psql 17 and uv sync.
	@out=$$(SQLMETRIC_PGJDBC_JAR="$(abspath $(PGJDBC_JAR))" SQLMETRIC_PYTHON="$$(uv run python -c 'import sys; print(sys.executable)')" cargo test --locked -q -p sqlmetric-cli --test cli -- --ignored _driver_when_ given_psql_when_ 2>&1); status=$$?; \
	printf '%s\n' "$$out"; [ $$status -eq 0 ] || exit $$status; \
	printf '%s\n' "$$out" | grep -q ' [1-9][0-9]* passed' || { echo "test-drivers: no driver test ran" >&2; exit 1; }

test-crate: ## One crate's tests: make test-crate CRATE=sqlmetric.
	cargo test --locked -q -p $(CRATE)

test-python: ## The repository scripts' tests.
	uv run pytest -q --ignore=$(PYTHON_API_TESTS)

python-module: ## Build the Python module into its package, where the API tests import it.
	cargo build --locked -q -p sqlmetric-python --lib --features extension-module
	cp $(or $(CARGO_TARGET_DIR),target)/debug/lib_native.so $(PYTHON_PACKAGE)/_native.abi3.so

# The API tests compare the module's answers with the command line's, built from the same sources.
python-api: python-module ## Build the Python module and run its API tests.
	cargo build --locked -q -p sqlmetric-cli --bin sqlmetric
	SQLMETRIC_BIN=$(abspath $(or $(CARGO_TARGET_DIR),target)/debug/sqlmetric) PYTHONPATH=$(abspath python/src) \
	  uv run pytest -q $(PYTHON_API_TESTS)

python-check: ## Formatting, lint and types for the repository scripts.
	uv run ruff format --check .
	uv run ruff check .
	uv run ty check scripts tests python/src crates/sqlmetric-cli/tests/cli/psycopg_client.py crates/sqlmetric-cli/tests/cli/postgres_fuzz.py

fensu: ## Check Rust and Python architecture with Fensu.
	uv run fensu check

clutter-guard: ## Fail on tracked agent files, notes, logs, home paths and secret names.
	uv run python -m scripts.check_clutter_guard

distribution-notices: ## Check the wheels' LICENSE and NOTICE copies match the repository's.
	cmp LICENSE crates/sqlmetric-cli/LICENSE
	cmp NOTICE crates/sqlmetric-cli/NOTICE
	cmp LICENSE python/LICENSE
	cmp NOTICE python/NOTICE

msrv: ## Build the library on the oldest toolchain SQLBuild uses.
	rustup toolchain install $(MSRV) --profile minimal
	cargo +$(MSRV) build --locked -q -p sqlmetric

test-postgres-fuzz: ## Generated queries on sqlmetric dev beside PostgreSQL 17: make test-postgres-fuzz POSTGRES=<libpq conninfo> [SEEDS=first-last]; needs uv sync.
	@test -n "$(POSTGRES)" || { echo "set POSTGRES to a PostgreSQL 17 conninfo; see CONTRIBUTING.md"; exit 2; }
	@out=$$(SQLMETRIC_FUZZ_POSTGRES="$(POSTGRES)" SQLMETRIC_FUZZ_SEEDS="$(or $(SEEDS),1-2)" SQLMETRIC_PYTHON="$$(uv run python -c 'import sys; print(sys.executable)')" cargo test --locked -q -p sqlmetric-cli --test cli -- --ignored --nocapture given_postgres_17_when_ 2>&1); status=$$?; \
	printf '%s\n' "$$out"; [ $$status -eq 0 ] || exit $$status; \
	printf '%s\n' "$$out" | grep -q ' 1 passed' || { echo "test-postgres-fuzz: the fuzz did not run" >&2; exit 1; }

shop-data: ## Regenerate the shop project's seeds from the fixed seed.
	uv run python -m scripts.generate_shop_data

metricflow-results: ## Record MetricFlow's parity answers: make metricflow-results MF_BIN=<dir with dbt and mf>.
	@test -n "$(MF_BIN)" || { echo "set MF_BIN to a directory holding dbt and mf; see CONTRIBUTING.md"; exit 2; }
	uv run python -m scripts.record_metricflow_results --bin "$(MF_BIN)" $(if $(CHECK),--check)

bi-replay: ## Record the BI query-replay corpora: make bi-replay POSTGRES=<libpq conninfo> [CUBE=<cube-js/cube checkout>].
	@test -n "$(POSTGRES)" || { echo "set POSTGRES to a PostgreSQL 17 conninfo, and CUBE to a cube-js/cube checkout to record cubesql's queries too; see CONTRIBUTING.md"; exit 2; }
	uv run python -m scripts.record_bi_replay --postgres "$(POSTGRES)" $(if $(CUBE),--cube "$(CUBE)") $(if $(CHECK),--check)

pg-catalog-data: ## Record the pg_catalog sqlmetric dev answers from PostgreSQL 17's template1: make pg-catalog-data POSTGRES=<libpq conninfo> [CHECK=1].
	@test -n "$(POSTGRES)" || { echo "set POSTGRES to a PostgreSQL 17 conninfo whose user may read pg_authid; see CONTRIBUTING.md"; exit 2; }
	uv run python -m scripts.record_pg_catalog --postgres "$(POSTGRES)" $(if $(CHECK),--check)

gate: fensu rust-lint test python-check test-python python-api clutter-guard distribution-notices msrv ## Every check CI runs, plus the oldest-toolchain build, run once on the final head.
