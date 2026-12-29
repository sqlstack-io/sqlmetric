"""`flows_due`: whether a pull request's changed paths make the flows due."""

from __future__ import annotations

from scripts.bi_flows.constants import DUE_PATHS


def flows_due(paths: list[str]) -> bool:
    """True when one of `paths` is, or lies under, one of `DUE_PATHS`."""
    return any(
        path == due or (due.endswith("/") and path.startswith(due))
        for path in paths
        for due in DUE_PATHS
    )
