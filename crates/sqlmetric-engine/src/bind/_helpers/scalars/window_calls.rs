//! Window function calls bound as PostgreSQL 17's parse analysis binds them: the function by its name and arguments, its window from its `OVER` clause and the `WINDOW` clause it names, and its frame, refused where PostgreSQL refuses them.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::functions::models::SetQuantifier;
use sqlbabel_syntax::expressions::functions::models::WindowFunction as WindowNode;
use sqlbabel_syntax::expressions::names::models::Identifier;
use sqlbabel_syntax::expressions::queries::models::{
    NamedWindow, Over, WindowFrame, WindowFrameBound, WindowFrameExclude, WindowFrameKind,
};

use crate::bind::_helpers::scalars::aggregate_calls::{
    aggregate_function, aggregate_result, grouping_error,
};
use crate::bind::_helpers::scalars::coercion::{common_type, implicit};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::expressions::{plain, star_only};
use crate::bind::models::{
    AggregateCall, AggregateContext, Binder, Bound, Exclusion, Expr, Frame, FrameBound, FrameKind,
    Unbound, Window, WindowCall, WindowFunction, WrittenCall,
};
use crate::constants::{
    FEATURE_NOT_SUPPORTED, INVALID_COLUMN_REFERENCE, UNDEFINED_FUNCTION, UNDEFINED_OBJECT,
    WINDOWING_ERROR,
};
use crate::errors::EngineError;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{PgType, SqlType};

/// A refusal with 42P20, PostgreSQL's SQLSTATE for a window function or window it does not allow.
fn windowing(message: impl Into<String>) -> Unbound {
    Unbound::Refused(EngineError::new(WINDOWING_ERROR, message))
}

/// A refusal with 0A000 for what PostgreSQL does not implement for window functions.
fn not_implemented(message: &str) -> Unbound {
    Unbound::Refused(EngineError::new(FEATURE_NOT_SUPPORTED, message))
}

/// The frame a window has when its query writes none: `RANGE UNBOUNDED PRECEDING`, ending at the row's last peer.
fn default_frame() -> Frame {
    Frame {
        written: false,
        kind: FrameKind::Range,
        start: FrameBound::UnboundedPreceding,
        end: FrameBound::CurrentRow,
        exclusion: Exclusion::NoOthers,
    }
}

/// The name of a function, unqualified or in `pg_catalog`, lowercased; `None` for another schema.
fn function_name(qualified: &[Identifier], name: &str) -> Option<String> {
    match qualified {
        [] => Some(name.to_ascii_lowercase()),
        [schema, name] if schema.name.eq_ignore_ascii_case("pg_catalog") => {
            Some(name.name.to_ascii_lowercase())
        }
        _ => None,
    }
}

/// The parts of `this`, a window function's call.
fn call_parts(this: &Expression) -> Option<WrittenCall<'_>> {
    match this {
        Expression::Function(function)
            if !function.quoted
                && !function.no_parens
                && function.name_clause.is_none()
                && function.on_error.is_none() =>
        {
            Some(WrittenCall {
                name: function_name(&function.qualified_name, &function.name)?,
                args: &function.args,
                distinct: function.set_quantifier == SetQuantifier::Distinct,
                filter: None,
                order_by: &[],
            })
        }
        Expression::AggregateFunction(call)
            if !call.quoted
                && call.limit.is_none()
                && call.ignore_nulls.is_none()
                && !call.filter_where_omitted
                && !call.export_state =>
        {
            Some(WrittenCall {
                name: function_name(&call.qualified_name, &call.name)?,
                args: &call.args,
                distinct: call.set_quantifier == SetQuantifier::Distinct,
                filter: call.filter.as_ref(),
                order_by: &call.order_by,
            })
        }
        _ => None,
    }
}

