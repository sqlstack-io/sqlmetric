//! `NumericScales`: each `numeric` column a query computes carries the display scale PostgreSQL writes each row's value with, in a column beside it named `SCALE_COLUMN_PREFIX` and its own name, through each subquery, filter, sort, limit, join, union, aggregate and window above it. A division or `avg` of a division's or an `avg`'s result then divides at PostgreSQL's scale, a cast of one to text writes PostgreSQL's text, and `NumericDisplay` writes each top-level value as PostgreSQL does. A scale follows PostgreSQL's rules: a column's declared scale, a literal's places, the places a text or float cast to `numeric` reads, the larger of two operands' for `+`, `-` and `%`, their sum for `*`, `select_div_scale` for `/` and `avg`, the places `round` and `trunc` keep, the chosen branch's for `CASE` and `COALESCE`, the greatest of a group's for `sum`, and the chosen row's for `min` and `max`. `DISTINCT` and a group-by on a `numeric` keep the greatest scale among equal values, where PostgreSQL keeps whichever it meets first. A column whose scale dev cannot trace, such as a scalar subquery's, carries none, and is written or refused as before.

use std::collections::HashSet;
use std::sync::Arc;

use datafusion::arrow::datatypes::{DataType, Field, FieldRef};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DFSchema, DFSchemaRef, Result, ScalarValue, TableReference};
use datafusion::functions_aggregate::first_last::first_value_udaf;
use datafusion::functions_aggregate::min_max::max_udaf;
use datafusion::logical_expr::expr::{
    AggregateFunction, Alias, Case, Cast, ScalarFunction, Sort, TryCast, WindowFunction,
};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{
    Aggregate, AggregateUDF, BinaryExpr, Distinct, Expr, ExprSchemable, LogicalPlan, Operator,
    Projection, ScalarUDF, Signature, Union, Values, Volatility, Window, WindowFunctionDefinition,
    lit,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::_helpers::postgres::numeric::{NumericDivisionScale, PostgresAvg, exact, unscaled};
use crate::dev::_helpers::postgres::numeric_cast::{NumericInputScale, literal_scale};
use crate::dev::_helpers::postgres::numeric_display::{numeric_plain_text, widened};
use crate::dev::constants::{
    ABS, AVG, COALESCE, DECLARED_NUMERIC_KEY, DIVISION_ARGS, MAX, MIN, NUMERIC_CAST,
    NUMERIC_DIVISION, NUMERIC_LITERAL, NUMERIC_MULTIPLICATION, NUMERIC_SCALE, ROUND,
    SCALE_COLUMN_PREFIX, SCALED_AVG_ARGS, SUM, TRUNC,
};

/// Adds each `numeric` column's display scale beside it; see the module.
#[derive(Debug)]
pub(crate) struct NumericScales;

impl AnalyzerRule for NumericScales {
    fn name(&self) -> &str {
        "sqlmetric_numeric_scales"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        if !answers_rows(&plan) || carries_scales(&plan)? {
            return Ok(plan);
        }
        plan.transform_up(|node: LogicalPlan| Ok(Transformed::yes(scaled(node)?)))
            .data()
    }
}

/// Whether any node of `plan` already carries a scale column, as a plan analyzed once more does when it is optimized and then run.
fn carries_scales(plan: &LogicalPlan) -> Result<bool> {
    plan.exists(|node: &LogicalPlan| {
        Ok(node
            .schema()
            .fields()
            .iter()
            .any(|field| is_scale_column(field.name())))
    })
}

/// Whether `plan` answers rows a client reads, rather than explaining, changing or describing something.
pub(crate) fn answers_rows(plan: &LogicalPlan) -> bool {
    !matches!(
        plan,
        LogicalPlan::Explain(_)
            | LogicalPlan::Analyze(_)
            | LogicalPlan::Dml(_)
            | LogicalPlan::Ddl(_)
            | LogicalPlan::Statement(_)
            | LogicalPlan::DescribeTable(_)
            | LogicalPlan::Copy(_)
    )
}

/// The column holding the display scale of `column` in `schema`: by its qualified name, else an unqualified one, never another relation's; none when `schema` has none.
pub(crate) fn scale_column(column: &Column, schema: &DFSchema) -> Option<Column> {
    let name: String = format!("{SCALE_COLUMN_PREFIX}{}", column.name);
    let qualified: Column = Column::new(column.relation.clone(), name.as_str());
    if schema.has_column(&qualified) {
        return Some(qualified);
    }
    let unqualified: bool = match column.relation {
        None => schema.has_column_with_unqualified_name(&name),
        Some(_) => schema
            .iter()
            .any(|(qualifier, field)| qualifier.is_none() && field.name() == &name),
    };
    unqualified.then(|| Column::from_name(name))
}

/// Whether `name` names a display scale column.
pub(crate) fn is_scale_column(name: &str) -> bool {
    name.starts_with(SCALE_COLUMN_PREFIX)
}

/// `node`, its inputs already carrying their scales, with its own `numeric` columns' scales added and its expressions reading them.
fn scaled(node: LogicalPlan) -> Result<LogicalPlan> {
    match node {
        LogicalPlan::Projection(_) => projection(node),
        LogicalPlan::Aggregate(_) => aggregate(node),
        LogicalPlan::Window(_) => window(node),
        LogicalPlan::Union(union) => united(union),
        LogicalPlan::Distinct(Distinct::All(input)) => distinct(input),
        LogicalPlan::Values(values) => valued(values),
        other => rewritten(other)?.recompute_schema(),
    }
}

/// `node` with each division of an operand whose display scale it reads from a column passing both operands' scales, and each such value cast to text written at its scale; each expression keeps its name.
fn rewritten(node: LogicalPlan) -> Result<LogicalPlan> {
    let schema: DFSchema = merge_schema(&node.inputs());
    let names: NamePreserver = NamePreserver::new(&node);
    node.map_expressions(|expression: Expr| {
        let name = names.save(&expression);
        let rewritten: Transformed<Expr> =
            expression.transform_up(|expression: Expr| scale_reading(expression, &schema))?;
        Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
    })
    .data()
}

/// `expression` reading its operands' display scales where its value depends on them: `numeric_div` of a division's or an `avg`'s result with both operands' scales, and a cast of such a value to text as `numeric_plain_text` at its scale.
fn scale_reading(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    match &expression {
        Expr::ScalarFunction(ScalarFunction { func, args })
            if func.name() == NUMERIC_DIVISION
                && args.len() == DIVISION_ARGS
                && reads_unscaled(args, schema) =>
        {
            match (scale_of(&args[0], schema)?, scale_of(&args[1], schema)?) {
                (Some(dividend), Some(divisor)) => Ok(Transformed::yes(Expr::ScalarFunction(
                    ScalarFunction::new_udf(
                        Arc::clone(func),
                        vec![args[0].clone(), args[1].clone(), dividend, divisor],
                    ),
                ))),
                _ => Ok(Transformed::no(expression)),
            }
        }
        Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field })
            if matches!(
                field.data_type(),
                DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
            ) =>
        {
            let read: DataType = expr.get_type(schema)?;
            if !decimal(&read) {
                return Ok(Transformed::no(expression));
            }
            match scale_of(expr, schema)? {
                Some(scale) if !declared_as(&scale, &read) => Ok(Transformed::yes(
                    numeric_plain_text().call(vec![widened(expr.as_ref().clone(), &read), scale]),
                )),
                _ => Ok(Transformed::no(expression)),
            }
        }
        _ => Ok(Transformed::no(expression)),
    }
}

