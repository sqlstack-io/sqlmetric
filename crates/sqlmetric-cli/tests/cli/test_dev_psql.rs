//! `sqlmetric dev` through psql: its meta commands describing the semantic views, and its queries answering as `sqlmetric query` does.

use crate::helpers::{
    csv_differences, dev_server, native_shop_warehouse, psql_csv, query_csv, shop_root,
};
use crate::test_types::{DevDriverCatalogTestCase, DevDriverParityTestCase};

#[test]
#[ignore = "needs psql on PATH; run with make test-drivers"]
fn given_psql_when_describing_dev_then_its_meta_commands_list_the_views_columns_and_functions() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "\\dt lists the semantic views and nothing else",
            step: &["\\dt"],
            expected_csv: "Schema,Name,Type,Owner\n\
                           public,finance,table,postgres\n\
                           public,merchandising,table,postgres\n\
                           public,sales,table,postgres\n\
                           public,web_funnel,table,postgres\n",
        },
        DevDriverCatalogTestCase {
            description: "\\dt+ adds each view's size, nothing stored, and no description",
            step: &["\\dt+ web_funnel"],
            expected_csv: "Schema,Name,Type,Owner,Persistence,Access method,Size,Description\n\
                           public,web_funnel,table,postgres,permanent,,0 bytes,\n",
        },
        DevDriverCatalogTestCase {
            description: "\\d gives each column of a view its warehouse type",
            step: &["\\d web_funnel"],
            expected_csv: "Column,Type,Collation,Nullable,Default\n\
                           metric_time__day,timestamp without time zone,,,\n\
                           metric_time__week,timestamp without time zone,,,\n\
                           metric_time__month,timestamp without time zone,,,\n\
                           metric_time__quarter,timestamp without time zone,,,\n\
                           metric_time__year,timestamp without time zone,,,\n\
                           conversion_rate,double precision,,,\n\
                           sessions.session_count,numeric,,,\n\
                           sessions.visitors,bigint,,,\n",
        },
        DevDriverCatalogTestCase {
            description: "\\dT lists no types of the project's own, and \\dn its one schema",
            step: &["\\dT", "\\dn"],
            expected_csv: "Schema,Name,Description\nName,Owner\npublic,pg_database_owner\n",
        },
        DevDriverCatalogTestCase {
            description: "\\l, which psql 17 reads with the columns of the server version dev reports, \
                          lists dev's database beside PostgreSQL's, and \\du the bootstrap superuser",
            step: &["\\l", "\\du"],
            expected_csv: "Name,Owner,Encoding,Locale Provider,Collate,Ctype,Locale,ICU Rules,Access privileges\n\
                           postgres,postgres,UTF8,libc,C,C,,,\n\
                           sqlmetric,postgres,UTF8,libc,C,C,,,\n\
                           template0,postgres,UTF8,libc,C,C,,,\"=c/postgres\npostgres=CTc/postgres\"\n\
                           template1,postgres,UTF8,libc,C,C,,,\"=c/postgres\npostgres=CTc/postgres\"\n\
                           Role name,Attributes\n\
                           postgres,\"Superuser, Create role, Create DB, Replication, Bypass RLS\"\n",
        },
        DevDriverCatalogTestCase {
            description: "\\df writes each function's result and arguments as PostgreSQL 17 does: \
                          defaults, OUT arguments, quoted types and ordered-set aggregates",
            step: &[
                "\\df json_populate_record",
                "\\df pg_get_keywords",
                "\\df rank",
                "\\df ts_debug",
            ],
            expected_csv: "Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,json_populate_record,anyelement,\"base anyelement, from_json json, use_json_as_text boolean DEFAULT false\",func\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,pg_get_keywords,SETOF record,\"OUT word text, OUT catcode \"\"char\"\", OUT barelabel boolean, OUT catdesc text, OUT baredesc text\",func\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,rank,bigint,,window\n\
                           pg_catalog,rank,bigint,\"VARIADIC \"\"any\"\" ORDER BY VARIADIC \"\"any\"\"\",agg\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,ts_debug,SETOF record,\"config regconfig, document text, OUT alias text, OUT description text, OUT token text, OUT dictionaries regdictionary[], OUT dictionary regdictionary, OUT lexemes text[]\",func\n\
                           pg_catalog,ts_debug,SETOF record,\"document text, OUT alias text, OUT description text, OUT token text, OUT dictionaries regdictionary[], OUT dictionary regdictionary, OUT lexemes text[]\",func\n",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            psql_csv(&server, &(test_case.step.join("\n") + "\n")),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs psql on PATH; run with make test-drivers"]
fn given_psql_when_querying_dev_then_rows_match_sqlmetric_query() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverParityTestCase {
            description: "a query psql sends whole, over the simple protocol",
            step: &[
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales GROUP BY 1;",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
            ],
        },
        DevDriverParityTestCase {
            description: "psql's \\bind, a parameter bound over the extended protocol",
            step: &[
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales \
                 WHERE \"orders.channel\" = $1 GROUP BY 1 \\bind web \\g",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
                "--where",
                "orders.channel = 'web'",
            ],
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            csv_differences(
                &psql_csv(&server, &(test_case.step.join("\n") + "\n")),
                &query_csv(&target, test_case.expected_as_query)
            ),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}
