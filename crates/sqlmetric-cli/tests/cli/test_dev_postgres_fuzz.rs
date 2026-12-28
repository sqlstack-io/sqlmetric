//! `sqlmetric dev` beside PostgreSQL 17 on generated queries: tests/cli/postgres_fuzz.py runs each on both and fails when dev answers one PostgreSQL raises an error on, or answers other rows, beyond the differences tests/replay/postgres_fuzz.toml lists.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::helpers::{DRIVER_PYTHON, dev_server, native_shop_warehouse, shop_root};
use crate::test_types::DevPostgresFuzzTestCase;

/// The environment variable holding the libpq connection string of the PostgreSQL 17 server the fuzz compares dev with.
const FUZZ_POSTGRES: &str = "SQLMETRIC_FUZZ_POSTGRES";
/// The environment variable holding the seeds the fuzz runs, as `first-last`; `1-2` when unset.
const FUZZ_SEEDS: &str = "SQLMETRIC_FUZZ_SEEDS";

#[test]
#[ignore = "needs PostgreSQL 17; run with make test-postgres-fuzz"]
fn given_postgres_17_when_generated_queries_run_on_dev_then_dev_never_answers_where_it_raises_or_answers_other_rows()
 {
    let python: String = std::env::var(DRIVER_PYTHON).unwrap_or_else(|_| {
        panic!("{DRIVER_PYTHON} names a Python with psycopg; see make test-postgres-fuzz")
    });
    let postgres: String = std::env::var(FUZZ_POSTGRES).unwrap_or_else(|_| {
        panic!(
            "{FUZZ_POSTGRES} holds a PostgreSQL 17 connection string; see make test-postgres-fuzz"
        )
    });
    let seeds: String = std::env::var(FUZZ_SEEDS).unwrap_or_else(|_| "1-2".to_owned());
    let (first, last) = seeds
        .split_once('-')
        .unwrap_or_else(|| panic!("{FUZZ_SEEDS} names its seeds as first-last, not {seeds}"));
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let fuzz: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cli/postgres_fuzz.py");
    let test_cases = [DevPostgresFuzzTestCase {
        description: "50 queries of each family for each seed: joins, semi-joins, folded conditions and filtered semi-joins",
        queries_per_seed: "50",
        expected_keeps_postgres_answers: true,
    }];
    for test_case in &test_cases {
        let output: Output = Command::new(&python)
            .arg(&fuzz)
            .arg(server.port.to_string())
            .arg(&postgres)
            .args([first, last, test_case.queries_per_seed])
            .output()
            .expect("Python runs the fuzz");
        println!("{}", String::from_utf8_lossy(&output.stdout));
        assert_eq!(
            output.status.success(),
            test_case.expected_keeps_postgres_answers,
            "{}: dev keeps PostgreSQL 17's answers and errors on every generated query:\n{}",
            test_case.description,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
