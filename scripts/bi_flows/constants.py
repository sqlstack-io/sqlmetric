"""What the flows ask of the shop project's `sales` view, and the answers dev gives them."""

from __future__ import annotations

# The prefixes of the corpus entries whose tools this check drives; the other entries, such as
# Power BI Desktop's, were recorded from a desktop app, and the replay test alone checks them.
DRIVEN_ENTRIES = ("metabase_", "superset_")

# The view each flow reads, the column each groups and filters by, and its values.
VIEW = "sales"
CHANNEL = "orders.channel"
CHANNELS = ("store", "web")

# COUNT(*) on the view, and by channel.
ROW_COUNT = 1618
COUNT_BY_CHANNEL = (("store", 488), ("web", 1130))

# The rows Superset's SQL Lab preview shows of the view: its query limit, below the view's rows.
SQL_LAB_LIMIT = 1000

# The view's columns as Metabase syncs them, in order: each one's name, the PostgreSQL type dev
# lists it with, and the base type Metabase gives that type.
TIME_FIELD = ("timestamp", "type/DateTime")
TEXT_FIELD = ("text", "type/Text")
RATIO_FIELD = ("float8", "type/Float")
VIEW_FIELDS = (
    ("metric_time__day", *TIME_FIELD),
    ("metric_time__week", *TIME_FIELD),
    ("metric_time__month", *TIME_FIELD),
    ("metric_time__quarter", *TIME_FIELD),
    ("metric_time__year", *TIME_FIELD),
    ("orders.channel", *TEXT_FIELD),
    ("orders.status", *TEXT_FIELD),
    ("customer__region__region_name", *TEXT_FIELD),
    ("customer__plan_tier", *TEXT_FIELD),
    ("ship_to__country", *TEXT_FIELD),
    ("stores.store_format", *TEXT_FIELD),
    ("orders.revenue", "numeric", "type/Decimal"),
    ("orders.order_count", "int8", "type/BigInteger"),
    ("orders.average_order_value", *RATIO_FIELD),
    ("orders.revenue_yoy_growth", *RATIO_FIELD),
    ("orders.average_daily_revenue", *RATIO_FIELD),
    ("channel_share", *RATIO_FIELD),
    ("share_of_total_revenue", *RATIO_FIELD),
)

# The database each tool adds for dev; dev signs no one in, so any user will do.
DATABASE = "sqlmetric"
DEV_USER = "analyst"

# The admin each tool's flows sign in as, in a container that lives only for the run.
ADMIN_EMAIL = "flows@example.com"
ADMIN_PASSWORD = "Flows-check-1234"

# The paths whose change makes the flows due on a pull request: this check, its workflow and
# corpus, the project and warehouse the tools see, the engine, server and core that answer them,
# the CLI that starts dev, and the dependency pins, since a SQLBabel or DuckDB move changes what
# dev parses and answers.
DUE_PATHS = (
    ".github/workflows/bi-flows.yml",
    "scripts/check_bi_flows.py",
    "scripts/bi_flows/",
    "tests/replay/bi_flows.toml",
    "tests/projects/shop/",
    "tests/projects/shop_metricflow/",
    "crates/sqlmetric/",
    "crates/sqlmetric-engine/",
    "crates/sqlmetric-serve/",
    "crates/sqlmetric-cli/src/",
    "Cargo.toml",
    "Cargo.lock",
)
