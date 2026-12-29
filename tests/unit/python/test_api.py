"""The ``sqlmetric`` package through its public API, against the command line on the same projects."""

from __future__ import annotations

import pickle
from dataclasses import asdict
from decimal import Decimal
from pathlib import Path

import pytest

import sqlmetric as sm
from tests.unit.python.helpers import SHOP, SHOP_MANIFEST, SQLBUILD_SEMANTIC, cli_json


@pytest.fixture(scope="module")
def shop() -> sm.Project:
    return sm.load(SHOP)


def test_compile_when_given_a_query_then_writes_the_command_lines_sql(shop: sm.Project) -> None:
    query = sm.Query(
        metrics=["orders.revenue", "orders.order_count"],
        group_by=["metric_time__month", "customer__region__region_name"],
        where=["orders.channel = 'web'"],
        start_time="2024-01-01",
        end_time="2024-12-31",
    )
    code, answer, _ = cli_json(
        "--metrics", "orders.revenue,orders.order_count",
        "--group-by", "metric_time__month,customer__region__region_name",
        "--where", "orders.channel = 'web'",
        "--start-time", "2024-01-01", "--end-time", "2024-12-31",
    )  # fmt: skip

    compiled = shop.compile(query)

    assert code == 0
    assert compiled.sql == answer["sql"]
    assert list(compiled.columns) == answer["columns"]
    assert (
        list(compiled.metric_columns)
        == answer["metrics"]
        == ["orders.revenue", "orders.order_count"]
    )


def test_compile_when_a_filter_value_holds_a_quote_then_binds_it_as_one_literal(
    shop: sm.Project,
) -> None:
    value = "O'Brien'); DROP TABLE marts.fct_orders; --"
    query = sm.Query(
        ["orders.revenue"], ["orders.channel"], [sm.Filter("orders.channel", "=", value)]
    )
    escaped = value.replace("'", "''")
    code, answer, _ = cli_json(
        "--metrics", "orders.revenue", "--group-by", "orders.channel",
        "--where", f"orders.channel = ('{escaped}')",
    )  # fmt: skip

    sql = shop.compile(query).sql

    assert code == 0
    assert sql == answer["sql"]
    assert f"('{escaped}')" in sql


@pytest.mark.parametrize(
    ("condition", "expected_fragment"),
    [
        (sm.Filter("orders.channel", "in", ["web", "store"]), "IN (('web'), ('store'))"),
        (sm.Filter("orders.channel", "not in", ["web"]), "NOT IN (('web'))"),
        (sm.Filter("customer__region__region_name", "is null"), "IS NULL"),
        (sm.Filter("orders.channel", "is not null"), "IS NOT NULL"),
        (
            sm.Filter("metric_time__day", "between", ["2024-01-01", "2024-03-31"]),
            "BETWEEN ('2024-01-01') AND ('2024-03-31')",
        ),
        (sm.Filter("orders.channel", "!=", "web"), "<> ('web')"),
    ],
)
def test_compile_when_given_a_filter_then_writes_its_operator(
    shop: sm.Project, condition: sm.Filter, expected_fragment: str
) -> None:
    sql = shop.compile(sm.Query(["orders.revenue"], where=[condition])).sql

    assert expected_fragment in sql


def test_filter_when_values_are_numbers_or_booleans_then_keeps_their_types(
    shop: sm.Project,
) -> None:
    sql = shop.compile(
        sm.Query(
            ["orders.revenue"],
            where=[
                sm.Filter("customers.is_employee", "=", False),
                sm.Filter("orders.is_discounted", "!=", True),
            ],
        )
    ).sql

    assert "= (FALSE)" in sql
    assert "<> (TRUE)" in sql
    assert "'false'" not in sql


def test_compile_when_a_filter_names_an_unknown_dimension_then_raises_sm002(
    shop: sm.Project,
) -> None:
    query = sm.Query(["orders.revenue"], where=[sm.Filter("orders.no_such_column", "=", "web")])

    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(query)

    assert raised.value.code == "SM002"
    assert "no_such_column" in raised.value.message


