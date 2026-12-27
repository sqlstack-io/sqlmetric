//! `sqlmetric serve`: clients sign in with a token as their password and read their own caller's views, over TLS when other machines can reach the server.

use crate::helpers::{
    SQB_LOCATION, block_on, broken_semantics, cached_answers, connected_refusal, connected_server,
    dev_client, dev_csv, dev_output, dev_server, first_column, let_target_settle,
    native_shop_warehouse, psql_signed_in, self_signed_certificate, semantic_server,
    semantics_without_finance, serve_client, serve_server, serve_server_at, shop_root,
    signed_in_csv, signed_in_sqlstate, sqlmetric, tokens_file, whole_semantics,
};
use crate::test_types::{
    ServeConnectedRefusalTestCase, ServeFollowTestCase, ServeListenTestCase, ServeLogTestCase,
    ServeRestartTestCase, ServeRlsTestCase, ServeSignInTestCase, ServeTlsTestCase,
    ServeTokensFileTestCase,
};

/// A caller reading the DACH region's rows: its token, and the token's SHA-256, worked out apart from the server with `sha256sum`.
const DACH: (&str, &str) = (
    "dach-analyst-7f3c",
    "dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9",
);

/// A caller reading the Nordics region's rows.
const NORDICS: (&str, &str) = (
    "nordics-analyst-91be",
    "6e2e436eb583c4a26e99fe3c947cd2c10db3f3979ac5c66ed0dbf12fee9d0026",
);

/// A caller whose context names no region, so the rls view is left out for it.
const NO_REGION: (&str, &str) = (
    "all-regions-viewer-5d20",
    "6b0c72e968df6bd06c70629c70586d3807ef79db973315bee13398c71db448cf",
);

/// A token the tokens file names after a restart only.
const RENEWED: (&str, &str) = (
    "retired-token-0a44",
    "74cd3edacb6b892464c80ea1727596ad18ff0ccd32224470d0d16777c1a55791",
);

/// The three callers most tests sign in as: each token's hash, its name and its context.
const THREE_CALLERS: &[(&str, &str, &str)] = &[
    (DACH.1, "dach", "{ region = \"DACH\" }"),
    (NORDICS.1, "nordics", "{ region = \"Nordics\" }"),
    (NO_REGION.1, "everyone", "{}"),
];

/// Revenue by region and channel over the rls view, which shows each caller its own region only.
const BY_REGION: &str = "SELECT customer__region__region_name, \"orders.channel\", \
                         SUM(\"orders.revenue\") AS \"orders.revenue\" \
                         FROM regional_sales GROUP BY 1, 2 ORDER BY 1, 2";

/// Revenue over a view every caller reads.
const REVENUE: &str = "SELECT SUM(\"orders.revenue\") FROM sales";

/// The service-account key the fake SQLBuild server accepts.
const SQB_KEY: &str = "sqb_sa_7d2c41f0";

/// How long a connected server reading its project every second is given to serve a new publication.
const FOLLOW_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The finance view as `first_column` reads its name from the views listed.
const FINANCE_VIEW: &str = "\"finance\"";

/// The views of the public schema, as a caller's catalog lists them.
const LISTED_VIEWS: &str = "SELECT relname FROM pg_class WHERE relnamespace = 2200 ORDER BY 1";

