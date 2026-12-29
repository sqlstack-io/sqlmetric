//! A Semantic SQL statement's parts.

/// What a `GROUP BY` lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grouping {
    /// No `GROUP BY`.
    None,
    /// `GROUP BY ALL`.
    All,
    /// Each item: a 1-based position in the select list, or a name.
    Items(Vec<Grouped>),
}

/// One `GROUP BY` item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grouped {
    /// A 1-based position in the select list, as in `GROUP BY 1`.
    Position(usize),
    /// A selected name, as in `GROUP BY order__channel`.
    Name(String),
}

/// `SELECT <names> FROM <view> [WHERE <filter>] [GROUP BY <grouping>] [ORDER BY <keys>] [LIMIT <rows>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticStatement {
    /// The selected metrics and dimensions, in order.
    pub names: Vec<String>,
    /// The semantic view read.
    pub view: String,
    /// The `WHERE` condition's text, if any.
    pub filter: Option<String>,
    /// The `GROUP BY`.
    pub grouping: Grouping,
    /// The `ORDER BY` keys, each a name or position and whether it is descending.
    pub order_by: Vec<(Grouped, bool)>,
    /// The `LIMIT`, in rows.
    pub limit: Option<u64>,
}
