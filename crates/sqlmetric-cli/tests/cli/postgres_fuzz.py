"""Runs generated queries on PostgreSQL 17 and on sqlmetric dev, and fails when dev answers a query
PostgreSQL raises an error on, or answers one with other rows. Dev may refuse a query (0A000) or
raise an error where PostgreSQL answers: it computes a condition that can fail in its own join
order, one PostgreSQL's planner may pick. Each query is named `<family>-<seed>-<index>` and comes
from a fixed seed, so a run is repeatable. A difference listed in tests/replay/postgres_fuzz.toml
is expected: a `wrong answer` names the ticket fixing it, and fails the run once it no longer
differs, so its entry comes out with the fix; a `join order` difference, where dev's outcome is
one PostgreSQL 17 gives in another join order, carries the settings and, when it rewrites the
query, the SQL that make PostgreSQL give it, which every run replays; a generated one also fails
the run once it no longer differs. A run fails, too, when dev answers none of a family's queries
as PostgreSQL does, since refusing every query would otherwise pass.

Usage: `python postgres_fuzz.py <dev port> <postgres conninfo> <first seed> <last seed> <queries>`
"""

from __future__ import annotations

import random
import sys
import tomllib
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import LiteralString, cast

import psycopg

KNOWN: Path = Path(__file__).resolve().parents[4] / "tests/replay/postgres_fuzz.toml"

Outcome = tuple[str, object]


def values(
    rng: random.Random, name: str, columns: Sequence[str], rows: int, keys: Sequence[str]
) -> str:
    """A `VALUES` relation `name` of `rows` rows, its key columns `keys` drawn from small integers,
    sometimes bigint or NULL, its other columns from values that make a quotient fail."""

    def cell(column: str) -> str:
        if column in keys:
            return rng.choice(["1", "2", "3", "1", "2", "NULL", "2::int8"])
        return rng.choice(["0", "1", "2", "5", "6", "7"])

    lines = ", ".join("(" + ", ".join(cell(c) for c in columns) + ")" for _ in range(rows))
    return f"(VALUES {lines}) {name}({', '.join(columns)})"


def join_query(rng: random.Random) -> str:
    """Three relations joined by equalities, constants and filters beside a condition that can
    fail, in a random order, sometimes beside a semi-join or written as an explicit join."""
    relations = {
        "a": values(rng, "a", ["k", "x", "n"], rng.randint(1, 3), ["k"]),
        "b": values(rng, "b", ["k"], rng.randint(1, 2), ["k"]),
        "c": values(rng, "c", ["k", "j", "x"], rng.randint(1, 3), ["k", "j"]),
    }
    failing = rng.choice(
        ["10/(a.x - c.x) <> 0", "1/(a.n + c.j - 1) > 0", "1/c.x > 0", "10/(a.x - b.k) <> 0"]
    )
    others = rng.sample(
        [
            "a.k = b.k",
            "b.k = c.k",
            "a.k = c.j",
            "b.k = 1",
            "b.k < 2",
            "a.k = b.k + 0",
            "b.k + 0 = 1",
            "c.j = 1",
            "a.k = c.k",
            "b.k = 2",
        ],
        rng.randint(1, 3),
    )
    conditions = [failing, *others]
    if rng.random() < 0.3:
        conditions.append(
            rng.choice(
                [
                    "EXISTS (SELECT 1 FROM (VALUES (1),(2)) d(k) WHERE d.k = a.k AND d.k = c.k)",
                    "a.k IN (SELECT d.k FROM (VALUES (1),(2)) d(k) WHERE d.k = c.k)",
                    "NOT EXISTS (SELECT 1 FROM (VALUES (2)) d(k) WHERE d.k = a.k)",
                ]
            )
        )
    rng.shuffle(conditions)
    order = list(relations)
    rng.shuffle(order)
    source = ", ".join(relations[name] for name in order)
    if rng.random() < 0.3:
        first, second, third = order
        kind = rng.choice(["JOIN", "LEFT JOIN", "RIGHT JOIN"])
        on = next((c for c in conditions if first in c and second in c), "true")
        conditions = [c for c in conditions if c != on]
        source = f"{relations[first]} {kind} {relations[second]} ON {on}, {relations[third]}"
    select = rng.choice(["count(*)", "a.k", "a.k, c.x", "DISTINCT a.k"])
    where = f" WHERE {' AND '.join(conditions)}" if conditions else ""
    return f"SELECT {select} FROM {source}{where}"


