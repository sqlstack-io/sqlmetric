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

# The database each tool adds for dev; dev signs no one in, so any user will do.
DATABASE = "sqlmetric"
DEV_USER = "analyst"

# The admin each tool's flows sign in as, in a container that lives only for the run.
ADMIN_EMAIL = "flows@example.com"
ADMIN_PASSWORD = "Flows-check-1234"