/// Whether any of `args` is a division's or an `avg`'s result, held at `NUMERIC_SCALE` places.
fn reads_unscaled(args: &[Expr], schema: &DFSchema) -> bool {
    args.iter().any(|argument: &Expr| {
        argument
            .get_type(schema)
            .is_ok_and(|data_type: DataType| unscaled(&data_type))
    })
}

/// The display scale of `expression`'s value in each row, as PostgreSQL computes it, reading `schema`'s scale columns; none when dev cannot trace it.
pub(crate) fn scale_of(expression: &Expr, schema: &DFSchema) -> Result<Option<Expr>> {
    Ok(match expression {
        Expr::Alias(Alias { expr, .. }) | Expr::Negative(expr) => scale_of(expr, schema)?,
        Expr::Column(column) => match scale_column(column, schema) {
            Some(scale) => Some(Expr::Column(scale)),
            None => declared(&expression.get_type(schema)?),
        },
        Expr::Literal(value, _) => literal_places(value),
        Expr::BinaryExpr(BinaryExpr { left, op, right }) => {
            let (Some(left), Some(right)) = (scale_of(left, schema)?, scale_of(right, schema)?)
            else {
                return Ok(None);
            };
            match op {
                Operator::Plus | Operator::Minus | Operator::Modulo => Some(greater(left, right)),
                Operator::Multiply => Some(left + right),
                _ => None,
            }
        }
        Expr::ScalarFunction(ScalarFunction { func, args }) => {
            function_scale(func.name(), args, schema)?
        }
        Expr::Case(case) => case_scale(case, schema)?,
        Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field }) => {
            match field.data_type() {
                DataType::Decimal128(_, places) | DataType::Decimal256(_, places)
                    if *places >= NUMERIC_SCALE =>
                {
                    scale_of(expr, schema)?
                }
                other => declared(other),
            }
        }
        _ => None,
    })
}

