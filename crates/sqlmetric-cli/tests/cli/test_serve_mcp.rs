//! `sqlmetric serve --http`: MCP clients sign in with a bearer token, a token of the tokens file or an OAuth access token, and read their own caller's views, answered as `sqlmetric query --sql` answers with the caller's context.

use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};

use crate::helpers::{
    block_on, csv_differences, ed25519_key, epoch_seconds, free_port, http_answer, key_server,
    mcp_answer, mcp_query_csv, native_shop_warehouse, query_csv, shop_root, signed_token,
    tokens_file,
};
use crate::mcp_helpers::{mcp_serve_server, mcp_serve_server_at};
use crate::test_types::{ServeAccessTokenTestCase, ServeMcpTestCase};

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

/// The three callers of the tokens file.
const THREE_CALLERS: &[(&str, &str, &str)] = &[
    (DACH.1, "dach", "{ region = \"DACH\" }"),
    (NORDICS.1, "nordics", "{ region = \"Nordics\" }"),
    (NO_REGION.1, "everyone", "{}"),
];

/// Revenue by region and channel over the rls view, which shows each caller its own region only.
const BY_REGION: &str = "SELECT customer__region__region_name, orders.channel, orders.revenue \
                         FROM regional_sales GROUP BY 1, 2";

/// The issuer of the tests' access tokens; never fetched, since the tokens file names its keys' URL apart.
const ISSUER: &str = "https://issuer.example";

/// A token whose header names no algorithm a key signs with, `none`, written out by hand, as no library signs one.
const UNSIGNED_TOKEN: &str = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIiwia2lkIjoiazEifQ.\
                              eyJpc3MiOiJodHRwczovL2lzc3Vlci5leGFtcGxlIiwiYXVkIjoieCIsInN1YiI6ImFuYSIsImV4cCI6NDEwMjQ0NDgwMCwicmVnaW9uIjoiREFDSCJ9.";

