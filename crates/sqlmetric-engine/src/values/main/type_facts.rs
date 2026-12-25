//! What PostgreSQL 17's `pg_type` records for each type the engine computes with.

use crate::values::models::{CatalogType, PgType, TypeFacts};

/// The facts PostgreSQL 17 records for `pg_type`.
pub(crate) fn type_facts(pg_type: PgType) -> TypeFacts {
    match pg_type {
        PgType::Bool => TypeFacts {
            oid: 16,
            name: "boolean",
            category: 'B',
            preferred: true,
        },
        PgType::Int2 => TypeFacts {
            oid: 21,
            name: "smallint",
            category: 'N',
            preferred: false,
        },
        PgType::Int4 => TypeFacts {
            oid: 23,
            name: "integer",
            category: 'N',
            preferred: false,
        },
        PgType::Int8 => TypeFacts {
            oid: 20,
            name: "bigint",
            category: 'N',
            preferred: false,
        },
        PgType::Float4 => TypeFacts {
            oid: 700,
            name: "real",
            category: 'N',
            preferred: false,
        },
        PgType::Float8 => TypeFacts {
            oid: 701,
            name: "double precision",
            category: 'N',
            preferred: true,
        },
        PgType::Numeric => TypeFacts {
            oid: 1700,
            name: "numeric",
            category: 'N',
            preferred: false,
        },
        PgType::Text => TypeFacts {
            oid: 25,
            name: "text",
            category: 'S',
            preferred: true,
        },
        PgType::Date => TypeFacts {
            oid: 1082,
            name: "date",
            category: 'D',
            preferred: false,
        },
        PgType::Time => TypeFacts {
            oid: 1083,
            name: "time without time zone",
            category: 'D',
            preferred: false,
        },
        PgType::Timestamp => TypeFacts {
            oid: 1114,
            name: "timestamp without time zone",
            category: 'D',
            preferred: false,
        },
        PgType::TimestampTz => TypeFacts {
            oid: 1184,
            name: "timestamp with time zone",
            category: 'D',
            preferred: true,
        },
        PgType::Interval => TypeFacts {
            oid: 1186,
            name: "interval",
            category: 'T',
            preferred: true,
        },
        PgType::Name => TypeFacts {
            oid: 19,
            name: "name",
            category: 'S',
            preferred: false,
        },
        PgType::Varchar => TypeFacts {
            oid: 1043,
            name: "character varying",
            category: 'S',
            preferred: false,
        },
        PgType::Bpchar => TypeFacts {
            oid: 1042,
            name: "character",
            category: 'S',
            preferred: false,
        },
        PgType::Oid => TypeFacts {
            oid: 26,
            name: "oid",
            category: 'N',
            preferred: false,
        },
        PgType::Char => TypeFacts {
            oid: 18,
            name: "\"char\"",
            category: 'Z',
            preferred: false,
        },
        PgType::Catalog(catalog_type) => {
            let (oid, name, category): (u32, &'static str, char) = match catalog_type {
                CatalogType::Bytea => (17, "bytea", 'U'),
                CatalogType::Int2Vector => (22, "int2vector", 'A'),
                CatalogType::RegProc => (24, "regproc", 'N'),
                CatalogType::RegType => (2206, "regtype", 'N'),
                CatalogType::RegClass => (2205, "regclass", 'N'),
                CatalogType::RegNamespace => (4089, "regnamespace", 'N'),
                CatalogType::Xid => (28, "xid", 'U'),
                CatalogType::OidVector => (30, "oidvector", 'A'),
                CatalogType::PgNodeTree => (194, "pg_node_tree", 'Z'),
                CatalogType::CharArray => (1002, "\"char\"[]", 'A'),
                CatalogType::NameArray => (1003, "name[]", 'A'),
                CatalogType::Int2Array => (1005, "smallint[]", 'A'),
                CatalogType::TextArray => (1009, "text[]", 'A'),
                CatalogType::Float4Array => (1021, "real[]", 'A'),
                CatalogType::OidArray => (1028, "oid[]", 'A'),
                CatalogType::AclitemArray => (1034, "aclitem[]", 'A'),
                CatalogType::PgLsn => (3220, "pg_lsn", 'U'),
            };
            TypeFacts {
                oid,
                name,
                category,
                preferred: false,
            }
        }
        PgType::Unknown => TypeFacts {
            oid: 705,
            name: "unknown",
            category: 'X',
            preferred: false,
        },
    }
}