/// The display scale of a call of the function `name` on `args`.
fn function_scale(name: &str, args: &[Expr], schema: &DFSchema) -> Result<Option<Expr>> {
    Ok(match name {
        NUMERIC_DIVISION => {
            let scales: Option<(Expr, Expr)> = match args {
                [_, _, dividend, divisor] => Some((dividend.clone(), divisor.clone())),
                [dividend, divisor] => scale_of(dividend, schema)?.zip(scale_of(divisor, schema)?),
                _ => None,
            };
            scales.map(|(dividend, divisor): (Expr, Expr)| {
                division_scale().call(vec![args[0].clone(), args[1].clone(), dividend, divisor])
            })
        }
        NUMERIC_MULTIPLICATION => match args {
            [left, right] => scale_of(left, schema)?
                .zip(scale_of(right, schema)?)
                .map(|(left, right): (Expr, Expr)| left + right),
            _ => None,
        },
        ABS => match args {
            [value] => scale_of(value, schema)?,
            _ => None,
        },
        ROUND | TRUNC => match args {
            [_] => Some(lit(0_i32)),
            [_, Expr::Literal(places, _)] => match places {
                ScalarValue::Int64(Some(places)) => {
                    Some(lit(i32::try_from((*places).max(0)).unwrap_or(i32::MAX)))
                }
                ScalarValue::Int32(Some(places)) => Some(lit((*places).max(0))),
                _ => None,
            },
            _ => None,
        },
        NUMERIC_CAST | NUMERIC_LITERAL => match args {
            [value] => cast_scale(value, schema)?,
            _ => None,
        },
        COALESCE => {
            let mut branches: Vec<(Box<Expr>, Box<Expr>)> = Vec::with_capacity(args.len());
            for value in args {
                let Some(scale) = scale_of(value, schema)? else {
                    return Ok(None);
                };
                branches.push((Box::new(value.clone().is_not_null()), Box::new(scale)));
            }
            Some(Expr::Case(Case::new(None, branches, None)))
        }
        _ => None,
    })
}

/// The display scale of `numeric(value)`: the places PostgreSQL reads in text or a float, a literal's computed now, an integer's 0, and a decimal's own.
fn cast_scale(value: &Expr, schema: &DFSchema) -> Result<Option<Expr>> {
    let read: DataType = value.get_type(schema)?;
    if decimal(&read) || read.is_integer() {
        return scale_of(value, schema);
    }
    if let Expr::Literal(literal, _) = value {
        return Ok(literal_scale(literal)?.map(|places: i32| lit(places)));
    }
    Ok(Some(input_scale().call(vec![value.clone()])))
}