def semi_join_query(rng: random.Random) -> str:
    """Two relations beside an `EXISTS`, `NOT EXISTS` or `IN` linking them and a condition that
    can fail across them."""
    a = values(rng, "a", ["k", "x"], rng.randint(1, 3), ["k"])
    c = values(rng, "c", ["k", "j", "x"], rng.randint(1, 3), ["k", "j"])
    b = values(rng, "b", ["k", "m"], rng.randint(1, 3), ["k"])
    failing = rng.choice(["10/(a.x - c.x) <> 0", "1/(a.x + c.j - 2) > 0"])
    inner = rng.choice(
        [
            "b.k = a.k AND b.k = c.k",
            "b.k = c.k AND a.k = b.k",
            "b.k = a.k AND b.m = c.k",
            "b.k = a.k AND b.k = c.k AND b.m = 1",
            "b.k = a.k AND b.k = c.k + 0",
            "b.k = a.k AND b.k = c.j",
            "b.k = a.k",
        ]
    )
    semi = rng.choice(
        [
            f"EXISTS (SELECT 1 FROM {b} WHERE {inner})",
            f"NOT EXISTS (SELECT 1 FROM {b} WHERE {inner})",
            f"a.k IN (SELECT b.k FROM {b} WHERE b.k = c.k)",
            f"c.k IN (SELECT b.k FROM {b} WHERE b.k = a.k)",
        ]
    )
    extra = rng.choice(["", " AND a.k = c.j", " AND c.k = 1", " AND a.k = c.k"])
    first, second = rng.sample([failing, semi], 2)
    return f"SELECT a.k, c.k FROM {a}, {c} WHERE {first} AND {second}{extra}"


FOLD_ATOMS: Sequence[str] = (
    "EXISTS (SELECT 1 FROM (VALUES (3), (1)) b(k) WHERE b.k = c.k)",
    "EXISTS (SELECT 1 FROM (VALUES (3)) b(k) WHERE b.k = c.k)",
    "c.k IN (SELECT b.k FROM (VALUES (3)) b(k))",
    "NOT EXISTS (SELECT 1 FROM (VALUES (2)) b(k) WHERE b.k = c.k)",
    "c.x > (SELECT 4)",
    "10/(c.x - 5) <> 0",
    "1/(c.k - 2) > 0",
    "c.k = 3",
    "c.x > 6",
    "a.k = 1",
    "a.k = 3",
    "a.n IS NULL",
    "true",
    "false",
    "NULL::boolean",
)


def fold_tree(rng: random.Random, depth: int) -> str:
    """A random `AND`/`OR` tree of subquery tests, conditions that can fail and constants."""
    if depth == 0 or rng.random() < 0.3:
        atom = rng.choice(FOLD_ATOMS)
        return f"NOT ({atom})" if rng.random() < 0.1 else atom
    operator = rng.choice(["AND", "OR"])
    return f"({fold_tree(rng, depth - 1)} {operator} {fold_tree(rng, depth - 1)})"


def fold_query(rng: random.Random) -> str:
    """A condition tree over a relation and a one-row `VALUES` relation, which PostgreSQL folds
    into constants before it orders the conditions it leaves."""
    rows = rng.choice(["(3, 7), (2, 5)", "(2, 5), (3, 7)", "(3, 7), (1, 6), (2, 5)"])
    relations = [f"(VALUES {rows}) c(k, x)", "(VALUES (3, NULL::int)) a(k, n)"]
    rng.shuffle(relations)
    return f"SELECT c.k FROM {', '.join(relations)} WHERE {fold_tree(rng, 3)}"


def restricted_semi_join_query(rng: random.Random) -> str:
    """A relation filtered by a condition of its own that can fail, beside an `IN` or `EXISTS`
    over another relation, which PostgreSQL pulls up into a semi-join above its scan filter."""
    rows = ", ".join(
        f"({rng.choice(['2', '3', '7', '8'])}, {rng.choice(['0', '1', '2'])})"
        for _ in range(rng.randint(1, 4))
    )
    keys = rng.choice(["(2), (3)", "(7)", "(2)", "(8), (3)"])
    failing = rng.choice(["10 / a.w > 0", "1 / (a.x - 2) > 0"])
    semi = rng.choice(
        [
            f"a.x IN (SELECT b.k FROM (VALUES {keys}) b(k))",
            f"EXISTS (SELECT 1 FROM (VALUES {keys}) b(k) WHERE b.k = a.x)",
        ]
    )
    first, second = rng.sample([failing, semi], 2)
    return f"SELECT a.x FROM (VALUES {rows}) a(x, w) WHERE {first} AND {second}"


FAMILIES: dict[str, Callable[[random.Random], str]] = {
    "join": join_query,
    "semi": semi_join_query,
    "fold": fold_query,
    "restricted-semi": restricted_semi_join_query,
}


