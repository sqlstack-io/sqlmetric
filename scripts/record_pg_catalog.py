# Needs the tagged release v0.45.1, the last whose sqlmetric dev answers the Postgres wire protocol.
"""Records the pg_catalog rows `sqlmetric dev` answers with: PostgreSQL 17's own catalog, as a new
database's `template1` holds it, one file per relation with its columns, each with its PostgreSQL
type, and its rows as the text PostgreSQL writes them. Dev adds the semantic views' rows to
pg_class, pg_attribute and pg_tables, its own database to pg_database, and answers pg_settings with
the settings it reports."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path
from typing import LiteralString

import psycopg
from psycopg import sql
from psycopg.conninfo import make_conninfo

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "crates/sqlmetric-serve/src/dev/pg_catalog"

# The name recorded for the bootstrap superuser, whom initdb names after the user who ran it: the
# name most servers give it.
BOOTSTRAP_SUPERUSER = "postgres"

# Each relation recorded and the rows recorded of it: all of them unless a condition is given. An
# oid below 16384, the first PostgreSQL gives an object a database creates, is the system's. The
# namespaces are pg_catalog (11), pg_toast (99), public (2200) and information_schema, whose
# relations are recorded so a lookup of one, such as 'information_schema.columns'::regclass, finds
# PostgreSQL's oid; sqlmetric dev answers the views' rows itself.
# Rows a server gains as it runs, such as locks and statistics, and those naming its own users,
# files, settings, connections or data, such as subscriptions, user mappings, foreign servers and
# large objects, are left out, and recording refuses an object the server created, at oid 16384 or
# later, so no server's own objects reach the recording.
RELATIONS: dict[str, LiteralString | None] = {
    "pg_aggregate": None,
    "pg_am": None,
    "pg_amop": None,
    "pg_amproc": None,
    "pg_attrdef": None,
    "pg_attribute": (
        "attrelid < 16384 AND attrelid IN "
        "(SELECT oid FROM pg_catalog.pg_class WHERE relnamespace IN "
        "(11, 99, 'information_schema'::regnamespace))"
    ),
    "pg_auth_members": "roleid < 16384 AND member < 16384",
    "pg_authid": "oid < 16384",
    "pg_available_extension_versions": "false",
    "pg_available_extensions": "false",
    "pg_cast": None,
    "pg_class": ("relnamespace IN (11, 99, 'information_schema'::regnamespace) AND oid < 16384"),
    "pg_collation": None,
    "pg_constraint": None,
    "pg_conversion": None,
    "pg_database": "oid < 16384",
    "pg_db_role_setting": "false",
    "pg_default_acl": None,
    "pg_depend": None,
    "pg_description": "objoid < 16384",
    "pg_enum": None,
    "pg_event_trigger": None,
    "pg_extension": None,
    "pg_foreign_data_wrapper": None,
    "pg_foreign_server": "false",
    "pg_foreign_table": "false",
    "pg_get_keywords": None,
    "pg_index": None,
    "pg_inherits": None,
    "pg_init_privs": None,
    "pg_language": None,
    "pg_largeobject": "false",
    "pg_largeobject_metadata": "false",
    "pg_locks": "false",
    "pg_matviews": None,
    "pg_namespace": "oid IN (11, 99, 2200, 'information_schema'::regnamespace)",
    "pg_opclass": None,
    "pg_operator": None,
    "pg_opfamily": None,
    "pg_partitioned_table": None,
    "pg_policy": None,
    "pg_proc": "pronamespace = 11",
    "pg_publication": None,
    "pg_publication_namespace": None,
    "pg_publication_rel": None,
    "pg_range": None,
    "pg_replication_origin": "false",
    "pg_replication_slots": "false",
    "pg_rewrite": None,
    "pg_roles": "oid < 16384",
    "pg_seclabel": "false",
    "pg_settings": "false",
    "pg_sequence": None,
    "pg_shdepend": "false",
    "pg_shdescription": "objoid < 16384",
    "pg_shseclabel": "false",
    "pg_stat_gssapi": "false",
    "pg_stat_user_tables": "false",
    "pg_statistic": "false",
    "pg_statistic_ext": None,
    "pg_statistic_ext_data": "false",
    "pg_subscription": "false",
    "pg_subscription_rel": "false",
    "pg_tables": "schemaname IN ('pg_catalog', 'information_schema')",
    "pg_tablespace": "oid < 16384",
    "pg_timezone_abbrevs": None,
    "pg_timezone_names": None,
    "pg_trigger": None,
    "pg_ts_config": None,
    "pg_ts_config_map": None,
    "pg_ts_dict": None,
    "pg_ts_parser": None,
    "pg_ts_template": None,
    "pg_type": None,
    "pg_user_mapping": "false",
    "pg_views": "schemaname IN ('pg_catalog', 'information_schema')",
}

# The information_schema views recorded, all of their rows, each to a file named after the schema
# and the view: a new database's template1 holds only the system's relations, so these rows are
# the system's. sqlmetric dev adds the semantic views' rows and names its own database in each
# `*_catalog` column.
INFORMATION_SCHEMA_VIEWS = (
    "character_sets",
    "columns",
    "constraint_column_usage",
    "key_column_usage",
    "referential_constraints",
    "schemata",
    "table_constraints",
    "tables",
    "views",
)

# The first oid PostgreSQL gives an object a database creates; every lower one is the system's.
FIRST_NORMAL_OID = 16384

# Oid columns that hold a file's number rather than an object's oid.
FILE_NUMBERS = {("pg_class", "relfilenode")}

# Relations that are functions returning rows, recorded as their rows.
FUNCTIONS = {"pg_get_keywords"}

# Columns recorded as NULL whatever the server holds: a role's password, the parse trees of the
# system views' rules, which clients do not read, and the options a server's build may set on the
# system columns, which PostgreSQL itself leaves NULL.
WITHOUT = {
    ("pg_authid", "rolpassword"),
    ("pg_rewrite", "ev_qual"),
    ("pg_rewrite", "ev_action"),
    ("pg_attribute", "attoptions"),
    ("pg_roles", "rolconfig"),
}


def record(postgres: str, output: Path, check: bool) -> list[str]:
    """Record each relation of RELATIONS from `postgres`'s template1 into `output`, or with
    `check` name each file that differs from what would be recorded."""
    conninfo = make_conninfo(postgres, dbname="template1")
    problems: list[str] = []
    with psycopg.connect(conninfo, autocommit=True) as connection:
        connection.execute("SET TimeZone = 'UTC'")
        connection.execute("SET DateStyle = 'ISO, MDY'")
        connection.execute("SET extra_float_digits = 1")
        superuser = connection.execute(
            "SELECT rolname FROM pg_catalog.pg_authid WHERE oid = 10"
        ).fetchone()
        if superuser is None:
            raise ValueError("the server has no bootstrap superuser")
        recorded = [
            ("pg_catalog", relation, condition) for relation, condition in RELATIONS.items()
        ]
        recorded += [("information_schema", view, None) for view in INFORMATION_SCHEMA_VIEWS]
        for schema, relation, condition in recorded:
            text = relation_text(connection, (schema, relation), condition, superuser[0])
            name = relation if schema == "pg_catalog" else f"{schema}.{relation}"
            path = output / f"{name}.jsonl"
            if check:
                if not path.exists() or path.read_text(encoding="utf-8") != text:
                    problems.append(str(path.relative_to(ROOT)))
            else:
                output.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
    return problems


def relation_text(
    connection: psycopg.Connection,
    qualified: tuple[str, str],
    condition: LiteralString | None,
    superuser: str,
) -> str:
    """The file recording `qualified`, a schema and a relation in it: its columns and their types
    on the first line, then one row of text values, NULL as null, per line, in the order of its
    columns, and the bootstrap superuser, `superuser`, named BOOTSTRAP_SUPERUSER wherever a value
    names it."""
    schema, relation = qualified
    source = sql.SQL("{}.{}()" if relation in FUNCTIONS else "{}.{}").format(
        sql.Identifier(schema), sql.Identifier(relation)
    )
    with connection.cursor() as cursor:
        cursor.execute(sql.SQL("SELECT * FROM {} LIMIT 0").format(source))
        described = [(column.name, column.type_code) for column in cursor.description or ()]
    columns = [(name, type_name(connection, oid)) for name, oid in described]
    names = [name for name, _ in columns]
    values = sql.SQL(", ").join(
        sql.SQL("NULL::text")
        if (relation, name) in WITHOUT
        # An oid alias, such as regproc, as its oid rather than the name it writes.
        else sql.SQL("{}::oid::text" if kind.startswith("reg") else "{}::text").format(
            sql.Identifier(name)
        )
        for name, kind in columns
    )
    # A catalog's rows in the order of its first column, an information_schema view's, whose first
    # column names the database in every row, in the order of all of its values.
    order = (
        sql.SQL("r.{}").format(sql.Identifier(names[0]))
        if schema == "pg_catalog"
        else sql.SQL(", ").join(sql.Literal(position) for position in range(1, len(names) + 1))
    )
    query = sql.SQL("SELECT {} FROM {} AS r WHERE {} ORDER BY {}").format(
        values, source, sql.SQL(condition or "true"), order
    )
    # The name alone, or as an aclitem writes it, between `{`, `,`, `=` or `/` and one of those.
    named = re.compile(rf"(?<![^{{,=/]){re.escape(superuser)}(?![^}},=/])")
    lines = [json.dumps({"columns": [[name, kind] for name, kind in columns]})]
    rows = connection.execute(query).fetchall()
    created = created_object(relation, columns, rows)
    if created is not None:
        raise ValueError(f"{relation} names an object the server created: {created}")
    for row in rows:
        values = [None if value is None else named.sub(BOOTSTRAP_SUPERUSER, value) for value in row]
        lines.append(json.dumps(values, ensure_ascii=False))
    return "\n".join(lines) + "\n"


def created_object(
    relation: str, columns: list[tuple[str, str]], rows: list[tuple[str | None, ...]]
) -> str | None:
    """The first value of `relation`'s `rows` in an oid or oid alias column, such as `oid` or
    `indrelid`, at FIRST_NORMAL_OID or later, an object the server created; none when there is
    none. A file number, such as `relfilenode`, is no object, so it is not checked."""
    checked = [
        index
        for index, (name, kind) in enumerate(columns)
        if (kind == "oid" or kind.startswith("reg")) and (relation, name) not in FILE_NUMBERS
    ]
    for row in rows:
        for index in checked:
            value = row[index]
            if value is not None and int(value) >= FIRST_NORMAL_OID:
                return f"{columns[index][0]} {value}"
    return None


def type_name(connection: psycopg.Connection, oid: int) -> str:
    """The name PostgreSQL writes the type `oid` with."""
    row = connection.execute("SELECT pg_catalog.format_type(%s, NULL)", (oid,)).fetchone()
    if row is None:
        raise ValueError(f"no type {oid}")
    return row[0]


def main(argv: list[str] | None = None) -> int:
    """Record the catalog, or with --check fail when it differs from what would be recorded."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--postgres", required=True, help="a libpq connection string")
    parser.add_argument("--output", type=Path, default=OUTPUT)
    parser.add_argument("--check", action="store_true", help="compare instead of writing")
    arguments = parser.parse_args(argv)
    problems = record(arguments.postgres, arguments.output, arguments.check)
    for problem in problems:
        print(f"differs from the recorded catalog: {problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
