"""The cubesql snapshot reader, the corpus file and the outcomes kept when recording again."""

from __future__ import annotations

from pathlib import Path

import pytest

from scripts.bi_replay._helpers.corpus import corpus_text, load_corpus
from scripts.bi_replay._helpers.cubesql import rust_string
from scripts.bi_replay.main.record import kept_outcome
from scripts.bi_replay.models import (
    ANSWERS,
    FAILS,
    OTHER_COLUMNS,
    SAME_COLUMNS,
    ReplayQuery,
)
from tests.unit.scripts.bi_replay._test_types import (
    CorpusFileTestCase,
    KeptOutcomeTestCase,
    RustStringTestCase,
)

ROOT = Path(__file__).resolve().parents[4]
LISTED = ReplayQuery(name="q", sql="SELECT 1", postgres_columns=("a", "b"), dev=SAME_COLUMNS)


@pytest.mark.parametrize(
    "test_case",
    (
        RustStringTestCase(
            description="escapes, and a line continuation that drops the next line's indent",
            expression='execute_query(\n"SELECT \\"a\\", \'x\'\\n\\\n        FROM t".to_string(), '
            "DatabaseProtocol::PostgreSQL).await?",
            expected_sql="SELECT \"a\", 'x'\nFROM t",
        ),
        RustStringTestCase(
            description="a raw string keeps its quotes and backslashes",
            expression='execute_query(r#"SELECT "a" FROM t WHERE x ~ \'\\d\'"#.to_string(), p)',
            expected_sql="SELECT \"a\" FROM t WHERE x ~ '\\d'",
        ),
        RustStringTestCase(
            description="a continuation skips blank lines too, and hex and unicode escapes decode",
            expression='execute_query("a\\\n\n    b\\x41\\u{e9}", p)',
            expected_sql="abA\u00e9",
        ),
        RustStringTestCase(
            description="a raw string that never closes is no string",
            expression='execute_query(r#"SELECT 1',
            expected_sql=None,
        ),
        RustStringTestCase(
            description="no execute_query call",
            expression="convert_select_to_query_plan(sql, p)",
            expected_sql=None,
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_snapshot_expression_when_reading_its_sql_then_the_rust_literal_is_decoded(
    test_case: RustStringTestCase,
) -> None:
    assert rust_string(test_case.expression) == test_case.expected_sql


def test_given_the_committed_corpus_when_loading_then_every_query_is_valid_and_written_back_alike() -> (
    None
):
    path = ROOT / "tests/replay/cubesql.toml"
    queries = load_corpus(path)
    header = "".join(
        line.removeprefix("# ").removeprefix("#") + "\n"
        for line in path.read_text(encoding="utf-8").split("\n\n", 1)[0].splitlines()
    )

    assert len({query.name for query in queries}) == len(queries)
    assert corpus_text(header.rstrip("\n"), queries) == path.read_text(encoding="utf-8")


@pytest.mark.parametrize(
    "test_case",
    (
        CorpusFileTestCase(
            description="a misspelled key",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "fails"\ncolumns = []\n',
            expected_error="query 'a' has unknown keys columns",
        ),
        CorpusFileTestCase(
            description="an outcome that is not one",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "works"\n',
            expected_error="dev must be one of",
        ),
        CorpusFileTestCase(
            description="dev compared with columns PostgreSQL never gave",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "same columns"\n',
            expected_error="dev is 'same columns', which needs postgres_columns",
        ),
        CorpusFileTestCase(
            description="dev answering one PostgreSQL answers too, without comparing columns",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "answers"\n'
            'postgres_columns = ["?column?"]\n',
            expected_error="dev is 'answers', which needs postgres_columns",
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_malformed_corpus_when_loading_then_it_names_the_problem(
    test_case: CorpusFileTestCase, tmp_path: Path
) -> None:
    path = tmp_path / "corpus.toml"
    path.write_text(test_case.text)

    with pytest.raises(ValueError, match=test_case.expected_error):
        load_corpus(path)


@pytest.mark.parametrize(
    "test_case",
    (
        KeptOutcomeTestCase(
            description="a new query is recorded as failing until the replay test says otherwise",
            recorded=None,
            postgres_columns=("a",),
            expected_dev=FAILS,
        ),
        KeptOutcomeTestCase(
            description="PostgreSQL's columns are unchanged, so the recorded outcome stays",
            recorded=LISTED,
            postgres_columns=("a", "b"),
            expected_dev=SAME_COLUMNS,
        ),
        KeptOutcomeTestCase(
            description="PostgreSQL now names the columns otherwise, so dev no longer matches it",
            recorded=LISTED,
            postgres_columns=("a", "c"),
            expected_dev=OTHER_COLUMNS,
        ),
        KeptOutcomeTestCase(
            description="PostgreSQL now refuses a query dev answers",
            recorded=LISTED,
            postgres_columns=None,
            expected_dev=ANSWERS,
        ),
        KeptOutcomeTestCase(
            description="PostgreSQL now answers a query only dev answered",
            recorded=ReplayQuery(name="q", sql="SELECT 1", postgres_columns=None, dev=ANSWERS),
            postgres_columns=("a",),
            expected_dev=OTHER_COLUMNS,
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_recorded_query_when_recording_again_then_its_outcome_fits_postgres_answer(
    test_case: KeptOutcomeTestCase,
) -> None:
    assert kept_outcome(test_case.recorded, test_case.postgres_columns) == test_case.expected_dev