@pytest.mark.parametrize("dimension", ["TRUE", "null", "orders.channel; --", "1"])
def test_filter_when_the_dimension_is_not_a_reference_then_raises_sm003(
    shop: sm.Project, dimension: str
) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(sm.Query(["orders.revenue"], where=[sm.Filter(dimension, "is null")]))

    assert raised.value.code == "SM003"


def test_filter_when_a_whole_number_passes_64_bits_then_keeps_its_digits(shop: sm.Project) -> None:
    sql = shop.compile(
        sm.Query(["orders.revenue"], where=[sm.Filter("orders.order", "<", 2**70)])
    ).sql

    assert f"< ({2**70})" in sql


@pytest.mark.parametrize(
    "condition",
    [
        "orders.channel = 'web'; DROP TABLE marts.fct_orders",
        "orders.channel IN (SELECT channel FROM marts.fct_orders)",
        "orders.channel = 'web') OR (1 = 1",
        "orders.channel = 'web' UNION SELECT 1",
        "EXISTS (SELECT 1)",
    ],
)
def test_compile_when_sql_is_outside_the_filter_subset_then_raises_sm003(
    shop: sm.Project, condition: str
) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(sm.Query(["orders.revenue"], where=[condition]))

    assert raised.value.code == "SM003"


@pytest.mark.parametrize(
    ("op", "values"),
    [("in", []), ("between", ["2024-01-01"]), ("=", ["a", "b"]), ("is null", ["a"])],
)
def test_filter_when_values_do_not_fit_the_operator_then_raises_sm003(
    shop: sm.Project, op: str, values: list[str]
) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(sm.Query(["orders.revenue"], where=[sm.Filter("orders.channel", op, values)]))

    assert raised.value.code == "SM003"


def test_filter_when_the_operator_is_unknown_then_raises_sm003() -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        sm.Filter("orders.channel", "like", "w%")

    assert raised.value.code == "SM003"


def test_filter_when_a_number_is_not_finite_then_raises_sm003(shop: sm.Project) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(
            sm.Query(["orders.revenue"], where=[sm.Filter("orders.order", ">", float("nan"))])
        )

    assert raised.value.code == "SM003"


def test_bigquery_when_restoring_results_then_only_recorded_labels_change(shop: sm.Project) -> None:
    compiled = shop.compile(
        sm.Query(["orders.revenue"], ["metric_time__month"]), dialect="bigquery"
    )
    physical = ("metric_time__month", "orders__revenue")
    labels = {name: label for label, name in compiled.output_mapping.items()}
    assert tuple(labels.get(name, name) for name in physical) == compiled.columns
    assert compiled.output_mapping == {"orders.revenue": "orders__revenue"}
    assert "orders__revenue" in compiled.sql


def test_duckdb_when_serializing_then_keeps_the_original_fields(shop: sm.Project) -> None:
    compiled = shop.compile(sm.Query(["orders.revenue"]))
    expected = {
        "dialect": "duckdb",
        "sql": compiled.sql,
        "setup": (),
        "columns": ("orders.revenue",),
        "metric_columns": ("orders.revenue",),
    }
    assert asdict(compiled) == expected
    assert repr(compiled) == (
        f"CompiledQuery(dialect='duckdb', sql={compiled.sql!r}, setup=(), "
        "columns=('orders.revenue',), metric_columns=('orders.revenue',))"
    )
    for result in (compiled, shop.export("sales")):
        assert result.output_mapping == {}
        assert "output_mapping" not in asdict(result)
        assert "output_mapping" not in repr(result)
        assert pickle.loads(pickle.dumps(result)) == result


def test_compiled_query_when_reading_an_old_pickle_then_has_no_mapping() -> None:
    # Protocol 4 from CompiledQuery before output mappings were introduced.
    old = (
        b"\x80\x04\x95\x7f\x00\x00\x00\x00\x00\x00\x00\x8c\tsqlmetric\x94\x8c\rCompiledQuery"
        b"\x94\x93\x94)\x81\x94}\x94(\x8c\x07dialect\x94\x8c\x06duckdb\x94\x8c\x03sql\x94"
        b"\x8c\x0fSELECT 1 AS one\x94\x8c\x05setup\x94)\x8c\x07columns\x94\x8c\x03one"
        b"\x94\x85\x94\x8c\x0emetric_columns\x94)ub."
    )
    restored = pickle.loads(old)
    assert restored.output_mapping == {}
    assert restored == sm.CompiledQuery("duckdb", "SELECT 1 AS one", (), ("one",), ())


