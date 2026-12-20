//! Metrics read through the time spine: offsets, cumulative windows and filled periods.

use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::TimeSpine;
use crate::ir::types::{Aggregation, Granularity, PeriodAgg, TimeShift};
use crate::planner::_helpers::aggregates::ranked_source;
use crate::planner::_helpers::rows::{VALUE, present, quoted};
use crate::planner::_helpers::time::{shifted, window_conditions};
use crate::planner::constants::SPINE_DAY;
use crate::planner::models::{QueryShape, ValueType};

/// The spine's time column as a timestamp, read from alias `s`.
fn spine_time(spine: &TimeSpine) -> String {
    format!("CAST(s.{} AS TIMESTAMP)", quoted(&spine.column))
}

/// Whether the group-by `reference` reads metric time.
fn is_metric_time(shape: &QueryShape, reference: &str) -> bool {
    shape.metric_time.iter().any(|(time, _)| time == reference)
}

/// The query's metric-time group-by of the finest grain.
fn finest_time(shape: &QueryShape) -> Option<&(String, Granularity)> {
    shape.metric_time.iter().min_by_key(|(_, grain)| *grain)
}

/// The spine rows inside the query's window and its input's filters on metric time, from alias `s`.
fn spine_from(spine: &TimeSpine, shape: &QueryShape) -> String {
    let time: String = spine_time(spine);
    let grain: Granularity = shape
        .finest
        .or(shape.default_grain)
        .unwrap_or(spine.granularity);
    let mut conditions: Vec<String> =
        window_conditions(&time, &shape.window, grain, spine.granularity);
    conditions.extend(
        shape
            .spine_filters
            .iter()
            .map(|filter| format!("({filter})")),
    );
    let mut from: String = format!("FROM {} AS s", spine.relation);
    if !conditions.is_empty() {
        from.push_str(&format!(" WHERE {}", conditions.join(" AND ")));
    }
    from
}

/// The CTE `<name>_spine`: each period of the query's metric-time group-bys inside its window.
pub(crate) fn spine_periods(spine: &TimeSpine, shape: &QueryShape, name: &str) -> String {
    let time: String = spine_time(spine);
    let items: Vec<String> = shape
        .metric_time
        .iter()
        .map(|(reference, grain)| {
            format!(
                "DATE_TRUNC('{}', {time}) AS {}",
                granularity_name(*grain),
                quoted(reference)
            )
        })
        .collect();
    format!(
        "{name}_spine AS (\nSELECT DISTINCT {}\n{}\n)",
        items.join(", "),
        spine_from(spine, shape)
    )
}

/// The CTE `<name>`: each spine period with the value of `<name>_agg` at the period `shift` reads: the offset of its periods away, or the start of its period of a coarser granularity.
pub(crate) fn offset_cte(shape: &QueryShape, name: &str, shift: TimeShift) -> String {
    let Some((finest, _)) = finest_time(shape) else {
        return String::new();
    };
    let mut selected: Vec<String> = Vec::new();
    for reference in &shape.group_by {
        let alias: &str = if is_metric_time(shape, reference) {
            "s"
        } else {
            "a"
        };
        selected.push(format!("{alias}.{}", quoted(reference)));
    }
    selected.push(format!("a.{}", quoted(name)));
    selected.push(format!("TRUE AS {}", quoted(&present(name))));
    let column: String = format!("s.{}", quoted(finest));
    let read: String = match shift {
        TimeShift::Offset { periods, unit } => shifted(&column, periods, unit),
        TimeShift::StartOf(grain) => format!("DATE_TRUNC('{}', {column})", granularity_name(grain)),
        TimeShift::ToDate(_) | TimeShift::Rolling { .. } | TimeShift::Cumulative => column,
    };
    format!(
        "{name} AS (\nSELECT {}\nFROM {name}_spine AS s\nINNER JOIN {name}_agg AS a ON a.{} = {read}\n)",
        selected.join(", "),
        quoted(finest)
    )
}

/// The CTE `<name>_shifted`: each row of `<name>_rows` on the spine day inside the query's window that reads it, with metric time read from that day. An offset reads the day its periods away; a start of a period, queried by week, gives each week's first day the first day of that day's period, as MetricFlow does.
pub(crate) fn shifted_rows_cte(
    spine: &TimeSpine,
    (shape, name): (&QueryShape, &str),
    shift: TimeShift,
) -> String {
    let day: String = quoted(SPINE_DAY);
    let mut selected: Vec<String> = Vec::new();
    for reference in &shape.group_by {
        let expression: String = match shape.metric_time.iter().find(|(time, _)| time == reference)
        {
            Some((_, grain)) => format!("DATE_TRUNC('{}', s.{day})", granularity_name(*grain)),
            None => format!("r.{}", quoted(reference)),
        };
        selected.push(format!("{expression} AS {}", quoted(reference)));
    }
    selected.push(format!("r.{}", quoted(VALUE)));
    let column: String = format!("s.{day}");
    let (read, days): (String, String) = match shift {
        TimeShift::StartOf(grain) => (
            format!("DATE_TRUNC('{}', {column})", granularity_name(grain)),
            format!("\nWHERE DATE_TRUNC('week', {column}) = {column}"),
        ),
        TimeShift::Offset { periods, unit } => (shifted(&column, periods, unit), String::new()),
        TimeShift::ToDate(_) | TimeShift::Rolling { .. } | TimeShift::Cumulative => {
            (column, String::new())
        }
    };
    format!(
        "{name}_shifted AS (\nSELECT {}\nFROM (SELECT DISTINCT {} AS {day}\n{}) AS s\n\
         INNER JOIN {name}_rows AS r ON r.{day} = {read}{}\n)",
        selected.join(", "),
        spine_time(spine),
        spine_from(spine, shape),
        days
    )
}

