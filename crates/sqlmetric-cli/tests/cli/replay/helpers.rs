//! Replaying recorded corpora under `tests/replay` on `sqlmetric dev` over the PostgreSQL wire protocol, and how dev's outcomes differ from what each corpus records.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::helpers::dev_client;
use crate::test_types::DevServer;

/// A simple query's rows as text and its RowDescription's type oid and modifier for each column, as the wire carries them.
type WireAnswer = (Vec<Vec<String>>, Vec<(u32, i32)>);
/// The SQLSTATE, if it sends one, and the message a server refuses a statement with.
type Refusal = (Option<String>, String);

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay`, records for each query, one line per query: whether it answers, and with PostgreSQL's column names when PostgreSQL answers it, or the SQLSTATE and message dev refuses it with. Each query is prepared and run over the extended protocol, as Npgsql and pgjdbc send their catalog reads.
pub(crate) async fn replay_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the replay corpus");
    let corpus: toml::Table = text.parse().expect("the replay corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    let client = dev_client(server).await;
    let mut differences: Vec<String> = Vec::new();
    for query in queries {
        let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
        let (name, sql, recorded) = (
            field("name").expect("a name"),
            field("sql").expect("its sql"),
            field("dev").expect("its dev outcome"),
        );
        let postgres: Option<Vec<String>> = query.get("postgres_columns").map(|columns| {
            columns
                .as_array()
                .expect("a list of names")
                .iter()
                .map(|column| column.as_str().expect("a column name").to_owned())
                .collect()
        });
        let replayed: Result<Vec<String>, (String, String)> = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            replayed_columns(&client, sql),
        )
        .await
        .unwrap_or_else(|_| panic!("dev answers or refuses {name} within 30 seconds"));
        let columns: Option<Vec<String>> = replayed.as_ref().ok().cloned();
        assert!(
            !client.is_closed(),
            "dev keeps the connection open after {name}, so later queries are replayed too"
        );
        let outcome: &str = [
            (columns.is_none(), "fails"),
            (postgres.is_none(), "answers"),
            (columns == postgres, "same columns"),
            (true, "other columns"),
        ]
        .into_iter()
        .find_map(|(holds, outcome)| holds.then_some(outcome))
        .expect("the last outcome always holds");
        differences.extend((outcome != recorded).then(|| {
            format!("{name}: recorded {recorded:?}, dev now {outcome:?} with columns {columns:?}")
        }));
        differences.extend(
            (field("dev_error").is_some()
                && field("dev_error") != field("postgres_error")
                && field("fault").is_none())
            .then(|| {
                format!("{name}: dev's SQLSTATE differs from PostgreSQL's with no fault named")
            }),
        );
        differences.extend(
            replayed
                .as_ref()
                .err()
                .filter(|(code, message)| {
                    recorded == "fails"
                        && (Some(code.as_str()), Some(message.as_str()))
                            != (field("dev_error"), field("dev_message"))
                })
                .map(|(code, message)| {
                    format!(
                        "{name}: recorded {:?}: {:?}, dev now fails with {code:?}: {message:?}",
                        field("dev_error"),
                        field("dev_message")
                    )
                }),
        );
    }
    differences
}

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay` holding PostgreSQL's recorded answers, records for each query, one line per query: whether it answers, and with PostgreSQL's columns, column types and text rows when PostgreSQL answers it, or refuses it with PostgreSQL's SQLSTATE when PostgreSQL refuses it, and the columns, column types and rows dev answers when it records `dev_columns`, `dev_types` and `dev_rows`. Each query is sent over the simple protocol, as psql sends it, and its types are read both from that answer's row description and from a Describe of the prepared query, as pgjdbc and Npgsql read them.
pub(crate) async fn differential_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the differential corpus");
    let corpus: toml::Table = text.parse().expect("the differential corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    let names: HashMap<u32, String> = recorded_type_names();
    let client = dev_client(server).await;
    let mut wire: std::net::TcpStream = wire_connection(server);
    let mut differences: Vec<String> = Vec::new();
    for query in queries {
        let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
        let (name, sql, recorded) = (
            field("name").expect("a name"),
            field("sql").expect("its sql"),
            field("dev").expect("its dev outcome"),
        );
        assert!(
            query.get("postgres_columns").is_some() || field("postgres_error").is_some(),
            "{name} has PostgreSQL's answer recorded: run make bi-replay"
        );
        let postgres: Option<Vec<Vec<String>>> =
            query.get("postgres_columns").map(|_| recorded_table(query));
        let postgres_types: Option<Vec<String>> = query.get("postgres_types").map(text_values);
        let replayed: Result<WireAnswer, Refusal> = wire_table(&mut wire, sql, name);
        let refused_as_postgres: bool = replayed
            .as_ref()
            .err()
            .and_then(|(code, _)| code.as_deref())
            == field("postgres_error");
        let answered: Option<Vec<Vec<String>>> =
            replayed.as_ref().ok().map(|(table, _)| table.clone());
        let sent_types: Option<Vec<String>> = replayed
            .as_ref()
            .ok()
            .map(|(_, types)| type_texts(&names, types));
        let described_types: Option<Vec<String>> =
            client.prepare(sql).await.ok().map(|statement| {
                let types: Vec<(u32, i32)> = statement
                    .columns()
                    .iter()
                    .map(|column| (column.type_().oid(), column.type_modifier()))
                    .collect();
                type_texts(&names, &types)
            });
        assert!(
            !client.is_closed(),
            "dev keeps the connection open after {name}, so later queries are replayed too"
        );
        let typed_as_postgres: bool =
            sent_types == postgres_types && described_types == postgres_types;
        let outcome: &str = [
            (answered.is_none() && refused_as_postgres, "same error"),
            (answered.is_none(), "fails"),
            (postgres.is_none(), "answers"),
            (answered == postgres && typed_as_postgres, "same rows"),
            (true, "other rows"),
        ]
        .into_iter()
        .find_map(|(holds, outcome)| holds.then_some(outcome))
        .expect("the last outcome always holds");
        differences.extend((outcome != recorded).then(|| {
            format!(
                "{name}: recorded {recorded:?}, dev now {outcome:?} with {answered:?}, sent types {sent_types:?}, described types {described_types:?}"
            )
        }));
        let pinned: Option<(Vec<Vec<String>>, Vec<String>)> = query.get("dev_rows").map(|rows| {
            (
                std::iter::once(&query["dev_columns"])
                    .chain(rows.as_array().expect("dev_rows is a list of rows"))
                    .map(text_values)
                    .collect(),
                text_values(&query["dev_types"]),
            )
        });
        let dev_answer: Option<(Vec<Vec<String>>, Vec<String>)> =
            answered.clone().zip(sent_types.clone());
        differences.extend(
            pinned
                .filter(|pinned| outcome == recorded && dev_answer.as_ref() != Some(pinned))
                .map(|pinned| {
                    format!("{name}: recorded dev's columns and rows, then types {pinned:?}, dev now {dev_answer:?}")
                }),
        );
    }
    differences
}