impl Binder<'_> {
    /// A window function call: refused with 42P20 where the query may not call one, with 42803 inside an aggregate's arguments, then bound with its window, aggregates allowed in its arguments and window.
    pub(crate) fn bind_window_call(&mut self, call: &WindowNode) -> Result<Bound, Unbound> {
        if call.keep.is_some()
            || call
                .over
                .alias
                .as_ref()
                .is_some_and(|alias| Some(alias) != call.over.window_name.as_ref())
        {
            return Err(Unbound::Unsupported);
        }
        match self.aggregates {
            AggregateContext::Allowed => {}
            AggregateContext::Window => {
                return Err(windowing("window function calls cannot be nested"));
            }
            AggregateContext::Nested => {
                return Err(grouping_error(
                    "aggregate function calls cannot contain window function calls",
                ));
            }
            AggregateContext::Having => {
                return Err(windowing("window functions are not allowed in HAVING"));
            }
            AggregateContext::Refused(clause) => {
                return Err(windowing(format!(
                    "window functions are not allowed in {clause}"
                )));
            }
            AggregateContext::Unknown => return Err(Unbound::Unsupported),
        }
        self.aggregates = AggregateContext::Window;
        let bound = self.window_call(call);
        self.aggregates = AggregateContext::Allowed;
        bound
    }

    /// `bind_window_call`'s work, in the window context: an aggregate over the frame, refused with 0A000 with `DISTINCT` or `ORDER BY`, or a built-in window function, refused with 0A000 with `FILTER`.
    fn window_call(&mut self, call: &WindowNode) -> Result<Bound, Unbound> {
        let WrittenCall {
            name,
            args,
            distinct,
            filter,
            order_by,
        } = call_parts(&call.this).ok_or(Unbound::Unsupported)?;
        if let Some(function) = aggregate_function(&name, star_only(args)) {
            if distinct {
                return Err(not_implemented(
                    "DISTINCT is not implemented for window functions",
                ));
            }
            if !order_by.is_empty() {
                return Err(not_implemented(
                    "aggregate ORDER BY is not implemented for window functions",
                ));
            }
            let aggregate = self.aggregate_parts(AggregateCall {
                function,
                args,
                distinct: false,
                filter,
                order_by: &[],
            })?;
            let input: PgType = aggregate
                .args
                .first()
                .map_or(PgType::Int8, |arg| arg.sql_type.pg_type);
            let result: PgType = aggregate_result(function, input).ok_or(Unbound::Unsupported)?;
            let window: Window = self.bind_over(&call.over)?;
            return Ok(Bound {
                expr: Expr::Window(Box::new(WindowCall {
                    function: WindowFunction::Aggregate(Box::new(aggregate)),
                    args: Vec::new(),
                    window,
                })),
                sql_type: plain(result),
            });
        }
        if filter.is_some() {
            return Err(not_implemented(
                "FILTER is not implemented for non-aggregate window functions",
            ));
        }
        if distinct || !order_by.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let args: Vec<Bound> = args
            .iter()
            .map(|arg| self.bind_expression(arg))
            .collect::<Result<_, _>>()?;
        let (function, args, sql_type) = self.window_function(&name, args)?;
        let window: Window = self.bind_over(&call.over)?;
        Ok(Bound {
            expr: Expr::Window(Box::new(WindowCall {
                function,
                args,
                window,
            })),
            sql_type,
        })
    }

    /// The built-in window function `name` over `args`, each coerced to the type it takes, and the type it answers; `Unsupported` for any other name or count of arguments. A count, position or offset that does not convert implicitly to `integer`, or a `lag` or `lead` default of no common type with its value, or one either of them does not convert implicitly to, is refused with 42883, as PostgreSQL's lookup of `lag(anycompatible, integer, anycompatible)` and its kin refuses it.
    fn window_function(
        &mut self,
        name: &str,
        args: Vec<Bound>,
    ) -> Result<(WindowFunction, Vec<Bound>, SqlType), Unbound> {
        let int4: SqlType = plain(PgType::Int4);
        let ranking =
            |function: WindowFunction, pg_type: PgType| (function, Vec::new(), plain(pg_type));
        let types: Vec<SqlType> = args.iter().map(|arg| arg.sql_type).collect();
        let takes = |arg: Option<&Bound>, pg_type: PgType| match arg {
            Some(arg) if !implicit(arg.sql_type.pg_type, pg_type) => {
                Err(undefined_function(name, &types))
            }
            _ => Ok(()),
        };
        Ok(match (name, args.len()) {
            ("row_number", 0) => ranking(WindowFunction::RowNumber, PgType::Int8),
            ("rank", 0) => ranking(WindowFunction::Rank, PgType::Int8),
            ("dense_rank", 0) => ranking(WindowFunction::DenseRank, PgType::Int8),
            ("percent_rank", 0) => ranking(WindowFunction::PercentRank, PgType::Float8),
            ("cume_dist", 0) => ranking(WindowFunction::CumeDist, PgType::Float8),
            ("ntile", 1) => {
                takes(args.first(), PgType::Int4)?;
                let count: Bound =
                    self.coerced(args.into_iter().next().ok_or(Unbound::Unsupported)?, int4)?;
                (WindowFunction::Ntile, vec![count], int4)
            }
            ("first_value" | "last_value", 1) => {
                let value: Bound =
                    self.window_value(args.into_iter().next().ok_or(Unbound::Unsupported)?)?;
                let sql_type: SqlType = value.sql_type;
                let function: WindowFunction = match name {
                    "first_value" => WindowFunction::FirstValue,
                    _ => WindowFunction::LastValue,
                };
                (function, vec![value], sql_type)
            }
            ("nth_value", 2) => {
                takes(args.get(1), PgType::Int4)?;
                let mut args = args.into_iter();
                let value: Bound = self.window_value(args.next().ok_or(Unbound::Unsupported)?)?;
                let position: Bound =
                    self.coerced(args.next().ok_or(Unbound::Unsupported)?, int4)?;
                let sql_type: SqlType = value.sql_type;
                (WindowFunction::NthValue, vec![value, position], sql_type)
            }
            ("lag" | "lead", 1..=3) => {
                let function: WindowFunction = match name {
                    "lag" => WindowFunction::Lag,
                    _ => WindowFunction::Lead,
                };
                takes(args.get(1), PgType::Int4)?;
                let mut args = args.into_iter();
                let value: Bound = args.next().ok_or(Unbound::Unsupported)?;
                let offset: Option<Bound> = args.next();
                let default: Option<Bound> = args.next();
                let (value, default) = match default {
                    Some(default) => {
                        let common: SqlType =
                            common_type(&[value.sql_type, default.sql_type], name)
                                .map_err(|_| undefined_function(name, &types))?;
                        takes(Some(&value), common.pg_type)?;
                        takes(Some(&default), common.pg_type)?;
                        (
                            self.coerced(value, common)?,
                            Some(self.coerced(default, common)?),
                        )
                    }
                    None => (self.window_value(value)?, None),
                };
                let sql_type: SqlType = value.sql_type;
                let mut bound: Vec<Bound> = vec![value];
                if let Some(offset) = offset {
                    bound.push(self.coerced(offset, int4)?);
                }
                bound.extend(default);
                (function, bound, sql_type)
            }
            _ => return Err(Unbound::Unsupported),
        })
    }

    /// `value`, a window function's value argument, of the type it answers: an untyped literal as `text`; an untyped parameter is `Unsupported`.
    fn window_value(&mut self, value: Bound) -> Result<Bound, Unbound> {
        match (&value.expr, value.sql_type.pg_type) {
            (Expr::Parameter(_), PgType::Unknown) => Err(Unbound::Unsupported),
            (_, PgType::Unknown) => self.cast_to(value, plain(PgType::Text)),
            _ => Ok(value),
        }
    }

    /// The windows `select`'s `WINDOW` clause names, bound in order in the window context, each able to name one before it; a name defined twice is refused with 42P20.
    pub(crate) fn bind_named_windows(
        &mut self,
        windows: Option<&Vec<NamedWindow>>,
    ) -> Result<(), Unbound> {
        self.named_windows = Vec::new();
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Window;
        let mut bound: Result<(), Unbound> = Ok(());
        for named in windows.into_iter().flatten() {
            let name: String = identifier_name(&named.name);
            if self.named_windows.iter().any(|(each, _)| *each == name) {
                bound = Err(windowing(format!("window \"{name}\" is already defined")));
                break;
            }
            match self.window_definition(&named.spec) {
                Ok(window) => self.named_windows.push((name, window)),
                Err(failure) => {
                    bound = Err(failure);
                    break;
                }
            }
        }
        self.aggregates = context;
        bound
    }

    /// The window of an `OVER` clause: the named window itself for `OVER name`, which SQLBabel reads with the name as its alias too, else a window defined as `WINDOW` defines one, so `OVER (name)` copies the named window.
    fn bind_over(&mut self, over: &Over) -> Result<Window, Unbound> {
        if let Some(name) = &over.alias {
            return self.named_window(&identifier_name(name));
        }
        self.window_definition(over)
    }

    /// The window `name` names, refused with 42704 when no `WINDOW` clause defines it.
    fn named_window(&self, name: &str) -> Result<Window, Unbound> {
        self.named_windows
            .iter()
            .find(|(each, _)| each == name)
            .map(|(_, window)| window.clone())
            .ok_or_else(|| {
                Unbound::Refused(EngineError::new(
                    UNDEFINED_OBJECT,
                    format!("window \"{name}\" does not exist"),
                ))
            })
    }

    /// A window definition, as `transformWindowDefinitions` binds one: its `ORDER BY` then its `PARTITION BY`, each item an expression, never an output column's name or position, untyped literals as `text`, an item already listed dropped; a window it copies gives its partition, refusing another with 42P20, and its order unless both have one, and may not have a written frame; then its frame.
    fn window_definition(&mut self, spec: &Over) -> Result<Window, Unbound> {
        let base: Option<(String, Window)> = match &spec.window_name {
            Some(name) => {
                let name: String = identifier_name(name);
                let window: Window = self.named_window(&name)?;
                Some((name, window))
            }
            None => None,
        };
        let mut order: Vec<(Bound, bool, bool)> = Vec::new();
        for item in &spec.order_by {
            if item.with_fill.is_some() || item.nulls_auto {
                return Err(Unbound::Unsupported);
            }
            let expr: Bound = self.window_key(&item.this)?;
            let nulls_first: bool = item.nulls_first.unwrap_or(item.desc);
            if !order
                .iter()
                .any(|(each, descending, _)| *each == expr && *descending == item.desc)
            {
                order.push((expr, item.desc, nulls_first));
            }
        }
        let mut partition: Vec<Bound> = Vec::new();
        for item in &spec.partition_by {
            let expr: Bound = self.window_key(item)?;
            if !partition.contains(&expr) {
                partition.push(expr);
            }
        }
        if let Some((name, window)) = &base {
            if !partition.is_empty() {
                return Err(windowing(format!(
                    "cannot override PARTITION BY clause of window \"{name}\""
                )));
            }
            partition = window.partition.clone();
            if !order.is_empty() && !window.order.is_empty() {
                return Err(windowing(format!(
                    "cannot override ORDER BY clause of window \"{name}\""
                )));
            }
            if order.is_empty() {
                order = window.order.clone();
            }
            if window.frame.written {
                return Err(windowing(format!(
                    "cannot copy window \"{name}\" because it has a frame clause"
                )));
            }
        }
        let frame: Frame = match &spec.frame {
            Some(frame) => self.bind_frame(frame, &order)?,
            None => default_frame(),
        };
        Ok(Window {
            partition,
            order,
            frame,
        })
    }

    /// A `PARTITION BY` or `ORDER BY` item of a window: its expression, an untyped literal as `text`, refused when it has no `<` the engine computes.
    fn window_key(&mut self, item: &Expression) -> Result<Bound, Unbound> {
        let expr: Bound = self.bind_expression(item)?;
        let expr: Bound = self.window_value(expr)?;
        self.comparisons(&[expr.sql_type])?;
        Ok(expr)
    }

    /// A written frame, as the grammar and `transformWindowDefinitions` check it: a start or end PostgreSQL's grammar refuses with 42P20, a `RANGE` offset without exactly one `ORDER BY` item, or `GROUPS` without `ORDER BY`; then its offsets.
    fn bind_frame(
        &mut self,
        frame: &WindowFrame,
        order: &[(Bound, bool, bool)],
    ) -> Result<Frame, Unbound> {
        let kind: FrameKind = match frame.kind {
            WindowFrameKind::Rows => FrameKind::Rows,
            WindowFrameKind::Range => FrameKind::Range,
            WindowFrameKind::Groups => FrameKind::Groups,
        };
        let exclusion: Exclusion = match frame.exclude {
            None | Some(WindowFrameExclude::NoOthers) => Exclusion::NoOthers,
            Some(WindowFrameExclude::CurrentRow) => Exclusion::CurrentRow,
            Some(WindowFrameExclude::Group) => Exclusion::Group,
            Some(WindowFrameExclude::Ties) => Exclusion::Ties,
        };
        let rank = |bound: &WindowFrameBound| -> Result<u8, Unbound> {
            Ok(match bound {
                WindowFrameBound::UnboundedPreceding => 0,
                WindowFrameBound::Preceding(_) => 1,
                WindowFrameBound::CurrentRow => 2,
                WindowFrameBound::Following(_) => 3,
                WindowFrameBound::UnboundedFollowing => 4,
                _ => return Err(Unbound::Unsupported),
            })
        };
        let end_written: &WindowFrameBound =
            frame.end.as_ref().unwrap_or(&WindowFrameBound::CurrentRow);
        let (start_rank, end_rank) = (rank(&frame.start)?, rank(end_written)?);
        match (start_rank, end_rank) {
            (4, _) => return Err(windowing("frame start cannot be UNBOUNDED FOLLOWING")),
            (_, 0) => return Err(windowing("frame end cannot be UNBOUNDED PRECEDING")),
            (2, 1) => {
                return Err(windowing(
                    "frame starting from current row cannot have preceding rows",
                ));
            }
            (3, 1) => {
                return Err(windowing(
                    "frame starting from following row cannot have preceding rows",
                ));
            }
            (3, 2) => {
                return Err(windowing(
                    "frame starting from following row cannot end with current row",
                ));
            }
            _ => {}
        }
        let offsets: bool = matches!(start_rank, 1 | 3) || matches!(end_rank, 1 | 3);
        if kind == FrameKind::Range && offsets && order.len() != 1 {
            return Err(windowing(
                "RANGE with offset PRECEDING/FOLLOWING requires exactly one ORDER BY column",
            ));
        }
        if kind == FrameKind::Groups && order.is_empty() {
            return Err(windowing("GROUPS mode requires an ORDER BY clause"));
        }
        let start: FrameBound = self.frame_bound(&frame.start, kind, order)?;
        let end: FrameBound = self.frame_bound(end_written, kind, order)?;
        Ok(Frame {
            written: true,
            kind,
            start,
            end,
            exclusion,
        })
    }

    /// A frame's start or end, its offset bound in the clause it is named for, refused with 42P10 when it reads a column: a `bigint` for `ROWS` and `GROUPS`; for `RANGE`, an integer over an integer `ORDER BY` item, a `numeric` over a `numeric` one, a `double precision` over a float one, or an interval over a date, time, timestamp or interval one, as `in_range` takes them, else `Unsupported`.
    fn frame_bound(
        &mut self,
        bound: &WindowFrameBound,
        kind: FrameKind,
        order: &[(Bound, bool, bool)],
    ) -> Result<FrameBound, Unbound> {
        let (offset, preceding): (&Expression, bool) = match bound {
            WindowFrameBound::UnboundedPreceding => return Ok(FrameBound::UnboundedPreceding),
            WindowFrameBound::CurrentRow => return Ok(FrameBound::CurrentRow),
            WindowFrameBound::UnboundedFollowing => return Ok(FrameBound::UnboundedFollowing),
            WindowFrameBound::Preceding(offset) => (offset, true),
            WindowFrameBound::Following(offset) => (offset, false),
            _ => return Err(Unbound::Unsupported),
        };
        let clause: &'static str = match kind {
            FrameKind::Rows => "ROWS",
            FrameKind::Range => "RANGE",
            FrameKind::Groups => "GROUPS",
        };
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused(match kind {
            FrameKind::Rows => "window ROWS",
            FrameKind::Range => "window RANGE",
            FrameKind::Groups => "window GROUPS",
        });
        let offset = self.bind_expression(offset);
        self.aggregates = context;
        let offset: Bound = offset?;
        if !offset.columns().is_empty() {
            return Err(Unbound::Refused(EngineError::new(
                INVALID_COLUMN_REFERENCE,
                format!("argument of {clause} must not contain variables"),
            )));
        }
        let integer =
            |pg_type: PgType| matches!(pg_type, PgType::Int2 | PgType::Int4 | PgType::Int8);
        let offset: Bound = match kind {
            FrameKind::Rows | FrameKind::Groups => self.coerced(offset, plain(PgType::Int8))?,
            FrameKind::Range => {
                let ordered: PgType = order[0].0.sql_type.pg_type;
                match (ordered, offset.sql_type.pg_type) {
                    (ordered, given) if integer(ordered) && integer(given) => offset,
                    (PgType::Numeric, given) if integer(given) || given == PgType::Numeric => {
                        self.coerced(offset, plain(PgType::Numeric))?
                    }
                    (PgType::Float4 | PgType::Float8, _) => self
                        .coerced(offset, plain(PgType::Float8))
                        .map_err(|_| Unbound::Unsupported)?,
                    (
                        PgType::Date
                        | PgType::Time
                        | PgType::Timestamp
                        | PgType::TimestampTz
                        | PgType::Interval,
                        _,
                    ) => self
                        .coerced(offset, plain(PgType::Interval))
                        .map_err(|_| Unbound::Unsupported)?,
                    _ => return Err(Unbound::Unsupported),
                }
            }
        };
        Ok(match preceding {
            true => FrameBound::Preceding(offset),
            false => FrameBound::Following(offset),
        })
    }
}

/// PostgreSQL's 42883 for a call of `name` no signature takes arguments of `types` for; `Unsupported` over a catalog type, whose casts the engine does not know.
fn undefined_function(name: &str, types: &[SqlType]) -> Unbound {
    if types
        .iter()
        .any(|sql_type| matches!(sql_type.pg_type, PgType::Catalog(_)))
    {
        return Unbound::Unsupported;
    }
    let names: Vec<&str> = types
        .iter()
        .map(|sql_type| type_facts(sql_type.pg_type).name)
        .collect();
    Unbound::Refused(EngineError::new(
        UNDEFINED_FUNCTION,
        format!("function {name}({}) does not exist", names.join(", ")),
    ))
}
