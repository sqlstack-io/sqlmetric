"""The query table, the `mf query` arguments built from it, and canonical results."""

from __future__ import annotations

from pathlib import Path

import pytest

from scripts.metricflow_oracle._helpers.metricflow import mf_arguments
from scripts.metricflow_oracle._helpers.queries import load_queries
from scripts.metricflow_oracle._helpers.results import canonical_csv
from scripts.metricflow_oracle.models import OracleQuery
from tests.unit.scripts.metricflow_oracle._test_types import (
    ArgumentsTestCase,
    CanonicalTestCase,
    QueryFileTestCase,
)

ROOT = Path(__file__).resolve().parents[4]
FILTERED = OracleQuery(
    name="filtered",
    description="",
    metrics=("revenue", "order_count"),
    group_by=("metric_time__month", "order__channel"),
    where=("{{ Dimension('customer__is_employee') }} = false",),
    start_time="2024-01-01",
    end_time="2025-12-31",
)


def test_given_the_committed_query_table_when_loading_then_each_query_has_its_recorded_result() -> (
    None
):
    queries = load_queries(ROOT / "tests/parity/queries.toml")
    recorded = sorted(path.stem for path in (ROOT / "tests/parity/metricflow").glob("*.csv"))

    assert sorted(query.name for query in queries) == recorded
    for query in queries:
        header = (ROOT / f"tests/parity/metricflow/{query.name}.csv").read_text().splitlines()[0]
        assert header.split(",") == list(query.columns), query.name


@pytest.mark.parametrize(
    "test_case",
    (
        QueryFileTestCase(
            description="two queries with one name",
            text='[[query]]\nname = "a"\nmetrics = ["m"]\n[[query]]\nname = "a"\nmetrics = ["n"]\n',
            expected_error="query names a are used more than once",
        ),
        QueryFileTestCase(
            description="a misspelled key",
            text='[[query]]\nname = "a"\nmetrics = ["m"]\ngroupby = ["d"]\n',
            expected_error="query 'a' has unknown keys groupby",
        ),
        QueryFileTestCase(
            description="no metrics",
            text='[[query]]\nname = "a"\ngroup_by = ["d"]\n',
            expected_error="query 'a' lists no metrics",
        ),
        QueryFileTestCase(
            description="a name that is not a file name",
            text='[[query]]\nname = "a b"\nmetrics = ["m"]\n',
            expected_error="needs a name of lower-case letters",
        ),
        QueryFileTestCase(
            description="a where clause that is one string, not a list",
            text='[[query]]\nname = "a"\nmetrics = ["m"]\nwhere = "x = 1"\n',
            expected_error="where must be a list of strings",
        ),
        QueryFileTestCase(
            description="a saved query with its own where clause",
            text='[[query]]\nname = "a"\nmetrics = ["m"]\nsaved_query = "s"\nwhere = ["x = 1"]\n',
            expected_error="asks a saved query, which takes no where",
        ),
        QueryFileTestCase(
            description="an empty saved query name",
            text='[[query]]\nname = "a"\nmetrics = ["m"]\nsaved_query = ""\n',
            expected_error="needs a saved_query of lower-case letters",
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_malformed_query_table_when_loading_then_it_names_the_problem(
    test_case: QueryFileTestCase, tmp_path: Path
) -> None:
    path = tmp_path / "queries.toml"
    path.write_text(test_case.text)

    with pytest.raises(ValueError, match=test_case.expected_error):
        load_queries(path)


@pytest.mark.parametrize(
    "test_case",
    (
        ArgumentsTestCase(
            description="every option, with each where clause passed on its own",
            query=FILTERED,
            expected_arguments=[
                "query",
                "--metrics",
                "revenue,order_count",
                "--group-by",
                "metric_time__month,order__channel",
                "--where",
                "{{ Dimension('customer__is_employee') }} = false",
                "--start-time",
                "2024-01-01",
                "--end-time",
                "2025-12-31",
                "--csv",
                "out.csv",
            ],
        ),
        ArgumentsTestCase(
            description="no group-by asks for one row",
            query=OracleQuery(name="total", description="", metrics=("revenue",), group_by=()),
            expected_arguments=["query", "--metrics", "revenue", "--csv", "out.csv"],
        ),
        ArgumentsTestCase(
            description="a saved query is asked by name alone",
            query=OracleQuery(
                name="sales_view",
                description="",
                metrics=("revenue",),
                group_by=("order__channel",),
                saved_query="sales",
            ),
            expected_arguments=["query", "--saved-query", "sales", "--csv", "out.csv"],
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_a_query_when_building_mf_arguments_then_they_ask_for_exactly_it(
    test_case: ArgumentsTestCase,
) -> None:
    assert mf_arguments(test_case.query, Path("out.csv")) == test_case.expected_arguments


@pytest.mark.parametrize(
    "test_case",
    (
        CanonicalTestCase(
            description="columns take the query's order, metrics one number form, nulls stay empty, rows sorted",
            query=FILTERED,
            output="order__channel,metric_time__month,order_count,revenue\n"
            "web,2024-02-01 00:00:00,3,10.5\n"
            ",2024-01-01 00:00:00,1,2.0\n"
            "store,2024-01-01 00:00:00,2,7.250000000000001\n"
            "store,2024-03-01 00:00:00,,\n",
            expected_csv="metric_time__month,order__channel,revenue,order_count\n"
            "2024-01-01 00:00:00,,2,1\n"
            "2024-01-01 00:00:00,store,7.25,2\n"
            "2024-02-01 00:00:00,web,10.5,3\n"
            "2024-03-01 00:00:00,store,,\n",
        ),
        CanonicalTestCase(
            description="a time asked for without a grain takes the name asked, not the grain MetricFlow picked",
            query=OracleQuery(
                name="default_grain",
                description="",
                metrics=("revenue",),
                group_by=("metric_time",),
            ),
            output="metric_time__month,revenue\n2024-02-01 00:00:00,3\n2024-01-01 00:00:00,2\n",
            expected_csv="metric_time,revenue\n2024-01-01 00:00:00,2\n2024-02-01 00:00:00,3\n",
        ),
    ),
    ids=lambda test_case: test_case.description,
)
def test_given_metricflow_output_when_canonicalising_then_columns_and_rows_have_one_order(
    test_case: CanonicalTestCase,
) -> None:
    assert canonical_csv(test_case.query, test_case.output) == test_case.expected_csv


def test_given_output_missing_a_column_when_canonicalising_then_it_fails() -> None:
    with pytest.raises(ValueError, match="returned columns"):
        canonical_csv(FILTERED, "metric_time__month,revenue,order_count\n")