/// The display scale of `case`: each branch's, chosen as the `CASE` chooses its value; none unless dev traces every branch's.
fn case_scale(case: &Case, schema: &DFSchema) -> Result<Option<Expr>> {
    let mut branches: Vec<(Box<Expr>, Box<Expr>)> = Vec::with_capacity(case.when_then_expr.len());
    for (when, then) in &case.when_then_expr {
        let Some(scale) = scale_of(then, schema)? else {
            return Ok(None);
        };
        branches.push((when.clone(), Box::new(scale)));
    }
    let otherwise: Option<Box<Expr>> = match &case.else_expr {
        Some(otherwise) => match scale_of(otherwise, schema)? {
            Some(scale) => Some(Box::new(scale)),
            None => return Ok(None),
        },
        None => None,
    };
    Ok(Some(Expr::Case(Case::new(
        case.expr.clone(),
        branches,
        otherwise,
    ))))
}

/// The display scale every value of a column of `data_type` has: a decimal's places, when it holds fewer than `NUMERIC_SCALE`, and an integer's 0; none for a division's or an `avg`'s result, or another type.
fn declared(data_type: &DataType) -> Option<Expr> {
    match data_type {
        DataType::Decimal128(_, places) | DataType::Decimal256(_, places)
            if *places < NUMERIC_SCALE =>
        {
            Some(lit(i32::from((*places).max(0))))
        }
        integer if integer.is_integer() => Some(lit(0_i32)),
        _ => None,
    }
}

/// The places a literal number is written with; none for another literal.
fn literal_places(value: &ScalarValue) -> Option<Expr> {
    match value {
        ScalarValue::Decimal128(_, _, places) | ScalarValue::Decimal256(_, _, places) => {
            Some(lit(i32::from((*places).max(0))))
        }
        ScalarValue::Null => Some(lit(0_i32)),
        integer if integer.data_type().is_integer() => Some(lit(0_i32)),
        _ => None,
    }
}

/// Whether `scale` is the scale every value of `data_type` has already, so a column of it needs none beside it.
fn declared_as(scale: &Expr, data_type: &DataType) -> bool {
    declared(data_type).is_some_and(|declared: Expr| declared == *scale)
}

/// Whether `data_type` is a decimal, as dev holds a `numeric`.
fn decimal(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Decimal128(..) | DataType::Decimal256(..)
    )
}

/// The greater of two scales.
fn greater(left: Expr, right: Expr) -> Expr {
    Expr::Case(Case::new(
        None,
        vec![(Box::new(left.clone().gt_eq(right.clone())), Box::new(left))],
        Some(Box::new(right)),
    ))
}

/// `projection` with each `numeric` column's scale after its columns, unless the column's type already gives it.
fn projection(node: LogicalPlan) -> Result<LogicalPlan> {
    let LogicalPlan::Projection(projection) = rewritten(node)? else {
        return Err(datafusion::common::DataFusionError::Internal(
            "a rewritten projection is a projection".to_string(),
        ));
    };
    let schema: DFSchemaRef = Arc::clone(projection.input.schema());
    let mut scales: Vec<Expr> = Vec::new();
    let mut named: HashSet<(Option<TableReference>, String)> = HashSet::new();
    for (position, expression) in projection.expr.iter().enumerate() {
        let (qualifier, field) = projection.schema.qualified_field(position);
        if !decimal(field.data_type()) {
            continue;
        }
        let Some(scale) = scale_of(expression, &schema)? else {
            continue;
        };
        let name: String = format!("{SCALE_COLUMN_PREFIX}{}", field.name());
        if declared_as(&scale, field.data_type())
            || !named.insert((qualifier.cloned(), name.clone()))
        {
            continue;
        }
        scales.push(scale.alias_qualified(qualifier.cloned(), name));
    }
    if scales.is_empty() {
        return Ok(LogicalPlan::Projection(projection));
    }
    let expressions: Vec<Expr> = projection.expr.into_iter().chain(scales).collect();
    Ok(LogicalPlan::Projection(Projection::try_new(
        expressions,
        projection.input,
    )?))
}