#[test]
fn given_callers_of_the_tokens_file_when_calling_mcp_tools_then_each_reads_its_own_views_as_sqlmetric_query_does()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let files = tempfile::tempdir().expect("tokens directory");
        let tokens: String = format!(
            "--tokens={}",
            tokens_file(files.path(), THREE_CALLERS).display()
        );
        let server = mcp_serve_server((&shop_root(), warehouse.path()), &[&tokens, "--no-cache"]);
        let port: u16 = server.port;
        let test_cases = [
            ServeMcpTestCase {
                description: "a request without a token is refused with a challenge",
                token: None,
                method: "tools/list",
                params: "{}",
                expected_status: 401,
                expected_part: "this server answers only requests with a bearer token",
            },
            ServeMcpTestCase {
                description: "a token's hash is not its token",
                token: Some(DACH.1),
                method: "tools/list",
                params: "{}",
                expected_status: 401,
                expected_part: "the token is no caller's",
            },
            ServeMcpTestCase {
                description: "initializing names the protocol version the client asked for",
                token: Some(DACH.0),
                method: "initialize",
                params: r#"{"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}"#,
                expected_status: 200,
                expected_part: r#""protocolVersion":"2025-06-18""#,
            },
            ServeMcpTestCase {
                description: "the three tools are listed",
                token: Some(DACH.0),
                method: "tools/list",
                params: "{}",
                expected_status: 200,
                expected_part: r#""name":"query_metrics""#,
            },
            ServeMcpTestCase {
                description: "searching finds the rls view by its metric for a caller with a region",
                token: Some(DACH.0),
                method: "tools/call",
                params: r#"{"name": "search_metrics", "arguments": {"query": "revenue"}}"#,
                expected_status: 200,
                expected_part: r#""view":"regional_sales""#,
            },
            ServeMcpTestCase {
                description: "describing the rls view lists its revenue metric",
                token: Some(DACH.0),
                method: "tools/call",
                params: r#"{"name": "describe_view", "arguments": {"view": "regional_sales"}}"#,
                expected_status: 200,
                expected_part: r#""name":"orders.revenue","type":"#,
            },
            ServeMcpTestCase {
                description: "the rls view is no view at all for a caller whose context names no region",
                token: Some(NO_REGION.0),
                method: "tools/call",
                params: r#"{"name": "describe_view", "arguments": {"view": "regional_sales"}}"#,
                expected_status: 200,
                expected_part: "you read no view named regional_sales",
            },
            ServeMcpTestCase {
                description: "a query answers its columns and rows, saying whether they were cut",
                token: Some(DACH.0),
                method: "tools/call",
                params: r#"{"name": "query_metrics", "arguments": {"sql": "SELECT orders.revenue FROM sales"}}"#,
                expected_status: 200,
                expected_part: r#""truncated":false}"#,
            },
            ServeMcpTestCase {
                description: "a session statement is no query",
                token: Some(DACH.0),
                method: "tools/call",
                params: r#"{"name": "query_metrics", "arguments": {"sql": "SET search_path = public"}}"#,
                expected_status: 200,
                expected_part: "a semantic query is one SELECT statement",
            },
            ServeMcpTestCase {
                description: "two statements are refused",
                token: Some(DACH.0),
                method: "tools/call",
                params: r#"{"name": "query_metrics", "arguments": {"sql": "SELECT 1; SELECT 2"}}"#,
                expected_status: 200,
                expected_part: "a semantic query is one SELECT statement",
            },
            ServeMcpTestCase {
                description: "a method MCP does not have is answered with JSON-RPC's error",
                token: Some(DACH.0),
                method: "resources/list",
                params: "{}",
                expected_status: 200,
                expected_part: r#""code":-32601"#,
            },
        ];
        for test_case in test_cases {
            let params: Value = serde_json::from_str(test_case.params).expect("JSON params");
            let (status, answer) =
                mcp_answer(port, test_case.token, (test_case.method, params)).await;
            let answer: String = answer.to_string();
            assert!(
                status == test_case.expected_status && answer.contains(test_case.expected_part),
                "{}: {status} {answer}",
                test_case.description
            );
        }
        let target: String = format!(
            "--target={}",
            warehouse.path().join("shop.duckdb").display()
        );
        for (token, region) in [(DACH.0, "DACH"), (NORDICS.0, "Nordics")] {
            let over_mcp: String = mcp_query_csv(port, Some(token), BY_REGION).await;
            let context: String = format!("region={region}");
            let as_query: String = query_csv(&target, &["--sql", BY_REGION, "--context", &context]);
            assert_eq!(
                (
                    over_mcp.lines().count(),
                    csv_differences(&over_mcp, &as_query)
                ),
                (as_query.lines().count(), Vec::<String>::new()),
                "{region}: MCP answers as sqlmetric query --sql does with the caller's context"
            );
            assert!(
                over_mcp
                    .lines()
                    .skip(1)
                    .all(|row| row.starts_with(&format!("\"{region}\""))),
                "{region}: only its own region's rows: {over_mcp}"
            );
        }
        let (status, head, _) = http_answer(port, ("GET", "/mcp"), Some(DACH.0), "").await;
        assert_eq!(status, 405, "MCP is answered only by POST: {head}");
        let (status, _, _) = http_answer(
            port,
            ("GET", "/.well-known/oauth-protected-resource"),
            None,
            "",
        )
        .await;
        assert_eq!(status, 404, "no OAuth metadata without an [oauth] table");
    });
}