/// How `server` now differs from the outcomes `corpus`, a file under `tests/replay` holding what dev did with each statement a BI tool sent, records, one line per statement: the columns and text rows it answered with, in the order a statement's `ORDER BY` sets and else in any order, or how many rows and their digest when it records `dev_row_count` and `dev_rows_sha256`, or the SQLSTATE and message it failed with. Each statement is sent over the simple protocol.
pub(crate) fn recorded_outcome_differences(server: &DevServer, corpus: &str) -> Vec<String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/replay")
        .join(corpus);
    let text: String = std::fs::read_to_string(&path).expect("read the recorded corpus");
    let corpus: toml::Table = text.parse().expect("the recorded corpus is TOML");
    let queries = corpus["query"].as_array().expect("[[query]] entries");
    assert!(!queries.is_empty(), "{} records statements", path.display());
    let in_order = |table: Vec<Vec<String>>, sorted: bool| -> Vec<Vec<String>> {
        let mut rows: Vec<Vec<String>> = table.iter().skip(1).cloned().collect();
        rows.sort_by_key(|row| (!sorted).then(|| row.clone()));
        table.into_iter().take(1).chain(rows).collect()
    };
    let mut wire: std::net::TcpStream = wire_connection(server);
    queries
        .iter()
        .filter_map(|query| {
            let field = |key: &str| query.get(key).and_then(toml::Value::as_str);
            let name: &str = field("name").expect("a name");
            let sql: String = bound(field("sql").expect("its sql"), query.get("params"));
            let sorted: bool = sql
                .split_whitespace()
                .collect::<Vec<&str>>()
                .join(" ")
                .to_ascii_uppercase()
                .contains("ORDER BY");
            let counted: Option<i64> = query.get("dev_row_count").and_then(toml::Value::as_integer);
            let recorded: Result<Vec<Vec<String>>, Refusal> = query
                .get("dev_columns")
                .map(|columns| {
                    counted.map_or_else(
                        || {
                            std::iter::once(columns)
                                .chain(query["dev_rows"].as_array().expect("rows"))
                                .map(text_values)
                                .collect()
                        },
                        |count| {
                            vec![
                                text_values(columns),
                                vec![
                                    format!("{count} rows"),
                                    field("dev_rows_sha256").expect("a digest").to_owned(),
                                ],
                            ]
                        },
                    )
                })
                .map(|table| in_order(table, sorted && counted.is_none()))
                .ok_or_else(|| {
                    (
                        field("dev_error").map(str::to_owned),
                        field("dev_message").expect("a message").to_owned(),
                    )
                });
            assert_eq!(
                field("dev") == Some("answers"),
                recorded.is_ok(),
                "{name} records columns and rows, or their count, exactly when dev answers it"
            );
            let replayed: Result<Vec<Vec<String>>, Refusal> = wire_table(&mut wire, &sql, name)
                .map(|(table, _)| without_release(table))
                .map(|table| {
                    counted.map_or_else(
                        || in_order(table.clone(), sorted),
                        |_| {
                            vec![
                                table[0].clone(),
                                vec![
                                    format!("{} rows", table.len() - 1),
                                    rows_digest(&in_order(table.clone(), sorted)[1..]),
                                ],
                            ]
                        },
                    )
                });
            (replayed != recorded)
                .then(|| format!("{name}: recorded {recorded:?}, dev now {replayed:?}"))
        })
        .collect()
}

