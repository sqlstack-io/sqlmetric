//! `type_oid`: a type's oid in PostgreSQL 17's `pg_type`.

use crate::values::main::type_facts::type_facts;
use crate::values::models::PgType;

/// The oid PostgreSQL 17 gives `pg_type`, as a column of it is described to clients.
pub fn type_oid(pg_type: PgType) -> u32 {
    type_facts(pg_type).oid
}