def run(connection: psycopg.Connection, sql: str, settings: Sequence[str] = ()) -> Outcome:
    """The rows `sql` answers after `settings`, each value as text and sorted, or the SQLSTATE it
    fails with. The settings last for its transaction only."""
    try:
        with connection.transaction():
            for setting in settings:
                connection.execute(cast(LiteralString, setting))
            rows = connection.execute(cast(LiteralString, sql)).fetchall()
    except psycopg.Error as error:
        return ("error", error.sqlstate)
    return ("rows", sorted(tuple("NULL" if v is None else str(v) for v in row) for row in rows))


def unproven(
    entry: dict, queries: dict[str, str], postgres: psycopg.Connection, dev: psycopg.Connection
) -> str | None:
    """Why the `join order` entry's proof fails, or None: PostgreSQL 17 under its settings must
    give dev's outcome for its query, the generated one unless the entry writes its own."""
    sql = entry.get("sql") or queries.get(entry["name"])
    if sql is None:
        return None
    forced, answered = run(postgres, sql, entry["settings"]), run(dev, sql)
    if forced == answered:
        return None
    return f"{entry['name']}: PostgreSQL under {entry['settings']} gives {forced}, dev {answered}"


def difference(postgres: Outcome, dev: Outcome) -> str | None:
    """How dev's outcome breaks the contract, or None: refusing, raising where PostgreSQL
    answers, and any error where PostgreSQL raises one keep it."""
    if dev[0] == "rows" and postgres[0] == "error":
        return f"dev answers where PostgreSQL raises {postgres[1]}"
    if dev[0] == "rows" and dev != postgres:
        return "dev answers other rows"
    return None


def main(arguments: Sequence[str]) -> int:
    port, conninfo, first, last, count = arguments
    entries: list[dict] = tomllib.loads(KNOWN.read_text()).get("difference", [])
    known: dict[str, str] = {entry["name"]: entry["ticket"] for entry in entries}
    postgres = psycopg.connect(conninfo, autocommit=True)
    row = postgres.execute("SHOW server_version").fetchone()
    version = "" if row is None else str(row[0])
    print(f"PostgreSQL {version}")
    if not version.startswith("17."):
        print("the fuzz compares with PostgreSQL 17", file=sys.stderr)
        return 1
    dev = psycopg.connect(f"host=127.0.0.1 port={port} user=x dbname=sqlmetric", autocommit=True)
    seeds = range(int(first), int(last) + 1)
    found: dict[str, str] = {}
    queries: dict[str, str] = {}
    tally = {"same": 0, "refused": 0, "raises where PostgreSQL answers": 0, "differs": 0}
    same_by_family = dict.fromkeys(FAMILIES, 0)
    for family, generate in FAMILIES.items():
        for seed in seeds:
            rng = random.Random(f"{family}-{seed}")
            for index in range(int(count)):
                name, sql = f"{family}-{seed}-{index}", generate(rng)
                queries[name] = sql
                postgres_outcome, dev_outcome = run(postgres, sql), run(dev, sql)
                broken = difference(postgres_outcome, dev_outcome)
                if broken is not None:
                    found[name] = f"{broken}: {sql}"
                    tally["differs"] += 1
                elif dev_outcome == ("error", "0A000"):
                    tally["refused"] += 1
                elif dev_outcome == postgres_outcome:
                    tally["same"] += 1
                    same_by_family[family] += 1
                else:
                    tally["raises where PostgreSQL answers"] += 1
    print(tally)
    ran = {f"{family}-{seed}-" for family in FAMILIES for seed in seeds}
    problems = [f"{name} ({detail})" for name, detail in found.items() if name not in known]
    # A dev that refuses or raises on every query keeps the contract, so each family must also
    # answer some queries as PostgreSQL does for the run to show anything.
    problems += [
        f"{family}: dev answers none of its queries as PostgreSQL does"
        for family, same in same_by_family.items()
        if same == 0
    ]
    problems += [
        f"{entry['name']} no longer differs: remove its entry, fixed by {entry['ticket']}"
        for entry in entries
        if entry["kind"] == "wrong answer"
        and entry["name"] not in found
        and entry["name"].rsplit("-", 1)[0] + "-" in ran
    ]
    problems += [
        f"{entry['name']} no longer differs: remove its join order entry ({entry['ticket']})"
        for entry in entries
        if entry["kind"] == "join order"
        and "sql" not in entry
        and entry["name"] not in found
        and entry["name"].rsplit("-", 1)[0] + "-" in ran
    ]
    proofs = [unproven(e, queries, postgres, dev) for e in entries if e["kind"] == "join order"]
    problems += [proof for proof in proofs if proof is not None]
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