/// `aggregate` with each `numeric` group key's and aggregate's scale after its aggregates: the greatest of a group's for a key, as `DISTINCT` keeps, and for `sum`; the chosen row's for `min` and `max`; `select_div_scale` for an exact `avg`, which then divides its sum at the greatest of its rows' scales.
fn aggregate(node: LogicalPlan) -> Result<LogicalPlan> {
    let LogicalPlan::Aggregate(aggregate) = rewritten(node)? else {
        return Err(datafusion::common::DataFusionError::Internal(
            "a rewritten aggregate is an aggregate".to_string(),
        ));
    };
    let input: DFSchemaRef = Arc::clone(aggregate.input.schema());
    let grouped: usize = aggregate.group_expr_len()?;
    let plain_groups: bool = aggregate.group_expr.len() == grouped;
    let mut scales: Vec<Expr> = Vec::new();
    if plain_groups {
        for (position, key) in aggregate.group_expr.iter().enumerate() {
            let (qualifier, field) = aggregate.schema.qualified_field(position);
            if !decimal(field.data_type()) {
                continue;
            }
            if let Some(scale) = scale_of(key, &input)?
                && !declared_as(&scale, field.data_type())
            {
                scales.push(
                    max_udaf()
                        .call(vec![scale])
                        .alias_qualified(qualifier.cloned(), scale_name(field.name())),
                );
            }
        }
    }
    let names: NamePreserver = NamePreserver::new_for_projection();
    let mut aggregates: Vec<Expr> = Vec::with_capacity(aggregate.aggr_expr.len());
    for (position, aggregated) in aggregate.aggr_expr.iter().enumerate() {
        let (qualifier, field) = aggregate.schema.qualified_field(grouped + position);
        let name = names.save(aggregated);
        let (kept, scale): (Expr, Option<Expr>) =
            aggregate_scale(aggregated.clone().unalias(), field.data_type(), &input)?;
        aggregates.push(name.restore(kept));
        if let Some(scale) = scale {
            scales.push(scale.alias_qualified(qualifier.cloned(), scale_name(field.name())));
        }
    }
    if scales.is_empty() && aggregates == aggregate.aggr_expr {
        return Ok(LogicalPlan::Aggregate(aggregate));
    }
    Ok(LogicalPlan::Aggregate(Aggregate::try_new(
        aggregate.input,
        aggregate.group_expr,
        aggregates.into_iter().chain(scales).collect(),
    )?))
}

/// `aggregated`, an aggregate answering a `data_type` over `input`, as it runs with its arguments' scales, and the aggregate answering its scale, when it needs one.
fn aggregate_scale(
    aggregated: Expr,
    data_type: &DataType,
    input: &DFSchema,
) -> Result<(Expr, Option<Expr>)> {
    let Expr::AggregateFunction(function) = &aggregated else {
        return Ok((aggregated, None));
    };
    let [argument] = function.params.args.as_slice() else {
        return Ok((aggregated, None));
    };
    let read: DataType = argument.get_type(input)?;
    if !decimal(data_type) && !(function.func.name() == AVG && exact(&read)) {
        return Ok((aggregated, None));
    }
    let scale: Option<Expr> = scale_of(argument, input)?;
    Ok(match function.func.name() {
        AVG if exact(&read) && function.params.distinct => match &scale {
            Some(scale) if !declared_as(scale, &read) => (aggregated, None),
            _ => (
                aggregated.clone(),
                Some(with_arguments(
                    function,
                    average_scale(),
                    vec![argument.clone()],
                )),
            ),
        },
        AVG if exact(&read) => {
            let arguments: Vec<Expr> = match &scale {
                Some(scale) if !declared_as(scale, &read) => vec![argument.clone(), scale.clone()],
                _ => vec![argument.clone()],
            };
            let average: Expr =
                with_arguments(function, Arc::clone(&function.func), arguments.clone());
            let average_scale: Expr = with_arguments(function, average_scale(), arguments);
            (average, Some(average_scale))
        }
        SUM => match scale {
            Some(scale) if !declared_as(&scale, data_type) => (
                aggregated.clone(),
                Some(with_arguments(function, max_udaf(), vec![scale])),
            ),
            _ => (aggregated, None),
        },
        MIN | MAX => match scale {
            Some(scale) if !declared_as(&scale, data_type) => {
                let ordered: Sort = Sort::new(argument.clone(), function.func.name() == MIN, false);
                let chosen: Expr = Expr::AggregateFunction(AggregateFunction::new_udf(
                    first_value_udaf(),
                    vec![scale],
                    false,
                    function.params.filter.clone(),
                    vec![ordered],
                    None,
                ));
                (aggregated.clone(), Some(chosen))
            }
            _ => (aggregated, None),
        },
        _ => (aggregated, None),
    })
}