/// `table` with dev's release in its `version()` text written as `<release>`, as `bi_flows.toml` records it, so a release changes no recorded answer.
fn without_release(table: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let release: String = format!("(sqlmetric dev {})", env!("CARGO_PKG_VERSION"));
    table
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|value| value.replace(&release, "(sqlmetric dev <release>)"))
                .collect()
        })
        .collect()
}

/// The SHA-256 `bi_flows.toml` records as `dev_rows_sha256` for `rows`, in their order, in hex, as DuckDB's `sha256` takes it: each value's text followed by U+001F, each row followed by U+001E.
fn rows_digest(rows: &[Vec<String>]) -> String {
    let text: String = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| format!("{value}\u{1f}"))
                .collect::<String>()
                + "\u{1e}"
        })
        .collect();
    duckdb::Connection::open_in_memory()
        .expect("an in-memory DuckDB")
        .query_row("SELECT sha256(?)", [text], |row| row.get(0))
        .expect("DuckDB's SHA-256 of the rows")
}

/// `sql` with each `$n` replaced by the `n`th of `params`, the text a tool bound it with, as an untyped literal, or NULL, which PostgreSQL types as it types an untyped text parameter.
fn bound(sql: &str, params: Option<&toml::Value>) -> String {
    let params: Vec<String> = params.map(text_values).unwrap_or_default();
    params
        .iter()
        .enumerate()
        .rev()
        .fold(sql.to_owned(), |sql, (index, value)| {
            let literal: String = Some(value).filter(|value| *value != "\\N").map_or_else(
                || "NULL".to_owned(),
                |value| format!("'{}'", value.replace('\'', "''")),
            );
            sql.replace(&format!("${}", index + 1), &literal)
        })
}

/// A differential query's recorded columns, then each of its recorded rows.
fn recorded_table(query: &toml::Value) -> Vec<Vec<String>> {
    std::iter::once(&query["postgres_columns"])
        .chain(query["postgres_rows"].as_array().expect("rows").iter())
        .map(text_values)
        .collect()
}