#[test]
fn given_oauth_access_tokens_when_signing_in_to_mcp_then_only_valid_ones_sign_in_and_read_their_claims_region()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let (issuer_key, issuer_jwk) = ed25519_key(7, "k1");
        let (other_key, _) = ed25519_key(9, "k1");
        let (rotated_key, rotated_jwk) = ed25519_key(11, "k2");
        let keys: Arc<Mutex<String>> =
            Arc::new(Mutex::new(json!({ "keys": [issuer_jwk] }).to_string()));
        let keys_port: u16 = key_server(Arc::clone(&keys));
        let port: u16 = free_port();
        let resource: String = format!("http://127.0.0.1:{port}/mcp");
        let files = tempfile::tempdir().expect("tokens directory");
        let path = tokens_file(files.path(), THREE_CALLERS);
        let callers: String = std::fs::read_to_string(&path).expect("the tokens file");
        std::fs::write(
            &path,
            format!(
                "{callers}[oauth]\nissuer = \"{ISSUER}\"\nresource = \"{resource}\"\n\
                 jwks_uri = \"http://127.0.0.1:{keys_port}/jwks\"\n\n[oauth.context]\nregion = \"region\"\n"
            ),
        )
        .expect("write the tokens file");
        let tokens: String = format!("--tokens={}", path.display());
        let _server = mcp_serve_server_at(
            (&shop_root(), warehouse.path()),
            ("--http=127.0.0.1:{port}", port),
            &[&tokens, "--no-cache"],
        );
        let (status, _, metadata) = http_answer(
            port,
            ("GET", "/.well-known/oauth-protected-resource/mcp"),
            None,
            "",
        )
        .await;
        let metadata: Value = serde_json::from_str(&metadata).unwrap_or_default();
        assert_eq!(
            (
                status,
                &metadata["resource"],
                &metadata["authorization_servers"]
            ),
            (200, &json!(resource), &json!([ISSUER])),
            "the protected resource metadata names the resource and its issuer"
        );
        let (status, head, _) = http_answer(port, ("POST", "/mcp"), None, "{}").await;
        assert!(
            status == 401
                && head.contains(&format!(
                    "resource_metadata=\"http://127.0.0.1:{port}/.well-known/oauth-protected-resource/mcp\""
                )),
            "a request without a token is pointed to the metadata: {head}"
        );
        let claims = |changed: &[(&str, Value)], removed: &[&str]| -> Value {
            let mut claims: Map<String, Value> = Map::new();
            claims.insert("iss".to_owned(), json!(ISSUER));
            claims.insert("aud".to_owned(), json!(resource));
            claims.insert("sub".to_owned(), json!("ana"));
            claims.insert("exp".to_owned(), json!(epoch_seconds() + 600));
            claims.insert("region".to_owned(), json!("DACH"));
            claims.extend(
                changed
                    .iter()
                    .map(|(claim, value)| ((*claim).to_owned(), value.clone())),
            );
            removed.iter().for_each(|claim| {
                claims.remove(*claim);
            });
            Value::Object(claims)
        };
        let public_key: Vec<u8> = {
            let x: &str = issuer_jwk["x"].as_str().expect("the public key");
            x.bytes().collect()
        };
        let hmac_key: jsonwebtoken::EncodingKey =
            jsonwebtoken::EncodingKey::from_secret(&public_key).expect("an HMAC key");
        let issuer = (&issuer_key, jsonwebtoken::Algorithm::EdDSA);
        let other = (&other_key, jsonwebtoken::Algorithm::EdDSA);
        let hmac = (&hmac_key, jsonwebtoken::Algorithm::HS256);
        let valid: Value = claims(&[], &[]);
        let test_cases = [
            ServeAccessTokenTestCase {
                description: "a token the issuer signed for this server signs its caller in",
                token: signed_token(issuer, Some("k1"), &valid),
                expected_status: 200,
                expected_part: r#""name":"query_metrics""#,
            },
            ServeAccessTokenTestCase {
                description: "a token without a kid is checked with the issuer's only key",
                token: signed_token(issuer, None, &valid),
                expected_status: 200,
                expected_part: r#""name":"query_metrics""#,
            },
            ServeAccessTokenTestCase {
                description: "a token naming the algorithm none",
                token: UNSIGNED_TOKEN.to_owned(),
                expected_status: 401,
                expected_part: "the token is not a JWT this server reads",
            },
            ServeAccessTokenTestCase {
                description: "a token signed by HMAC with the issuer's public key as the secret",
                token: signed_token(hmac, Some("k1"), &valid),
                expected_status: 401,
                expected_part: "the token's algorithm is not one its signing key is for",
            },
            ServeAccessTokenTestCase {
                description: "a token signed by another key under the issuer's kid",
                token: signed_token(other, Some("k1"), &valid),
                expected_status: 401,
                expected_part: "the token's signature does not verify",
            },
            ServeAccessTokenTestCase {
                description: "a token of another issuer",
                token: signed_token(
                    issuer,
                    Some("k1"),
                    &claims(&[("iss", json!("https://elsewhere.example"))], &[]),
                ),
                expected_status: 401,
                expected_part: "the token was not issued by this server's issuer",
            },
            ServeAccessTokenTestCase {
                description: "a token for another resource",
                token: signed_token(
                    issuer,
                    Some("k1"),
                    &claims(&[("aud", json!("https://other.example/mcp"))], &[]),
                ),
                expected_status: 401,
                expected_part: "the token is not for this server",
            },
            ServeAccessTokenTestCase {
                description: "a token that expired longer ago than the leeway",
                token: signed_token(
                    issuer,
                    Some("k1"),
                    &claims(&[("exp", json!(epoch_seconds() - 120))], &[]),
                ),
                expected_status: 401,
                expected_part: "the token has expired",
            },
            ServeAccessTokenTestCase {
                description: "a token valid only later than the leeway",
                token: signed_token(
                    issuer,
                    Some("k1"),
                    &claims(&[("nbf", json!(epoch_seconds() + 120))], &[]),
                ),
                expected_status: 401,
                expected_part: "the token is not valid yet",
            },
            ServeAccessTokenTestCase {
                description: "a token without an expiry",
                token: signed_token(issuer, Some("k1"), &claims(&[], &["exp"])),
                expected_status: 401,
                expected_part: "the token has no exp claim",
            },
            ServeAccessTokenTestCase {
                description: "a token naming no caller",
                token: signed_token(issuer, Some("k1"), &claims(&[], &["sub"])),
                expected_status: 401,
                expected_part: "the token has no sub claim naming its caller",
            },
            ServeAccessTokenTestCase {
                description: "a token without the claim a context key is read from signs no default caller in",
                token: signed_token(issuer, Some("k1"), &claims(&[], &["region"])),
                expected_status: 401,
                expected_part: "the token has no region claim, which gives its caller's region",
            },
            ServeAccessTokenTestCase {
                description: "a context claim that is a list",
                token: signed_token(
                    issuer,
                    Some("k1"),
                    &claims(
                        &[(
                            "region",
                            serde_json::from_str(r#"["DACH", "Nordics"]"#).expect("a JSON claim"),
                        )],
                        &[],
                    ),
                ),
                expected_status: 401,
                expected_part: "the token's region claim is not text, a whole number or a boolean",
            },
            ServeAccessTokenTestCase {
                description: "a token naming a key the issuer does not publish",
                token: signed_token(issuer, Some("k9"), &valid),
                expected_status: 401,
                expected_part: "the token's signing key is none of the issuer's",
            },
        ];
        for test_case in test_cases {
            let (status, answer) =
                mcp_answer(port, Some(&test_case.token), ("tools/list", json!({}))).await;
            let answer: String = answer.to_string();
            assert!(
                status == test_case.expected_status && answer.contains(test_case.expected_part),
                "{}: {status} {answer}",
                test_case.description
            );
        }
        for (region, token) in [("DACH", DACH.0), ("Nordics", NORDICS.0)] {
            let access_token: String = signed_token(
                issuer,
                Some("k1"),
                &claims(&[("region", json!(region))], &[]),
            );
            let over_access_token: String =
                mcp_query_csv(port, Some(&access_token), BY_REGION).await;
            let over_token: String = mcp_query_csv(port, Some(token), BY_REGION).await;
            assert_eq!(
                (
                    over_access_token.lines().count() > 1,
                    over_access_token == over_token
                ),
                (true, true),
                "{region}: an access token's region reads what a token of the same region reads"
            );
        }
        *keys.lock().expect("the published keys") =
            json!({ "keys": [issuer_jwk, rotated_jwk] }).to_string();
        let rotated: String = signed_token(
            (&rotated_key, jsonwebtoken::Algorithm::EdDSA),
            Some("k2"),
            &valid,
        );
        let (status, _) = mcp_answer(port, Some(&rotated), ("tools/list", json!({}))).await;
        assert_eq!(
            status, 401,
            "keys fetched moments ago are not fetched again for an unknown kid"
        );
        tokio::time::sleep(std::time::Duration::from_secs(11)).await;
        let (status, answer) = mcp_answer(port, Some(&rotated), ("tools/list", json!({}))).await;
        assert_eq!(
            status, 200,
            "a rotated key is fetched once the keys are older than the refresh interval: {answer}"
        );
    });
}
