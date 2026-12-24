//! What PostgreSQL 17's `pg_type` records for each type the engine computes with.

use crate::values::models::{PgType, TypeFacts};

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
        PgType::Unknown => TypeFacts {
            oid: 705,
            name: "unknown",
            category: 'X',
            preferred: false,
        },
    }
}