/// A TOML list of strings.
fn text_values(values: &toml::Value) -> Vec<String> {
    values
        .as_array()
        .expect("a list of strings")
        .iter()
        .map(|value| value.as_str().expect("a string").to_owned())
        .collect()
}

/// Each type's `typname` by its oid, as PostgreSQL 17 names it in the `pg_type` rows recorded for sqlmetric dev, so the names do not depend on dev's own answers.
fn recorded_type_names() -> HashMap<u32, String> {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../sqlmetric-serve/src/dev/pg_catalog/pg_type.jsonl");
    std::fs::read_to_string(path)
        .expect("read the recorded pg_type rows")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<serde_json::Value> =
                serde_json::from_str(line).expect("a recorded pg_type row");
            let text = |index: usize| row[index].as_str().expect("a text value").to_owned();
            (text(0).parse().expect("an oid"), text(1))
        })
        .collect()
}

/// Column types as the differential corpus writes them: each `typname`, then `:` and its type modifier when it has one; a type PostgreSQL 17 does not know is written as its oid.
fn type_texts(names: &HashMap<u32, String>, types: &[(u32, i32)]) -> Vec<String> {
    types
        .iter()
        .map(|(oid, modifier)| {
            std::iter::once(
                names
                    .get(oid)
                    .cloned()
                    .unwrap_or_else(|| format!("oid {oid}")),
            )
            .chain((*modifier != -1).then(|| modifier.to_string()))
            .collect::<Vec<String>>()
            .join(":")
        })
        .collect()
}

/// A connection to `server` that speaks the PostgreSQL protocol directly, so a simple query's row description, which client libraries do not expose, can be read whole; a read waits at most 30 seconds.
fn wire_connection(server: &DevServer) -> std::net::TcpStream {
    use std::io::Write;
    let mut stream: std::net::TcpStream =
        std::net::TcpStream::connect(("127.0.0.1", server.port)).expect("connect to sqlmetric dev");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(30)))
        .expect("set a read timeout");
    let body: Vec<u8> = ["user", "analyst", "database", "sqlmetric", ""]
        .iter()
        .flat_map(|text| text.bytes().chain(std::iter::once(0)))
        .collect();
    let length: i32 = i32::try_from(body.len() + 8).expect("a short startup message");
    let startup: Vec<u8> = [&length.to_be_bytes()[..], &196_608_i32.to_be_bytes(), &body].concat();
    stream
        .write_all(&startup)
        .expect("send the startup message");
    let messages: Vec<(u8, Vec<u8>)> = wire_messages(&mut stream, "the startup");
    assert!(
        messages
            .iter()
            .all(|(kind, body)| *kind != b'E' && (*kind != b'R' || body[..4] == [0; 4])),
        "dev accepts the connection without a password: {messages:?}"
    );
    stream
}

/// The column names `stream` answers `sql`, the query `name`s, with over the simple protocol, then each row as the text it sent, a NULL as `\N`, together with each column's type oid and type modifier from its row description; the SQLSTATE, if it sends one, and the message it is refused with when it fails.
fn wire_table(
    stream: &mut std::net::TcpStream,
    sql: &str,
    name: &str,
) -> Result<WireAnswer, Refusal> {
    use std::io::Write;
    let length: i32 = i32::try_from(sql.len() + 5).expect("a short query");
    let query: Vec<u8> = [b"Q".as_slice(), &length.to_be_bytes(), sql.as_bytes(), &[0]].concat();
    stream.write_all(&query).expect("send the query");
    let messages: Vec<(u8, Vec<u8>)> = wire_messages(stream, name);
    let bodies = |wanted: u8| {
        messages
            .iter()
            .filter(move |(kind, _)| *kind == wanted)
            .map(|(_, body)| body.as_slice())
    };
    let refusal: Option<Refusal> = bodies(b'E').next().map(|body| {
        let field = |kind: u8| {
            body.split(|byte| *byte == 0)
                .find(|field| field.first() == Some(&kind))
                .map(|field| String::from_utf8_lossy(&field[1..]).into_owned())
        };
        (field(b'C'), field(b'M').unwrap_or_default())
    });
    let (names, types): (Vec<String>, Vec<(u32, i32)>) = bodies(b'T')
        .next()
        .map(|mut body| {
            (0..take_int16(&mut body))
                .map(|_| {
                    let name: String = take_text(&mut body);
                    let _place: &[u8] = take(&mut body, 6);
                    let oid: u32 =
                        u32::from_be_bytes(take(&mut body, 4).try_into().expect("4 bytes"));
                    let _length: &[u8] = take(&mut body, 2);
                    let modifier: i32 = take_int32(&mut body);
                    let _format: &[u8] = take(&mut body, 2);
                    (name, (oid, modifier))
                })
                .unzip()
        })
        .unwrap_or_default();
    let rows = bodies(b'D').map(|mut body| {
        (0..take_int16(&mut body))
            .map(|_| {
                usize::try_from(take_int32(&mut body)).map_or_else(
                    |_| "\\N".to_owned(),
                    |length| String::from_utf8_lossy(take(&mut body, length)).into_owned(),
                )
            })
            .collect::<Vec<String>>()
    });
    let table: Vec<Vec<String>> = std::iter::once(names).chain(rows).collect();
    refusal.map_or(Ok((table, types)), Err)
}

