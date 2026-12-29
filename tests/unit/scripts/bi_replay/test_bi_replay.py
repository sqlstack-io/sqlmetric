"""The cubesql snapshot reader, the corpus file and the outcomes kept when recording again."""

from __future__ import annotations

from dataclasses import replace
from pathlib import Path

import pytest

from scripts.bi_replay._helpers.corpus import corpus_text, load_corpus
from scripts.bi_replay._helpers.cubesql import rust_string
from scripts.bi_replay._helpers.differential import differential_text, load_differential
from scripts.bi_replay.main.record import kept_outcome
from scripts.bi_replay.main.record_differential import recorded_again
from scripts.bi_replay.models import (
    ANSWERS,
    FAILS,
    NULL,
    OTHER_COLUMNS,
    OTHER_ROWS,
    SAME_COLUMNS,
    SAME_ERROR,
    SAME_ROWS,
    DifferentialQuery,
    ReplayQuery,
)
from tests.unit.scripts.bi_replay._test_types import (
    CorpusFileTestCase,
    KeptOutcomeTestCase,
    RecordedAgainTestCase,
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


def test_given_the_committed_differential_corpus_when_loading_then_it_is_recorded_and_written_back_alike() -> (
    None
):
    path = ROOT / "tests/replay/postgres.toml"
    header, queries = load_differential(path)

    assert len({query.name for query in queries}) == len(queries)
    assert all(
        query.postgres_columns is not None or query.postgres_error is not None for query in queries
    )
    assert differential_text(header, queries) == path.read_text(encoding="utf-8")


@pytest.mark.parametrize(
    "test_case",
    (
        CorpusFileTestCase(
            description="rows without the columns they answer",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "fails"\n'
            'postgres_rows = [["1"]]\n',
            expected_error="postgres_rows must be a list of rows, after postgres_columns",
        ),
        CorpusFileTestCase(
            description="a row with a value missing",
            text='[[query]]\nname = "a"\nsql = "SELECT 1, 2"\ndev = "fails"\n'
            'postgres_columns = ["a", "b"]\npostgres_types = ["int4", "int4"]\npostgres_rows = [["1"]]\n',
            expected_error="each row needs one value per column",
        ),
        CorpusFileTestCase(
            description="a column without its type",
            text='[[query]]\nname = "a"\nsql = "SELECT 1, 2"\ndev = "fails"\n'
            'postgres_columns = ["a", "b"]\npostgres_types = ["int4"]\npostgres_rows = []\n',
            expected_error="postgres_types needs one type per column in postgres_columns",
        ),
        CorpusFileTestCase(
            description="types without the columns they belong to",
            text='[[query]]\nname = "a"\nsql = "SELECT 1/0"\ndev = "fails"\n'
            'postgres_types = ["int4"]\npostgres_error = "22012"\n',
            expected_error="postgres_types needs one type per column in postgres_columns",
        ),
        CorpusFileTestCase(
            description="an answer and a refusal both",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "fails"\n'
            'postgres_columns = ["a"]\npostgres_types = ["int4"]\npostgres_rows = []\n'
            'postgres_error = "22012"\n',
            expected_error="postgres_error is a SQLSTATE, recorded instead of an answer",
        ),
        CorpusFileTestCase(
            description="dev giving PostgreSQL's rows for a query PostgreSQL refuses",
            text='[[query]]\nname = "a"\nsql = "SELECT 1/0"\ndev = "same rows"\n'
            'postgres_error = "22012"\n',
            expected_error="dev is 'same rows', which PostgreSQL's recorded answer rules out",
        ),
        CorpusFileTestCase(
            description="a refusal that is no SQLSTATE",
            text='[[query]]\nname = "a"\nsql = "SET x = 1"\ndev = "fails"\n'
            'postgres_error = "no rows"\n',
            expected_error="postgres_error is a SQLSTATE",
        ),
        CorpusFileTestCase(
            description="dev's answer pinned for a query dev refuses as PostgreSQL does",
            text='[[query]]\nname = "a"\nsql = "SELECT 1/0"\ndev = "same error"\n'
            'postgres_error = "22012"\ndev_columns = ["a"]\ndev_types = ["int4"]\ndev_rows = []\n',
            expected_error='dev\'s answer is pinned only for dev "answers" or "other rows"',
        ),
        CorpusFileTestCase(
            description="dev's rows pinned without the columns they belong to",
            text='[[query]]\nname = "a"\nsql = "SELECT 1/0"\ndev = "answers"\n'
            'postgres_error = "22012"\ndev_types = ["int4"]\ndev_rows = [["1"]]\n',
            expected_error="dev_columns, dev_types and dev_rows pin dev's answer together",
        ),
        CorpusFileTestCase(
            description="dev answering a query not yet recorded",
            text='[[query]]\nname = "a"\nsql = "SELECT 1"\ndev = "other rows"\n',
            expected_error="dev is 'other rows', which PostgreSQL's recorded answer rules out",
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_malformed_differential_corpus_when_loading_then_it_names_the_problem(
    test_case: CorpusFileTestCase, tmp_path: Path
) -> None:
    path = tmp_path / "corpus.toml"
    path.write_text(test_case.text)

    with pytest.raises(ValueError, match=test_case.expected_error):
        load_differential(path)


ANSWERED = DifferentialQuery(
    name="q",
    sql="SELECT 1 AS a, NULL AS b",
    postgres_columns=("a", "b"),
    postgres_types=("int4", "text"),
    postgres_rows=(("1", NULL),),
    postgres_error=None,
    dev=SAME_ROWS,
)


@pytest.mark.parametrize(
    "test_case",
    (
        RecordedAgainTestCase(
            description="PostgreSQL answers as before, so the recorded outcome stays",
            recorded=ANSWERED,
            answer=(("a", "b"), ("int4", "text"), (("1", NULL),)),
            expected_dev=SAME_ROWS,
        ),
        RecordedAgainTestCase(
            description="PostgreSQL now writes a value otherwise, so dev no longer matches it",
            recorded=ANSWERED,
            answer=(("a", "b"), ("int4", "text"), (("1", ""),)),
            expected_dev=OTHER_ROWS,
        ),
        RecordedAgainTestCase(
            description="PostgreSQL now answers a column with another type modifier, so dev no longer matches it",
            recorded=ANSWERED,
            answer=(("a", "b"), ("int4", "varchar:9"), (("1", NULL),)),
            expected_dev=OTHER_ROWS,
        ),
        RecordedAgainTestCase(
            description="PostgreSQL now refuses a query dev answers",
            recorded=ANSWERED,
            answer="22012",
            expected_dev=ANSWERS,
        ),
        RecordedAgainTestCase(
            description="dev refused a query with PostgreSQL's SQLSTATE, which PostgreSQL no longer refuses it with, so dev now fails it",
            recorded=replace(
                ANSWERED,
                postgres_columns=None,
                postgres_types=None,
                postgres_rows=None,
                postgres_error="22012",
                dev=SAME_ERROR,
            ),
            answer="22P02",
            expected_dev=FAILS,
        ),
        RecordedAgainTestCase(
            description="dev refuses a query with PostgreSQL's SQLSTATE, which PostgreSQL still refuses it with",
            recorded=replace(
                ANSWERED,
                postgres_columns=None,
                postgres_types=None,
                postgres_rows=None,
                postgres_error="22012",
                dev=SAME_ERROR,
            ),
            answer="22012",
            expected_dev=SAME_ERROR,
        ),
        RecordedAgainTestCase(
            description="a known wrong answer keeps dev's pinned answer while PostgreSQL still refuses it",
            recorded=replace(
                ANSWERED,
                postgres_columns=None,
                postgres_types=None,
                postgres_rows=None,
                postgres_error="22012",
                dev=ANSWERS,
                dev_answer=(("a",), ("int4",), (("1",),)),
            ),
            answer="22012",
            expected_dev=ANSWERS,
            expected_dev_answer=(("a",), ("int4",), (("1",),)),
        ),
        RecordedAgainTestCase(
            description="a known wrong answer drops dev's pinned answer once PostgreSQL answers it",
            recorded=replace(
                ANSWERED,
                postgres_columns=None,
                postgres_types=None,
                postgres_rows=None,
                postgres_error="22012",
                dev=ANSWERS,
                dev_answer=(("a",), ("int4",), (("1",),)),
            ),
            answer=(("a",), ("int4",), (("1",),)),
            expected_dev=OTHER_ROWS,
        ),
        RecordedAgainTestCase(
            description="a query dev fails keeps failing whatever PostgreSQL now answers",
            recorded=replace(ANSWERED, dev=FAILS),
            answer="22012",
            expected_dev=FAILS,
        ),
        RecordedAgainTestCase(
            description="a new query is recorded as failing until the replay test says otherwise",
            recorded=replace(
                ANSWERED, postgres_columns=None, postgres_types=None, postgres_rows=None, dev=FAILS
            ),
            answer=(("a", "b"), ("int4", "text"), (("1", NULL),)),
            expected_dev=FAILS,
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_differential_query_when_recording_again_then_its_outcome_fits_postgres_answer(
    test_case: RecordedAgainTestCase,
) -> None:
    query = recorded_again(test_case.recorded, test_case.answer)

    assert query.dev == test_case.expected_dev
    assert query.dev_answer == test_case.expected_dev_answer
    assert (
        query.postgres_columns,
        query.postgres_types,
        query.postgres_rows,
        query.postgres_error,
    ) == (
        (None, None, None, test_case.answer)
        if isinstance(test_case.answer, str)
        else (*test_case.answer, None)
    )


def test_given_a_header_running_into_a_query_and_a_del_when_written_back_then_both_are_kept(
    tmp_path: Path,
) -> None:
    path = tmp_path / "corpus.toml"
    path.write_text(
        '# The header.\n[[query]]\nname = "a"\ndev = "same rows"\npostgres_columns = ["c"]\n'
        'postgres_types = ["text"]\n'
        "postgres_rows = [[\"x\\u007fy\"]]\nsql = '''\nSELECT 1\n'''\n"
    )
    header, queries = load_differential(path)
    path.write_text(differential_text(header, queries))

    assert load_differential(path) == (
        "The header.",
        [replace(queries[0], postgres_rows=(("x\x7fy",),))],
    )