/// `function` called as `func` on `args`, with its filter, order and distinctness.
fn with_arguments(function: &AggregateFunction, func: Arc<AggregateUDF>, args: Vec<Expr>) -> Expr {
    Expr::AggregateFunction(AggregateFunction::new_udf(
        func,
        args,
        function.params.distinct,
        function.params.filter.clone(),
        function.params.order_by.clone(),
        function.params.null_treatment,
    ))
}

/// `window` with each `numeric` `sum` and exact `avg` window's scale after its columns, over the same window: the greatest of its rows' for `sum`, `select_div_scale` for `avg`, which then divides at the greatest of its rows' scales.
fn window(node: LogicalPlan) -> Result<LogicalPlan> {
    let LogicalPlan::Window(window) = rewritten(node)? else {
        return Err(datafusion::common::DataFusionError::Internal(
            "a rewritten window is a window".to_string(),
        ));
    };
    let input: DFSchemaRef = Arc::clone(window.input.schema());
    let width: usize = window.schema.fields().len() - window.window_expr.len();
    let names: NamePreserver = NamePreserver::new_for_projection();
    let mut functions: Vec<Expr> = Vec::with_capacity(window.window_expr.len());
    let mut scales: Vec<Expr> = Vec::new();
    for (position, windowed) in window.window_expr.iter().enumerate() {
        let (qualifier, field) = window.schema.qualified_field(width + position);
        let name = names.save(windowed);
        let (kept, scale): (Expr, Option<Expr>) =
            window_scale(windowed.clone().unalias(), field.data_type(), &input)?;
        functions.push(name.restore(kept));
        if let Some(scale) = scale {
            scales.push(scale.alias_qualified(qualifier.cloned(), scale_name(field.name())));
        }
    }
    if scales.is_empty() && functions == window.window_expr {
        return LogicalPlan::Window(window).recompute_schema();
    }
    Ok(LogicalPlan::Window(Window::try_new(
        functions.into_iter().chain(scales).collect(),
        window.input,
    )?))
}