/// The messages `stream` sends until it is ready for the next query, each as its kind and its body; `waiting_on` names what dev answers in the panic when it takes longer than the read timeout.
fn wire_messages(stream: &mut std::net::TcpStream, waiting_on: &str) -> Vec<(u8, Vec<u8>)> {
    std::iter::repeat_with(|| {
        let mut head: [u8; 5] = [0; 5];
        stream
            .read_exact(&mut head)
            .unwrap_or_else(|error| panic!("dev answers or refuses {waiting_on} within 30 seconds and keeps the connection open: {error}"));
        let length: usize = usize::try_from(i32::from_be_bytes(head[1..].try_into().expect("4 bytes")) - 4)
            .expect("a message length");
        let mut body: Vec<u8> = vec![0; length];
        stream.read_exact(&mut body).expect("a whole message");
        (head[0], body)
    })
    .take_while(|(kind, _)| *kind != b'Z')
    .collect()
}

/// The next `count` bytes of a message body, which then starts after them.
fn take<'body>(body: &mut &'body [u8], count: usize) -> &'body [u8] {
    let (head, rest): (&[u8], &[u8]) = body.split_at(count);
    *body = rest;
    head
}

/// The next two-byte integer of a message body.
fn take_int16(body: &mut &[u8]) -> i16 {
    i16::from_be_bytes(take(body, 2).try_into().expect("2 bytes"))
}

/// The next four-byte integer of a message body.
fn take_int32(body: &mut &[u8]) -> i32 {
    i32::from_be_bytes(take(body, 4).try_into().expect("4 bytes"))
}

/// The next NUL-terminated string of a message body.
fn take_text(body: &mut &[u8]) -> String {
    let end: usize = body
        .iter()
        .position(|byte| *byte == 0)
        .expect("a terminated string");
    let text: String = String::from_utf8_lossy(take(body, end)).into_owned();
    let _nul: &[u8] = take(body, 1);
    text
}

/// The names of the columns `client` answers `sql` with, prepared then run, or None when it fails either. tokio-postgres reads every column in binary, so a query with a column of `aclitem`, which PostgreSQL has no binary output for and pgjdbc and Npgsql read as text, runs over the simple protocol instead.
async fn replayed_columns(
    client: &tokio_postgres::Client,
    sql: &str,
) -> Result<Vec<String>, (String, String)> {
    let refused = |error: tokio_postgres::Error| {
        let database = error.as_db_error();
        (
            database.map_or_else(String::new, |error| error.code().code().to_owned()),
            database.map_or_else(|| error.to_string(), |error| error.message().to_owned()),
        )
    };
    let statement: tokio_postgres::Statement = client.prepare(sql).await.map_err(refused)?;
    let text_only: bool = statement.columns().iter().any(|column| {
        matches!(
            *column.type_(),
            tokio_postgres::types::Type::ACLITEM | tokio_postgres::types::Type::ACLITEM_ARRAY
        )
    });
    if text_only {
        drop(client.simple_query(sql).await.map_err(refused)?);
    } else {
        drop(client.query(&statement, &[]).await.map_err(refused)?);
    }
    Ok(statement
        .columns()
        .iter()
        .map(|column| column.name().to_owned())
        .collect())
}
