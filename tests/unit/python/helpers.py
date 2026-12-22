"""The projects the API tests load, and the command line they compare the library with."""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path
from typing import Any

REPOSITORY = Path(__file__).resolve().parents[3]
SHOP = REPOSITORY / "tests/projects/shop"
SHOP_MANIFEST = REPOSITORY / "tests/projects/shop_metricflow/semantic_manifest.json"
SQLBUILD_SEMANTIC = REPOSITORY / "tests/projects/sqlbuild_semantic_layer/semantic.json"


def cli_json(*arguments: str) -> tuple[int, Any, str]:
    """``sqlmetric compile`` over the shop project with ``arguments``.

    Returns its exit code, its JSON answer and its stderr.
    """
    binary = os.environ.get("SQLMETRIC_BIN", str(REPOSITORY / "target/debug/sqlmetric"))
    done = subprocess.run(
        [binary, "compile", "--project-dir", str(SHOP), "--json", *arguments],
        capture_output=True,
        text=True,
        check=False,
    )
    answer = json.loads(done.stdout) if done.stdout.strip() else None
    return done.returncode, answer, done.stderr
