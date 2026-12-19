//! `translate_where`: a MetricFlow `where` filter in sqlmetric's reference syntax.

use crate::metricflow::_helpers::lowering::templates::translate_filter;

/// `sql` with MetricFlow's `{{ Dimension(...) }}`-style templates replaced by sqlmetric references, or why it cannot be.
pub fn translate_where(sql: &str) -> Result<String, String> {
    translate_filter(sql)
}
