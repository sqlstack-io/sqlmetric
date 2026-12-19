"""`record_results`: asks MetricFlow each query and records, or checks, its canonical answer."""

from __future__ import annotations

from pathlib import Path

from scripts.metricflow_oracle._helpers.metricflow import ask_metricflow, build_project
from scripts.metricflow_oracle._helpers.queries import load_queries
from scripts.metricflow_oracle._helpers.results import canonical_csv


def record_results(
    queries_file: Path, results: Path, project: Path, bin_directory: Path, check: bool
) -> list[str]:
    """Writes `results/<query>.csv` per query; with `check`, returns the queries that differ."""
    queries = load_queries(queries_file)
    build_project(bin_directory, project)
    results.mkdir(parents=True, exist_ok=True)
    differing: list[str] = []
    for query in queries:
        answer = canonical_csv(query, ask_metricflow(bin_directory, project, query))
        path = results / f"{query.name}.csv"
        if check:
            recorded = path.read_text(encoding="utf-8") if path.is_file() else None
            if recorded != answer:
                differing.append(query.name)
        else:
            path.write_text(answer, encoding="utf-8")
    known = {f"{query.name}.csv" for query in queries}
    stale = sorted(path.stem for path in results.glob("*.csv") if path.name not in known)
    return differing + [f"{name} (no such query)" for name in stale]