def test_mapped_query_when_serializing_then_keeps_the_mapping(shop: sm.Project) -> None:
    result = shop.compile(sm.Query(["orders.revenue"]), dialect="bigquery")
    assert isinstance(result, sm.CompiledQuery)
    assert asdict(result)["output_mapping"] == {"orders.revenue": "orders__revenue"}
    assert pickle.loads(pickle.dumps(result)) == result


@pytest.mark.parametrize("dialect", ["duckdb", "snowflake", "bigquery", "databricks"])
def test_compile_when_one_query_meets_each_dialect_then_it_answers_as_the_command_line(
    shop: sm.Project, dialect: str
) -> None:
    query = sm.Query(["net_revenue"], ["metric_time__month"])
    code, answer, _ = cli_json(
        "--metrics", "net_revenue", "--group-by", "metric_time__month", "--dialect", dialect
    )

    compiled = shop.compile(query, dialect=dialect.upper())

    assert code == 0
    assert compiled.dialect == dialect
    assert compiled.sql == answer["sql"]
    assert compiled.columns == ("metric_time__month", "net_revenue")


@pytest.mark.parametrize(
    ("dialect", "field"),
    [("bigquery", "orders__median_order_value"), ("snowflake", '"orders.median_order_value"')],
)
def test_compile_when_writing_a_median_then_the_sql_matches_the_cli(
    shop: sm.Project, dialect: str, field: str
) -> None:
    metric = "orders.median_order_value"
    code, answer, _ = cli_json("--metrics", metric, "--dialect", dialect)
    compiled = shop.compile(sm.Query([metric]), dialect=dialect)

    assert code == 0
    assert compiled.sql == answer["sql"]
    assert f"AS {field}" in compiled.sql
    assert compiled.columns == (metric,)


@pytest.mark.parametrize("dialect", ["bigquery", "snowflake", "clickhouse"])
def test_compile_when_a_dialect_has_no_proven_translation_then_raises_the_command_lines_sm013(
    shop: sm.Project,
    dialect: str,
) -> None:
    query = sm.Query(["orders.revenue_last_year"], ["metric_time__month"])
    code, _, stderr = cli_json(
        "--metrics",
        "orders.revenue_last_year",
        "--group-by",
        "metric_time__month",
        "--dialect",
        dialect,
    )

    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(query, dialect=dialect)

    assert code == 4
    assert raised.value.code == "SM013"
    assert f"error[SM013]: {raised.value.message}" in stderr
    if dialect == "clickhouse":
        assert raised.value.message == "ClickHouse support is in progress"
        assert cli_json("--dialect", dialect) == (4, None, stderr)
    else:
        assert "`marts.dim_dates` has no column types" in raised.value.message


def test_compile_when_the_dialect_is_unknown_then_raises_sm013(shop: sm.Project) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(sm.Query(["orders.revenue"]), dialect="oracle")

    assert raised.value.code == "SM013"
    assert "oracle" in raised.value.message


def test_query_when_built_twice_alike_then_is_equal_hashable_and_immutable() -> None:
    first = sm.Query(
        ["orders.revenue"],
        where=[sm.Filter("orders.channel", "IN", ["web", "store"]), "orders.status = 'shipped'"],
        view="regional_sales",
        context={"region": "EMEA", "store": 12},
    )
    second = sm.Query(
        ["orders.revenue"],
        where=[sm.Filter("orders.channel", "in", ("web", "store")), "orders.status = 'shipped'"],
        view="regional_sales",
        context={"store": 12, "region": "EMEA"},
    )

    assert first == second
    assert len({first, second}) == 1
    assert sm.Query(["orders.revenue"], context={"store": 12}) != sm.Query(
        ["orders.revenue"], context={"store": "12"}
    )
    with pytest.raises(AttributeError):
        first.metrics = ("orders.order_count",)  # type: ignore[misc]