#[test]
fn given_two_callers_when_reading_the_same_rls_view_then_each_reads_its_own_region_and_cache_entry()
{
    block_on(async {
        let test_cases = [ServeRlsTestCase {
            description: "DACH, then Nordics, then DACH again, through one cache",
            callers: &[
                (DACH.0, "region=DACH"),
                (NORDICS.0, "region=Nordics"),
                (DACH.0, "region=DACH"),
            ],
            expected_regions: &[&["\"DACH\""], &["\"Nordics\""], &["\"DACH\""]],
            expected_answers_kept: 2,
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let_target_settle();
            let files = tempfile::tempdir().expect("tokens directory");
            let cache = tempfile::tempdir().expect("cache directory");
            let tokens: String = format!(
                "--tokens={}",
                tokens_file(files.path(), THREE_CALLERS).display()
            );
            let cache_dir: String = format!("--cache-dir={}", cache.path().display());
            let server = serve_server((&shop_root(), warehouse.path()), &[&tokens, &cache_dir]);
            let mut answers: Vec<String> = Vec::new();
            for (token, _) in test_case.callers {
                let client = serve_client(&server, token).await.expect("sign in");
                answers.push(dev_csv(&client, BY_REGION).await);
            }
            let kept: usize = cached_answers(cache.path());
            let mut as_dev_answers: Vec<String> = Vec::new();
            for (_, context) in test_case.callers {
                let dev = dev_server(
                    (&shop_root(), warehouse.path()),
                    &["--context", context, "--no-cache"],
                );
                as_dev_answers.push(dev_csv(&dev_client(&dev).await, BY_REGION).await);
            }
            let regions: Vec<Vec<String>> = answers.iter().map(|csv| first_column(csv)).collect();
            assert_eq!(
                (regions, answers == as_dev_answers, kept),
                (
                    test_case
                        .expected_regions
                        .iter()
                        .map(|names| names.iter().map(|name| (*name).to_owned()).collect())
                        .collect::<Vec<Vec<String>>>(),
                    true,
                    test_case.expected_answers_kept
                ),
                "{}: each caller reads only its region, as dev with its context answers, and each context keeps its own cache entry: {answers:?}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_signed_in_callers_when_querying_then_each_reads_only_what_its_token_allows() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let files = tempfile::tempdir().expect("tokens directory");
        let tokens: String = format!(
            "--tokens={}",
            tokens_file(files.path(), THREE_CALLERS).display()
        );
        let server = serve_server((&shop_root(), warehouse.path()), &[&tokens, "--no-cache"]);
        let test_cases = [
            ServeSignInTestCase {
                description: "a token no caller has is refused with 28P01",
                password: "dach-analyst-7f3d",
                sql: REVENUE,
                expected_sqlstate: "28P01",
                expected_views: "",
            },
            ServeSignInTestCase {
                description: "a token's hash is not its token",
                password: DACH.1,
                sql: REVENUE,
                expected_sqlstate: "28P01",
                expected_views: "",
            },
            ServeSignInTestCase {
                description: "an empty password is refused",
                password: "''",
                sql: REVENUE,
                expected_sqlstate: "28P01",
                expected_views: "",
            },
            ServeSignInTestCase {
                description: "a caller with a region lists the rls view, and no model",
                password: DACH.0,
                sql: REVENUE,
                expected_sqlstate: "ok",
                expected_views: "\"relname\"\n\"finance\"\n\"merchandising\"\n\"regional_sales\"\n\"sales\"\n\"web_funnel\"\n",
            },
            ServeSignInTestCase {
                description: "the rls view is left out for a caller whose context names no region",
                password: NO_REGION.0,
                sql: REVENUE,
                expected_sqlstate: "ok",
                expected_views: "\"relname\"\n\"finance\"\n\"merchandising\"\n\"sales\"\n\"web_funnel\"\n",
            },
        ];
        for test_case in test_cases {
            let state: String =
                signed_in_sqlstate(&server, test_case.password, test_case.sql).await;
            let views: String = signed_in_csv(&server, test_case.password, LISTED_VIEWS).await;
            assert_eq!(
                (state.as_str(), views.as_str()),
                (test_case.expected_sqlstate, test_case.expected_views),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_clients_signing_in_when_the_server_logs_then_no_token_or_hash_is_written() {
    block_on(async {
        let test_cases = [ServeLogTestCase {
            description: "three callers sign in and query, then a token no caller has and a hash try to",
            passwords: &[DACH.0, NORDICS.0, NO_REGION.0, RENEWED.0, DACH.1],
            secrets: &[
                DACH.0,
                DACH.1,
                NORDICS.0,
                NORDICS.1,
                NO_REGION.0,
                NO_REGION.1,
                RENEWED.0,
                RENEWED.1,
            ],
            expected_logged: 3,
            expected_stdout: &[
                "signing in 3 callers by token:\n",
                "  dach: 5 semantic views: finance, merchandising, regional_sales, sales, web_funnel\n",
                "  everyone: 4 semantic views: finance, merchandising, sales, web_funnel\n",
            ],
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let files = tempfile::tempdir().expect("tokens directory");
            let log = files.path().join("queries.jsonl");
            let tokens: String = format!(
                "--tokens={}",
                tokens_file(files.path(), THREE_CALLERS).display()
            );
            let log_queries: String = format!("--log-queries={}", log.display());
            let server = serve_server(
                (&shop_root(), warehouse.path()),
                &[&tokens, &log_queries, "--no-cache"],
            );
            for password in test_case.passwords {
                signed_in_sqlstate(&server, password, REVENUE).await;
            }
            let (stdout, stderr) = dev_output(server);
            let logged: String = std::fs::read_to_string(&log).expect("read the query log");
            let leaked: Vec<&str> = test_case
                .secrets
                .iter()
                .filter(|secret| {
                    stdout.contains(*secret) || stderr.contains(*secret) || logged.contains(*secret)
                })
                .copied()
                .collect();
            let printed: Vec<bool> = test_case
                .expected_stdout
                .iter()
                .map(|line| stdout.contains(line))
                .collect();
            assert_eq!(
                (leaked, logged.matches("FROM sales").count(), printed),
                (
                    Vec::<&str>::new(),
                    test_case.expected_logged,
                    vec![true; test_case.expected_stdout.len()]
                ),
                "{}\nstdout: {stdout}\nstderr: {stderr}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_changed_tokens_file_when_the_server_restarts_then_only_its_new_tokens_sign_in() {
    block_on(async {
        let test_cases = [ServeRestartTestCase {
            description: "a token taken out of the file and one put in, across a restart",
            before: &[(DACH.1, "dach", "{ region = \"DACH\" }")],
            after: &[(RENEWED.1, "renewed", "{ region = \"DACH\" }")],
            passwords: &[DACH.0, RENEWED.0],
            expected_before: &["ok", "28P01"],
            expected_after: &["28P01", "ok"],
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let files = tempfile::tempdir().expect("tokens directory");
            let path = tokens_file(files.path(), test_case.before);
            let tokens: String = format!("--tokens={}", path.display());
            let mut states: Vec<Vec<String>> = Vec::new();
            for callers in [test_case.before, test_case.after] {
                tokens_file(files.path(), callers);
                let server =
                    serve_server((&shop_root(), warehouse.path()), &[&tokens, "--no-cache"]);
                let mut signed_in: Vec<String> = Vec::new();
                for password in test_case.passwords {
                    signed_in.push(signed_in_sqlstate(&server, password, REVENUE).await);
                }
                states.push(signed_in);
            }
            assert_eq!(
                states,
                [test_case.expected_before, test_case.expected_after],
                "{}: a restart reads the tokens file again",
                test_case.description
            );
        }
    });
}

#[test]
fn given_an_address_other_machines_reach_when_serving_without_tls_then_it_is_refused() {
    let warehouse = native_shop_warehouse();
    let files = tempfile::tempdir().expect("tokens directory");
    let tokens: String = format!(
        "--tokens={}",
        tokens_file(files.path(), THREE_CALLERS).display()
    );
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let test_cases = [
        ServeListenTestCase {
            description: "every IPv4 address",
            listen: "--listen=0.0.0.0:54390",
            expected_stderr: "error: refusing to listen on 0.0.0.0:54390, which is not a loopback address, without TLS: give a certificate and key\n",
        },
        ServeListenTestCase {
            description: "every IPv6 address",
            listen: "--listen=[::]:54390",
            expected_stderr: "error: refusing to listen on [::]:54390, which is not a loopback address, without TLS: give a certificate and key\n",
        },
    ];
    for test_case in test_cases {
        let (code, stdout, stderr) =
            sqlmetric(&shop_root(), &["serve", &target, &tokens, test_case.listen]);
        assert_eq!(
            (
                code,
                stdout.as_str(),
                stderr.ends_with(test_case.expected_stderr)
            ),
            (64, "", true),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
fn given_a_tokens_file_that_names_no_caller_rightly_when_serving_then_it_is_refused_without_quoting_it()
 {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let test_cases = [
        ServeTokensFileTestCase {
            description: "a token written where its hash belongs",
            text: "[tokens.dach-analyst-7f3c]\nname = \"dach\"\n",
            expected_reason: "a key of [tokens] is not a SHA-256 in hex (64 hex digits); write the hash of each token, never the token",
        },
        ServeTokensFileTestCase {
            description: "one hash twice, which TOML refuses",
            text: "[tokens.dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9]\nname = \"a\"\n\
                   [tokens.dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9]\nname = \"b\"\n",
            expected_reason: "line 3: duplicate key",
        },
        ServeTokensFileTestCase {
            description: "two callers with one name",
            text: "[tokens.dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9]\nname = \"a\"\n\
                   [tokens.6e2e436eb583c4a26e99fe3c947cd2c10db3f3979ac5c66ed0dbf12fee9d0026]\nname = \"a\"\n",
            expected_reason: "callers \"a\" and \"a\" share a name or a token",
        },
        ServeTokensFileTestCase {
            description: "a context value of a type the context does not hold",
            text: "[tokens.dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9]\nname = \"a\"\ncontext = { share = 0.5 }\n",
            expected_reason: "caller \"a\"'s context value share is a float; give text, a whole number or a boolean",
        },
        ServeTokensFileTestCase {
            description: "an [oauth] table without --http, whose access tokens nothing would read",
            text: "[tokens.dedbb3581dacf818c3cbfd665d4469a051e3d512ef7ec798a046aa5120ae88a9]\nname = \"a\"\n\
                   [oauth]\nissuer = \"https://issuer.example\"\nresource = \"https://metrics.example/mcp\"\n\
                   jwks_uri = \"https://issuer.example/jwks\"\n",
            expected_reason: "its [oauth] table signs in MCP clients only; pass --http to answer them",
        },
        ServeTokensFileTestCase {
            description: "no caller at all",
            text: "",
            expected_reason: "it has no [tokens] table naming a caller",
        },
    ];
    for test_case in test_cases {
        let files = tempfile::tempdir().expect("tokens directory");
        let path = files.path().join("tokens.toml");
        std::fs::write(&path, test_case.text).expect("write the tokens file");
        let tokens: String = format!("--tokens={}", path.display());
        let (code, _, stderr) = sqlmetric(&shop_root(), &["serve", &target, &tokens]);
        let quoted: bool = stderr.contains(DACH.0) || stderr.contains(DACH.1);
        assert_eq!(
            (
                code,
                stderr.contains(&format!(
                    "error: cannot use the tokens file {}: {}",
                    path.display(),
                    test_case.expected_reason
                )),
                quoted
            ),
            (64, true, false),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs psql and openssl on PATH; run with make test-drivers"]
fn given_psql_when_signing_in_to_serve_over_tls_then_only_tls_connections_are_answered() {
    let test_cases = [
        ServeTlsTestCase {
            description: "over TLS, psql signs in on every address and reads its region",
            sslmode: "require",
            expected_answered: true,
            expected_rows: 2,
            expected_error: "",
        },
        ServeTlsTestCase {
            description: "without TLS, psql is refused before it sends its token",
            sslmode: "disable",
            expected_answered: false,
            expected_rows: 0,
            expected_error: "sqlmetric serve accepts only TLS connections; connect with sslmode=require",
        },
    ];
    let warehouse = native_shop_warehouse();
    let files = tempfile::tempdir().expect("tokens directory");
    let (tls_cert, tls_key) = self_signed_certificate(files.path());
    let tokens: String = format!(
        "--tokens={}",
        tokens_file(files.path(), THREE_CALLERS).display()
    );
    let server = serve_server_at(
        (&shop_root(), warehouse.path()),
        "--listen=0.0.0.0:{port}",
        &[&tokens, &tls_cert, &tls_key, "--no-cache"],
    );
    for test_case in test_cases {
        let (answered, rows, error) =
            psql_signed_in(&server, (DACH.0, test_case.sslmode), BY_REGION);
        assert_eq!(
            (
                answered,
                rows.lines().filter(|row| row.starts_with("DACH,")).count(),
                error.contains(test_case.expected_error),
            ),
            (test_case.expected_answered, test_case.expected_rows, true),
            "{}: {error}",
            test_case.description
        );
    }
}

#[test]
fn given_a_connected_server_when_its_target_publishes_a_new_semantic_layer_then_clients_signing_in_after_read_it()
 {
    block_on(async {
        let test_cases = [
            ServeFollowTestCase {
                description: "a new snapshot adding the finance view is served",
                etag: "\"0190f2d4-0000-7000-8000-000000000002\"",
                published: whole_semantics,
                expected_finance: true,
            },
            ServeFollowTestCase {
                description: "a snapshot whose document is no JSON keeps the views served",
                etag: "\"0190f2d4-0000-7000-8000-000000000003\"",
                published: broken_semantics,
                expected_finance: true,
            },
        ];
        let warehouse = native_shop_warehouse();
        let files = tempfile::tempdir().expect("tokens directory");
        let tokens: String = format!(
            "--tokens={}",
            tokens_file(files.path(), THREE_CALLERS).display()
        );
        let first_etag: &str = "\"0190f2d4-0000-7000-8000-000000000001\"";
        let published = std::sync::Arc::new(std::sync::Mutex::new((
            first_etag.to_owned(),
            semantics_without_finance(),
        )));
        let (port, seen) = semantic_server(std::sync::Arc::clone(&published), SQB_KEY);
        let server = connected_server((port, SQB_KEY), warehouse.path(), &[&tokens, "--no-cache"]);
        let first_client = serve_client(&server, DACH.0).await.expect("sign in");
        let first_views: Vec<String> = first_column(&dev_csv(&first_client, LISTED_VIEWS).await);
        for test_case in &test_cases {
            *published.lock().expect("publish") =
                (test_case.etag.to_owned(), (test_case.published)());
            tokio::time::sleep(FOLLOW_WAIT).await;
            let client = serve_client(&server, DACH.0).await.expect("sign in");
            let views: Vec<String> = first_column(&dev_csv(&client, LISTED_VIEWS).await);
            assert_eq!(
                views.contains(&FINANCE_VIEW.to_owned()),
                test_case.expected_finance,
                "{}: {views:?}",
                test_case.description
            );
        }
        let kept_views: Vec<String> = first_column(&dev_csv(&first_client, LISTED_VIEWS).await);
        let heads: Vec<String> = seen.lock().expect("requests").clone();
        let route: String = format!(
            "get /api/control/locations/{SQB_LOCATION}/targets/prod/snapshot-documents/semantic "
        );
        assert_eq!(
            (
                first_views.contains(&FINANCE_VIEW.to_owned()),
                first_views == kept_views,
                heads.iter().all(|head| head.starts_with(&route)),
                heads
                    .iter()
                    .all(|head| head.contains(&format!("authorization: bearer {SQB_KEY}"))),
                heads
                    .iter()
                    .any(|head| head.contains(&format!("if-none-match: {first_etag}"))),
            ),
            (false, true, true, true, true),
            "the first publication has no finance view, a client signed in before keeps its views, and each read asks for the target's semantic document with the key, sending back the ETag it holds: {heads:?}"
        );
    });
}

#[test]
fn given_a_connected_server_when_it_cannot_sign_in_to_sqlbuild_safely_then_it_stops_before_serving()
{
    let local: &str = "http://127.0.0.1:{port}/";
    let test_cases = [
        ServeConnectedRefusalTestCase {
            description: "no key in SQLMETRIC_SQB_KEY",
            source: (local, "prod"),
            key: "",
            expected_code: 64,
            expected_error: "error: --sqb-server signs in with the service-account key in SQLMETRIC_SQB_KEY, which is not set",
        },
        ServeConnectedRefusalTestCase {
            description: "a key the server refuses",
            source: (local, "prod"),
            key: "sqb_sa_revoked",
            expected_code: 2,
            expected_error: "/snapshot-documents/semantic: the server answered 401 Unauthorized",
        },
        ServeConnectedRefusalTestCase {
            description: "a server other machines reach over plain http, which would carry the key in clear",
            source: ("http://sqb.example.com", "prod"),
            key: SQB_KEY,
            expected_code: 64,
            expected_error: "error: cannot read the project from --sqb-server: the server must be an https URL, or an http one to a loopback address, naming no user or password and no query",
        },
        ServeConnectedRefusalTestCase {
            description: "a server URL holding a password, which is never printed",
            source: ("https://ci:hunter2@sqb.example.com", "prod"),
            key: SQB_KEY,
            expected_code: 64,
            expected_error: "error: cannot read the project from --sqb-server: the server must be an https URL",
        },
        ServeConnectedRefusalTestCase {
            description: "a target that is not one path segment",
            source: (local, "prod/../admin"),
            key: SQB_KEY,
            expected_code: 64,
            expected_error: "--sqb-target must hold only letters, digits, '_', '.' and '-', and more than dots",
        },
        ServeConnectedRefusalTestCase {
            description: "a target a router would read as the parent path",
            source: (local, ".."),
            key: SQB_KEY,
            expected_code: 64,
            expected_error: "--sqb-target must hold only letters, digits, '_', '.' and '-', and more than dots",
        },
        ServeConnectedRefusalTestCase {
            description: "a server URL with a query, which the route would be appended to",
            source: ("https://sqb.example.com/?hunter2=1", "prod"),
            key: SQB_KEY,
            expected_code: 64,
            expected_error: "naming no user or password and no query",
        },
    ];
    let warehouse = native_shop_warehouse();
    let files = tempfile::tempdir().expect("tokens directory");
    let tokens = tokens_file(files.path(), THREE_CALLERS);
    let published = std::sync::Arc::new(std::sync::Mutex::new((
        "\"1\"".to_owned(),
        whole_semantics(),
    )));
    let (port, _seen) = semantic_server(published, SQB_KEY);
    for test_case in test_cases {
        let (server, target) = test_case.source;
        let server: String = server.replace("{port}", &port.to_string());
        let (code, stderr) = connected_refusal(
            ((&server, target), test_case.key),
            warehouse.path(),
            &tokens,
        );
        assert_eq!(
            (
                code,
                stderr.contains(test_case.expected_error),
                stderr.contains("hunter2")
            ),
            (test_case.expected_code, true, false),
            "{}: {stderr}",
            test_case.description
        );
    }
}