/// The CTE `<name>`: each spine period, with `<name>_agg`'s value where it has one.
pub(crate) fn fill_cte(shape: &QueryShape, name: &str) -> String {
    let mut selected: Vec<String> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();
    for (reference, _) in &shape.metric_time {
        let column: String = quoted(reference);
        selected.push(format!("s.{column}"));
        conditions.push(format!("a.{column} = s.{column}"));
    }
    selected.push(format!("a.{}", quoted(name)));
    selected.push(format!("TRUE AS {}", quoted(&present(name))));
    format!(
        "{name} AS (\nSELECT {}\nFROM {name}_spine AS s\nLEFT OUTER JOIN {name}_agg AS a ON {}\n)",
        selected.join(", "),
        conditions.join(" AND ")
    )
}

/// The CTEs aggregating `<name>_rows` over the window of each spine period at the metric's own grain `step`, ranked for `ranking`, then reporting each period's first day; a `filled` metric reports every spine day, as one row with null group-bys where no window of that day holds rows.
pub(crate) fn cumulative_ctes(
    (spine, step): (&TimeSpine, Granularity),
    (shape, name): (&QueryShape, &str),
    (time_shift, period_agg, filled): (TimeShift, PeriodAgg, bool),
    (aggregate, ranking): (String, (Aggregation, ValueType)),
) -> String {
    let day: String = quoted(SPINE_DAY);
    let mut joined: Vec<String> = vec![format!("r.{day} <= s.{day}")];
    match time_shift {
        TimeShift::ToDate(grain) => joined.push(format!(
            "r.{day} >= DATE_TRUNC('{}', s.{day})",
            granularity_name(grain)
        )),
        TimeShift::Rolling { periods, unit } => joined.push(format!(
            "r.{day} > {}",
            shifted(
                &format!("s.{day}"),
                -i32::try_from(periods).unwrap_or(i32::MAX),
                unit
            )
        )),
        TimeShift::Cumulative | TimeShift::Offset { .. } | TimeShift::StartOf(_) => {}
    }
    let dimensions: Vec<&String> = shape
        .group_by
        .iter()
        .filter(|reference| !is_metric_time(shape, reference))
        .collect();
    let mut keys: Vec<String> = vec![format!("r.{day}")];
    keys.extend(
        dimensions
            .iter()
            .map(|reference| format!("r.{}", quoted(reference))),
    );
    let value: String = format!("r.{}", quoted(VALUE));
    let mut carried: Vec<String> = vec![format!("s.{day}")];
    carried.extend(keys.iter().skip(1).cloned());
    carried.push(value.clone());
    let joined: String = format!(
        "(SELECT {}\nFROM {name}_days_spine AS s\nINNER JOIN {name}_rows AS r ON {}) AS r",
        carried.join(", "),
        joined.join(" AND ")
    );
    let from: String = ranked_source(&joined, (&value, &keys), ranking);
    let mut daily: Vec<String> = keys.clone();
    daily.push(format!("{aggregate} AS {}", quoted(name)));
    let mut periods: Vec<String> = Vec::new();
    let mut partition: Vec<String> = Vec::new();
    for reference in &shape.group_by {
        let expression: String = match shape.metric_time.iter().find(|(time, _)| time == reference)
        {
            Some((_, grain)) => format!("DATE_TRUNC('{}', d.{day})", granularity_name(*grain)),
            None => format!("d.{}", quoted(reference)),
        };
        periods.push(format!("{expression} AS {}", quoted(reference)));
        partition.push(expression);
    }
    let reported: String = match period_agg {
        PeriodAgg::First => format!("FIRST_VALUE(d.{})", quoted(name)),
        PeriodAgg::Last => format!("LAST_VALUE(d.{})", quoted(name)),
        PeriodAgg::Average => format!("AVG(d.{})", quoted(name)),
    };
    periods.push(format!(
        "{reported} OVER (PARTITION BY {} ORDER BY d.{day} ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS {}",
        partition.join(", "),
        quoted(name)
    ));
    periods.push(format!("TRUE AS {}", quoted(&present(name))));
    format!(
        "{name}_days_spine AS (\nSELECT DISTINCT DATE_TRUNC('{}', {}) AS {day}\n{}\n),\n\
         {name}_days AS (\nSELECT {}\nFROM {from}\nGROUP BY ALL\n),\n\
         {name} AS (\nSELECT DISTINCT {}\nFROM {}\n)",
        granularity_name(step),
        spine_time(spine),
        spine_from(spine, shape),
        daily.join(", "),
        periods.join(", "),
        if filled {
            let mut carried: Vec<String> = vec![format!("s.{day}")];
            carried.extend(
                dimensions
                    .iter()
                    .map(|reference| format!("d.{}", quoted(reference))),
            );
            carried.push(format!("d.{}", quoted(name)));
            format!(
                "(SELECT {}\nFROM {name}_days_spine AS s\n\
                 LEFT OUTER JOIN {name}_days AS d ON d.{day} = s.{day}) AS d",
                carried.join(", ")
            )
        } else {
            format!("{name}_days AS d")
        }
    )
}