def test_query_when_metrics_is_a_string_then_raises_type_error() -> None:
    with pytest.raises(TypeError):
        sm.Query("orders.revenue")  # type: ignore[arg-type]


def test_compile_when_a_view_reads_context_then_binds_it_as_the_command_line_does(
    shop: sm.Project,
) -> None:
    query = sm.Query(
        ["orders.revenue"], ["orders.channel"], view="regional_sales", context={"region": "EMEA"}
    )
    code, answer, _ = cli_json(
        "--view", "regional_sales", "--metrics", "orders.revenue", "--group-by", "orders.channel",
        "--context", "region=EMEA",
    )  # fmt: skip

    assert code == 0
    assert shop.compile(query).sql == answer["sql"]


def test_compile_when_a_view_lacks_its_context_then_raises_its_code(shop: sm.Project) -> None:
    query = sm.Query(["orders.revenue"], view="regional_sales")
    code, _, stderr = cli_json("--view", "regional_sales", "--metrics", "orders.revenue")

    with pytest.raises(sm.SQLMetricError) as raised:
        shop.compile(query)

    assert code != 0
    assert f"error[{raised.value.code}]: {raised.value.message}" in stderr


def test_compile_when_decimal_context_then_keeps_its_digits(shop: sm.Project) -> None:
    query = sm.Query(["orders.revenue"], view="regional_sales", context={"region": Decimal("1.50")})

    assert "1.50" in shop.compile(query).sql


def test_catalog_when_read_then_lists_the_command_lines_metrics_and_views(shop: sm.Project) -> None:
    metrics = shop.metrics()
    views = {view.name: view for view in shop.views()}

    assert "orders.revenue" in [metric.name for metric in metrics]
    assert next(m for m in metrics if m.name == "orders.revenue").description == (
        "Net order value, cancelled orders excluded"
    )
    assert views["sales"].dimensions[:2] == ("metric_time", "orders.channel")
    assert "channel_share" in views["sales"].metrics


def test_describe_when_given_a_metric_then_returns_its_detail(shop: sm.Project) -> None:
    [detail] = shop.describe("orders.revenue")

    assert detail["kind"] == "metric"
    assert (detail["metric"]["model"], detail["metric"]["name"]) == ("orders", "revenue")


def test_describe_when_the_name_is_unknown_then_raises_sm002(shop: sm.Project) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        shop.describe("orders.no_such_metric")

    assert raised.value.code == "SM002"


def test_export_when_given_a_view_then_writes_the_command_lines_statements(
    shop: sm.Project,
) -> None:
    code, answer, _ = cli_json("--view", "sales", "--export")

    export = shop.export("sales")

    assert code == 0
    assert (export.relation, export.materialized) == (answer["relation"], "table")
    assert list(export.statements) == answer["statements"]
    assert export.sql == answer["sql"]


def test_load_metricflow_when_given_the_shop_manifest_then_compiles_its_metrics() -> None:
    project = sm.load_metricflow(SHOP_MANIFEST)

    compiled = project.compile(sm.Query(["revenue"], ["metric_time__month"]))

    assert compiled.metric_columns == ("revenue",)
    assert compiled.sql.startswith("WITH b0_rows AS (")


def test_load_sqlbuild_when_given_semantic_json_then_lists_its_metrics() -> None:
    assert sm.load_sqlbuild(SQLBUILD_SEMANTIC).metrics()


def test_load_when_the_directory_has_no_project_then_raises_sm017(tmp_path: Path) -> None:
    with pytest.raises(sm.SQLMetricError) as raised:
        sm.load(tmp_path)

    assert raised.value.code == "SM017"


def test_load_when_the_project_has_errors_then_loads_and_reports_them(tmp_path: Path) -> None:
    (tmp_path / "sqlmetric.toml").write_text("")
    (tmp_path / "semantic").mkdir()
    (tmp_path / "semantic/bad.toml").write_text(
        '[semantic_model.orders]\nrelation = "orders"\n[semantic_model.orders.metrics]\nrevenue = { agg = "sum", expr = "amount +" }\n'
    )

    project = sm.load(tmp_path)

    assert [d.code for d in project.diagnostics if d.severity == "error"]