/// `windowed`, a window function answering a `data_type` over `input`, as it runs with its argument's scale, and the window function answering its scale, when it needs one; an `avg` reading each row's scale cannot drop rows leaving a sliding frame, so there it keeps its column's scale.
fn window_scale(
    windowed: Expr,
    data_type: &DataType,
    input: &DFSchema,
) -> Result<(Expr, Option<Expr>)> {
    let Expr::WindowFunction(function) = &windowed else {
        return Ok((windowed, None));
    };
    let WindowFunctionDefinition::AggregateUDF(func) = &function.fun else {
        return Ok((windowed, None));
    };
    let [argument] = function.params.args.as_slice() else {
        return Ok((windowed, None));
    };
    let read: DataType = argument.get_type(input)?;
    let scale: Option<Expr> = scale_of(argument, input)?;
    let over = |func: Arc<AggregateUDF>, args: Vec<Expr>| {
        let mut over: WindowFunction = function.as_ref().clone();
        over.fun = WindowFunctionDefinition::AggregateUDF(func);
        over.params.args = args;
        Expr::WindowFunction(Box::new(over))
    };
    Ok(match func.name() {
        AVG if exact(&read) && !function.params.distinct => {
            let arguments: Vec<Expr> = match &scale {
                Some(scale) if !declared_as(scale, &read) => vec![argument.clone(), scale.clone()],
                _ => vec![argument.clone()],
            };
            if arguments.len() == SCALED_AVG_ARGS
                && !function.params.window_frame.is_ever_expanding()
            {
                return Ok((windowed, None));
            }
            (
                over(Arc::clone(func), arguments.clone()),
                Some(over(average_scale(), arguments)),
            )
        }
        SUM if decimal(data_type) => match scale {
            Some(scale) if !declared_as(&scale, data_type) => {
                (windowed.clone(), Some(over(max_udaf(), vec![scale])))
            }
            _ => (windowed, None),
        },
        _ => (windowed, None),
    })
}

/// `union` with the same scale columns after each input's columns, each input's own scale, or its column's declared one, for each `numeric` column where an input's scale differs from the union's type.
fn united(union: Union) -> Result<LogicalPlan> {
    let width: usize = union.schema.fields().len();
    let mut scaled_positions: Vec<usize> = Vec::new();
    for position in 0..width {
        let united: &DataType = union.schema.field(position).data_type();
        if !decimal(united) {
            continue;
        }
        for input in &union.inputs {
            let scale: Option<Expr> = position_scale(input, position)?;
            if !scale.is_some_and(|scale: Expr| declared_as(&scale, united)) {
                scaled_positions.push(position);
                break;
            }
        }
    }
    let mut inputs: Vec<Arc<LogicalPlan>> = Vec::with_capacity(union.inputs.len());
    for input in union.inputs {
        let (mut columns, source): (Vec<Expr>, Arc<LogicalPlan>) = branch(&input, width);
        for position in &scaled_positions {
            let scale: Expr =
                position_scale(&input, *position)?.unwrap_or_else(|| lit(ScalarValue::Int32(None)));
            let (qualifier, field) = union.schema.qualified_field(*position);
            columns.push(scale.alias_qualified(qualifier.cloned(), scale_name(field.name())));
        }
        inputs.push(Arc::new(LogicalPlan::Projection(Projection::try_new(
            columns, source,
        )?)));
    }
    Ok(LogicalPlan::Union(Union::try_new_with_loose_types(inputs)?))
}

/// A union input's first `width` columns and the plan they are computed over: a projection's own expressions over its input, so its scales can read that input, else `input`'s columns over itself.
fn branch(input: &Arc<LogicalPlan>, width: usize) -> (Vec<Expr>, Arc<LogicalPlan>) {
    match input.as_ref() {
        LogicalPlan::Projection(projection) => (
            projection.expr.iter().take(width).cloned().collect(),
            Arc::clone(&projection.input),
        ),
        _ => (
            (0..width)
                .map(|position: usize| {
                    Expr::Column(Column::from(input.schema().qualified_field(position)))
                })
                .collect(),
            Arc::clone(input),
        ),
    }
}

/// The scale of a union input's column at `position`, over the plan `branch` computes it on: a projection's expression's, through the cast DataFusion gives a union's input to the union's type, since that cast changes no value's scale in PostgreSQL, but not through a cast the client wrote to a `numeric` with places; else its scale column's or its declared one.
fn position_scale(input: &Arc<LogicalPlan>, position: usize) -> Result<Option<Expr>> {
    let (columns, source): (Vec<Expr>, Arc<LogicalPlan>) = branch(input, position + 1);
    let Some(expression) = columns.into_iter().nth(position) else {
        return Ok(None);
    };
    match expression.unalias() {
        Expr::Cast(Cast { expr, field })
            if !field.metadata().contains_key(DECLARED_NUMERIC_KEY) =>
        {
            scale_of(&expr, source.schema())
        }
        other => scale_of(&other, source.schema()),
    }
}

