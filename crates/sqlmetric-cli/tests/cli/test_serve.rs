//! `sqlmetric serve`: MCP clients sign in with a bearer token and read their own caller's views, over HTTPS when other machines can reach the server.

use crate::helpers::{
    SQB_LOCATION, block_on, broken_semantics, cached_answers, connected_refusal, connected_server,
    dev_output, dev_server, follower_read_twice, free_port, let_target_settle, mcp_answer,
    mcp_query_csv, native_shop_warehouse, self_signed_certificate, semantic_server,
    semantics_without_finance, serve_server, serve_server_at, shop_root, sqlmetric, tokens_file,
    whole_semantics,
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
const BY_REGION: &str = "SELECT customer__region__region_name, orders.channel, orders.revenue \
                         FROM regional_sales GROUP BY 1, 2";

/// Revenue over a view every caller reads.
const REVENUE: &str = "SELECT orders.revenue FROM sales";

/// The service-account key the fake SQLBuild server accepts.
const SQB_KEY: &str = "sqb_sa_7d2c41f0";

/// The finance view, as `listed_views` names it.
const FINANCE_VIEW: &str = "finance";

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
            expected_regions: &[&["DACH"], &["Nordics"], &["DACH"]],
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
                answers.push(mcp_query_csv(server.port, Some(token), BY_REGION).await);
            }
            let kept: usize = cached_answers(cache.path());
            let mut as_dev_answers: Vec<String> = Vec::new();
            for (_, context) in test_case.callers {
                let dev = dev_server(
                    (&shop_root(), warehouse.path()),
                    &["--context", context, "--no-cache"],
                );
                as_dev_answers.push(mcp_query_csv(dev.port, None, BY_REGION).await);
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
                description: "a token no caller has is refused",
                token: "[REDACTED:password]",
                expected_status: 401,
                expected_views: &[],
            },
            ServeSignInTestCase {
                description: "a token's hash is not its token",
                token: DACH.1,
                expected_status: 401,
                expected_views: &[],
            },
            ServeSignInTestCase {
                description: "a caller with a region reads the rls view, and no model",
                token: DACH.0,
                expected_status: 200,
                expected_views: &[
                    "finance",
                    "merchandising",
                    "regional_sales",
                    "sales",
                    "web_funnel",
                ],
            },
            ServeSignInTestCase {
                description: "the rls view is left out for a caller whose context names no region",
                token: NO_REGION.0,
                expected_status: 200,
                expected_views: &["finance", "merchandising", "sales", "web_funnel"],
            },
        ];
        for test_case in test_cases {
            let status: u16 = signed_in_status(server.port, test_case.token).await;
            let mut views: Vec<String> = listed_views(server.port, Some(test_case.token)).await;
            views.sort();
            assert_eq!(
                (status, views),
                (
                    test_case.expected_status,
                    test_case
                        .expected_views
                        .iter()
                        .map(|view| (*view).to_owned())
                        .collect::<Vec<String>>()
                ),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_clients_signing_in_when_the_server_runs_then_no_token_or_hash_is_written() {
    block_on(async {
        let test_cases = [ServeLogTestCase {
            description: "three callers sign in and query, then a token no caller has and a hash try to",
            tokens: &[DACH.0, NORDICS.0, NO_REGION.0, RENEWED.0, DACH.1],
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
            expected_stdout: &[
                "signing in 3 callers by token:\n",
                "  dach: 5 semantic views: finance, merchandising, regional_sales, sales, web_funnel\n",
                "  everyone: 4 semantic views: finance, merchandising, sales, web_funnel\n",
            ],
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let files = tempfile::tempdir().expect("tokens directory");
            let tokens: String = format!(
                "--tokens={}",
                tokens_file(files.path(), THREE_CALLERS).display()
            );
            let server = serve_server((&shop_root(), warehouse.path()), &[&tokens, "--no-cache"]);
            for token in test_case.tokens {
                mcp_query_csv(server.port, Some(token), REVENUE).await;
            }
            let (stdout, stderr) = dev_output(server);
            let leaked: Vec<&str> = test_case
                .secrets
                .iter()
                .filter(|secret| stdout.contains(*secret) || stderr.contains(*secret))
                .copied()
                .collect();
            let printed: Vec<bool> = test_case
                .expected_stdout
                .iter()
                .map(|line| stdout.contains(line))
                .collect();
            assert_eq!(
                (leaked, printed),
                (
                    Vec::<&str>::new(),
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
            tokens: &[DACH.0, RENEWED.0],
            expected_before: &[200, 401],
            expected_after: &[401, 200],
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let files = tempfile::tempdir().expect("tokens directory");
            let path = tokens_file(files.path(), test_case.before);
            let tokens: String = format!("--tokens={}", path.display());
            let mut statuses: Vec<Vec<u16>> = Vec::new();
            for callers in [test_case.before, test_case.after] {
                tokens_file(files.path(), callers);
                let server =
                    serve_server((&shop_root(), warehouse.path()), &[&tokens, "--no-cache"]);
                let mut signed_in: Vec<u16> = Vec::new();
                for token in test_case.tokens {
                    signed_in.push(signed_in_status(server.port, token).await);
                }
                statuses.push(signed_in);
            }
            assert_eq!(
                statuses,
                [test_case.expected_before, test_case.expected_after],
                "{}: a restart reads the tokens file again",
                test_case.description
            );
        }
    });
}

#[test]
fn given_no_address_or_one_other_machines_reach_without_tls_when_serving_then_it_is_refused() {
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
            listen: "--http=0.0.0.0:54390",
            expected_stderr: "error: refusing to listen on 0.0.0.0:54390, which is not a loopback address, without TLS: give a certificate and key\n",
        },
        ServeListenTestCase {
            description: "every IPv6 address",
            listen: "--http=[::]:54390",
            expected_stderr: "error: refusing to listen on [::]:54390, which is not a loopback address, without TLS: give a certificate and key\n",
        },
        ServeListenTestCase {
            description: "no --http, serve's only listener, explained before clap's list",
            listen: "--no-cache",
            expected_stderr: "error: sqlmetric serve answers MCP clients only at --http ADDRESS:PORT, such as --http 127.0.0.1:8080 (or --http 0.0.0.0:8443 with --tls-cert and --tls-key for other machines); pass it\nerror: the following required arguments were not provided:\n  --http <ADDRESS:PORT>\n",
        },
        ServeListenTestCase {
            description: "--listen, which serve does not take",
            listen: "--listen=127.0.0.1:5432",
            expected_stderr: "error: unexpected argument '--listen' found",
        },
    ];
    for test_case in test_cases {
        let (code, stdout, stderr) =
            sqlmetric(&shop_root(), &["serve", &target, &tokens, test_case.listen]);
        assert_eq!(
            (
                code,
                stdout.as_str(),
                stderr.contains(test_case.expected_stderr)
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
        let (code, _, stderr) = sqlmetric(
            &shop_root(),
            &["serve", &target, &tokens, "--http=127.0.0.1:0"],
        );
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
fn given_a_certificate_when_serving_on_every_address_then_only_https_requests_are_answered() {
    let test_cases = [
        ServeTlsTestCase {
            description: "over HTTPS, a caller signs in and reads its region",
            scheme: "https",
            expected_answered: true,
            expected_rows: 2,
        },
        ServeTlsTestCase {
            description: "over plain HTTP, nothing is answered, so the token never crosses in clear",
            scheme: "http",
            expected_answered: false,
            expected_rows: 0,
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
        ("--http=0.0.0.0:{port}", free_port()),
        &[&tokens, &tls_cert, &tls_key, "--no-cache"],
    );
    let body: String = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "query_metrics", "arguments": {"sql": BY_REGION}}
    })
    .to_string();
    for test_case in test_cases {
        let answered: std::process::Output = std::process::Command::new("curl")
            .args(["--silent", "--show-error", "--insecure", "--max-time", "20"])
            .args(["--header", "Content-Type: application/json"])
            .args(["--header", "Accept: application/json, text/event-stream"])
            .args(["--header", &format!("Authorization: Bearer {}", DACH.0)])
            .args(["--data", &body])
            .arg(format!(
                "{}://localhost:{}/mcp",
                test_case.scheme, server.port
            ))
            .output()
            .expect("curl runs");
        let answer: serde_json::Value =
            serde_json::from_slice(&answered.stdout).unwrap_or_default();
        let rows: Vec<serde_json::Value> = answer["result"]["structuredContent"]["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            (
                answer.is_object(),
                rows.iter().filter(|row| row[0] == "DACH").count(),
                rows.len(),
            ),
            (
                test_case.expected_answered,
                test_case.expected_rows,
                test_case.expected_rows
            ),
            "{}: {answer} {}",
            test_case.description,
            String::from_utf8_lossy(&answered.stderr)
        );
    }
}

#[test]
fn given_a_connected_server_when_its_target_publishes_a_new_semantic_layer_then_requests_after_read_it()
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
        let first_views: Vec<String> = listed_views(server.port, Some(DACH.0)).await;
        for test_case in &test_cases {
            *published.lock().expect("publish") =
                (test_case.etag.to_owned(), (test_case.published)());
            let asked: usize = seen.lock().expect("requests").len();
            follower_read_twice(&seen, asked);
            let views: Vec<String> = listed_views(server.port, Some(DACH.0)).await;
            assert_eq!(
                views.contains(&FINANCE_VIEW.to_owned()),
                test_case.expected_finance,
                "{}: {views:?}",
                test_case.description
            );
        }
        let heads: Vec<String> = seen.lock().expect("requests").clone();
        let route: String = format!(
            "get /api/control/locations/{SQB_LOCATION}/targets/prod/snapshot-documents/semantic "
        );
        assert_eq!(
            (
                first_views.contains(&FINANCE_VIEW.to_owned()),
                heads.iter().all(|head| head.starts_with(&route)),
                heads
                    .iter()
                    .all(|head| head.contains(&format!("authorization: bearer {SQB_KEY}"))),
                heads
                    .iter()
                    .any(|head| head.contains(&format!("if-none-match: {first_etag}"))),
            ),
            (false, true, true, true),
            "the first publication has no finance view, and each read asks for the target's semantic document with the key, sending back the ETag it holds: {heads:?}"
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
