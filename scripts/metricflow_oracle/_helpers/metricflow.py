"""Running dbt and `mf query` on the shop project."""

from __future__ import annotations

import os
import subprocess
import tempfile
from pathlib import Path

from scripts.metricflow_oracle.models import OracleQuery


def mf_arguments(query: OracleQuery, output: Path) -> list[str]:
    """The `mf query` arguments that ask MetricFlow `query` and write its CSV to `output`."""
    if query.saved_query is not None:
        return ["query", "--saved-query", query.saved_query, "--csv", str(output)]
    arguments = ["query", "--metrics", ",".join(query.metrics)]
    if query.group_by:
        arguments += ["--group-by", ",".join(query.group_by)]
    for condition in query.where:
        arguments += ["--where", condition]
    if query.start_time:
        arguments += ["--start-time", query.start_time]
    if query.end_time:
        arguments += ["--end-time", query.end_time]
    return [*arguments, "--csv", str(output)]


def run(command: list[str], project: Path) -> None:
    """Runs `command` in `project` with it as dbt's profiles directory; raises on failure."""
    environment = {**os.environ, "DBT_PROFILES_DIR": str(project)}
    completed = subprocess.run(
        command, cwd=project, env=environment, capture_output=True, text=True, check=False
    )
    if completed.returncode != 0:
        output = (completed.stdout + completed.stderr).strip()
        raise RuntimeError(f"{' '.join(command[:3])} failed in {project}:\n{output}")


def build_project(bin_directory: Path, project: Path) -> None:
    """Seeds the shop data into the project's DuckDB file and builds its models."""
    run([str(bin_directory / "dbt"), "build", "--full-refresh", "--quiet"], project)


def ask_metricflow(bin_directory: Path, project: Path, query: OracleQuery) -> str:
    """MetricFlow's raw CSV answer to `query`."""
    with tempfile.TemporaryDirectory() as directory:
        output = Path(directory) / f"{query.name}.csv"
        run([str(bin_directory / "mf"), *mf_arguments(query, output)], project)
        return output.read_text(encoding="utf-8")