/// `values` with each `numeric` column's scale after its columns, each row's the places of the literal it writes, where a row's differ from the column's type, as `VALUES (1.5), (2.50)` keeps 1 and 2 places where DataFusion types the column with 2.
fn valued(values: Values) -> Result<LogicalPlan> {
    let mut fields: Vec<FieldRef> = values.schema.fields().iter().cloned().collect();
    let mut rows: Vec<Vec<Expr>> = values.values.clone();
    for (position, field) in values.schema.fields().iter().enumerate() {
        if !decimal(field.data_type()) {
            continue;
        }
        let mut scales: Vec<Expr> = Vec::with_capacity(rows.len());
        let mut differs: bool = false;
        for row in &values.values {
            let written: Expr = match row
                .get(position)
                .map(|value: &Expr| value.clone().unalias())
            {
                Some(Expr::Cast(Cast { expr, .. }) | Expr::TryCast(TryCast { expr, .. })) => *expr,
                Some(value) => value,
                None => return Ok(LogicalPlan::Values(values)),
            };
            let Expr::Literal(literal, _) = &written else {
                return Ok(LogicalPlan::Values(values));
            };
            let Some(scale) = literal_places(literal) else {
                return Ok(LogicalPlan::Values(values));
            };
            differs |= !declared_as(&scale, field.data_type());
            scales.push(scale);
        }
        if !differs {
            continue;
        }
        fields.push(Arc::new(Field::new(
            scale_name(field.name()),
            DataType::Int32,
            true,
        )));
        for (row, scale) in rows.iter_mut().zip(scales) {
            row.push(scale);
        }
    }
    if fields.len() == values.schema.fields().len() {
        return Ok(LogicalPlan::Values(values));
    }
    let schema: DFSchema =
        DFSchema::from_unqualified_fields(fields.into(), values.schema.metadata().clone())?;
    Ok(LogicalPlan::Values(Values {
        schema: Arc::new(schema),
        values: rows,
    }))
}

/// `SELECT DISTINCT` over `input`, grouped by its columns other than scales, each scale the greatest among the rows it keeps as one, when `input` carries scales.
fn distinct(input: Arc<LogicalPlan>) -> Result<LogicalPlan> {
    let mut keys: Vec<Expr> = Vec::new();
    let mut scales: Vec<Expr> = Vec::new();
    for (qualifier, field) in input.schema().iter() {
        let column: Expr = Expr::Column(Column::new(qualifier.cloned(), field.name()));
        match is_scale_column(field.name()) {
            true => scales.push(
                max_udaf()
                    .call(vec![column])
                    .alias_qualified(qualifier.cloned(), field.name()),
            ),
            false => keys.push(column),
        }
    }
    if scales.is_empty() {
        return Ok(LogicalPlan::Distinct(Distinct::All(input)));
    }
    Ok(LogicalPlan::Aggregate(Aggregate::try_new(
        input, keys, scales,
    )?))
}

/// The name of the scale column of a column named `name`.
fn scale_name(name: &str) -> String {
    format!("{SCALE_COLUMN_PREFIX}{name}")
}

/// `sqlmetric_numeric_div_scale`.
fn division_scale() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericDivisionScale {
        signature: Signature::user_defined(Volatility::Immutable),
    }))
}

/// `sqlmetric_avg_scale`.
pub(crate) fn average_scale() -> Arc<AggregateUDF> {
    Arc::new(AggregateUDF::new_from_impl(PostgresAvg {
        signature: Signature::user_defined(Volatility::Immutable),
        scale: true,
    }))
}

/// `sqlmetric_numeric_input_scale`.
fn input_scale() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericInputScale {
        signature: Signature::any(1, Volatility::Immutable),
    }))
}
