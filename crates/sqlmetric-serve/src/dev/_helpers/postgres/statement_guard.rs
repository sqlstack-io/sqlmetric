//! The statements a client may send: queries, the session settings clients send on connecting, transactions, savepoints and cursors.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::dev::_helpers::postgres::hooks::HookClient;
use crate::dev::_helpers::postgres::hooks::QueryHook;
use arrow_pg::datatypes::PG_OID_ALIAS_KEY;
use async_trait::async_trait;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{TreeNode, TreeNodeRecursion};
use datafusion::common::{DFSchema, DataFusionError, ParamValues};
use datafusion::execution::context::SQLOptions;
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::utils::{merge_schema, split_conjunction};
use datafusion::logical_expr::{
    BinaryExpr, Cast, EmptyRelation, Expr, ExprSchemable, JoinType, LogicalPlan, Operator, TryCast,
};
use datafusion::optimizer::AnalyzerRule;
use datafusion::optimizer::analyzer::type_coercion::TypeCoercion;
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as DataFusionStatement;
use datafusion::sql::sqlparser::ast::{
    ArrayElemTypeDef, DataType as SqlDataType, Expr as SqlExpr, FunctionArg, FunctionArgExpr,
    FunctionArguments, ObjectName, Query, Reset, ResetStatement, SelectItem, Set, SetExpr,
    Statement, TableFactor, UnaryOperator, Value, ValueWithSpan, Visit, Visitor, visit_expressions,
    visit_relations,
};
use pgwire::api::ClientInfo;
use pgwire::api::results::{Response, Tag};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::response::TransactionStatus;
use sqlmetric_engine::{
    DOMAIN_TYPE_REFUSAL, EngineError, NUMERIC_MATH_FUNCTIONS, numeric_math_refusal,
};

use crate::dev::_helpers::postgres::bounded_series::series_limit_message;
use crate::dev::_helpers::postgres::from_functions::reads_column;
use crate::dev::_helpers::postgres::json_placement::{misplaced_json, unwritten_json_argument};
use crate::dev::_helpers::postgres::numeric::{unknown_scale_message, unscaled};
use crate::dev::_helpers::postgres::numeric_scales::NumericScales;
use crate::dev::_helpers::postgres::planners::postgres_type_name;
use crate::dev::_helpers::postgres::reg_casts::{reg_value_refusal, regproc_refusal};
use crate::dev::_helpers::postgres::regproc_casts::passed_regproc;
use crate::dev::_helpers::postgres::set_returning_rule::SetReturningRows;
use crate::dev::_helpers::postgres::settings::{non_iso_text_style, non_utc_zone};
use crate::dev::_helpers::postgres::subquery_rule::{PlannableSubqueries, compares_with_outer};
use crate::dev::_helpers::pushdown::pushdown_rule::view_table;
use crate::dev::constants::{
    AVG, BASE_LOG_ARGUMENTS, COALESCE, CURRENT_SETTING, CURRENT_TIME, DATATYPE_MISMATCH,
    DIVISION_OPERATION, EXTRA_FLOAT_DIGITS_METADATA, FAILED_TRANSACTION, FEATURE_NOT_SUPPORTED,
    FLOAT_OUT, INFORMATION_SCHEMA, INFORMATION_SCHEMA_ROWS_FUNCTION, INVALID_TEXT_REPRESENTATION,
    LOG, MAX_LITERAL_DIGITS, MAX_SERIES_VALUES, NUMERIC_DIVISION, NUMERIC_TYPE_NAME, OID,
    PG_TYPEOF, PLANNED_CASTS, PROGRAM_LIMIT_EXCEEDED, SCALE_DEPENDENT_FUNCTIONS, SCALED_AVG_ARGS,
    SCALED_DIVISION_ARGS, SERIES_FUNCTIONS, SET_RETURNING_FUNCTIONS, SHIFTING_WINDOW_FUNCTIONS,
    SHORTEST_FLOAT_DIGITS, TEMPORAL_TEXT, TEXT_CAST, UNDEFINED_FUNCTION, VIEW_QUERY_FUNCTIONS,
    WRITTEN_CASTS,
};

/// The session variables a connection keeps (`ServerSettings`); any other `SET` is answered without effect, so no client changes the shared DataFusion settings.
const CONNECTION_VARIABLES: [&str; 8] = [
    "statement_timeout",
    "timezone",
    "datestyle",
    "bytea_output",
    "intervalstyle",
    "application_name",
    "extra_float_digits",
    "search_path",
];

/// Why a statement using `json_build_object`'s answer other than as a column it sends is refused: dev holds it as text, where PostgreSQL 17 answers `json`, which it neither compares, sorts, groups nor passes to a string function.
const JSON_REFUSAL: &str = "sqlmetric dev answers json_build_object as text, where PostgreSQL 17 answers json, which it does not compare, sort, group or pass to string functions; it is answered only as a column of the query, directly, in a CASE or a scalar subquery, or cast to text, and this statement is refused";

/// Why a statement that is no query over semantic views is refused.
const REFUSED_STATEMENT: &str =
    "sqlmetric dev answers only queries over semantic views; this statement is refused";

/// Refuses every statement but a query, a connection setting, a transaction, savepoint or cursor statement, before DataFusion plans it. It sees only the statements the fallback answers: a query the engine answers, and a session statement SQLBabel reads, which `Transactions`, `ServerSettings` and `Cursors` answer as this guard would, skip it.
#[derive(Debug)]
pub(crate) struct StatementGuard;

/// What the guard does with a statement.
enum Verdict {
    /// Hand it on to the next hook and then DataFusion.
    Pass,
    /// Answer it with this command tag without changing anything: a `SET` of a shared setting, or a savepoint, which has nothing to undo in a read-only session.
    Acknowledge(&'static str),
    /// Refuse it with this SQLSTATE, saying why.
    Refuse(&'static str, String),
}

/// The guard's verdict on `statement`, sent in a failed transaction when `failed_transaction`: a query refused when its plan would create, change or drop anything, such as `SELECT ... INTO`, or reads a semantic view and calls a function outside the allowlist.
async fn verdict(
    statement: &Statement,
    session_context: &SessionContext,
    failed_transaction: bool,
    settings: &HashMap<String, String>,
) -> Verdict {
    match kind(statement, failed_transaction) {
        Verdict::Pass => match plan_refusal(statement, session_context, settings).await {
            Some((code, reason)) => Verdict::Refuse(code, reason),
            None => Verdict::Pass,
        },
        verdict => verdict,
    }
}

/// The plan of `statement`, a query calling one of `SET_RETURNING_FUNCTIONS`, with their rows, so a prepared statement describes each call's column as the type of its rows, as PostgreSQL does, where DataFusion's own plan would describe it before `SetReturningRows` turns its lists into rows. The handlers bind, time out and run the plan as any other; another statement is planned by DataFusion as the handlers parse it.
pub(crate) async fn set_returning_plan(
    statement: &Statement,
    session_context: &SessionContext,
) -> Option<PgWireResult<LogicalPlan>> {
    if !matches!(statement, Statement::Query(_)) || !calls_set_returning(statement) {
        return None;
    }
    let state = session_context.state();
    let planned: Result<LogicalPlan, DataFusionError> = async {
        let plan: LogicalPlan = state
            .statement_to_plan(DataFusionStatement::Statement(Box::new(statement.clone())))
            .await?;
        SetReturningRows.analyze(plan, state.config_options())
    }
    .await;
    Some(planned.map_err(|error: DataFusionError| PgWireError::ApiError(Box::new(error))))
}

/// Whether `expression` is a call of one of `SET_RETURNING_FUNCTIONS`, by its last name.
fn set_returning_call(expression: &SqlExpr) -> bool {
    match expression {
        SqlExpr::Function(function) => function.name.0.last().is_some_and(|name| {
            name.as_ident().is_some_and(|name| {
                SET_RETURNING_FUNCTIONS.contains(&name.value.to_ascii_lowercase().as_str())
            })
        }),
        _ => false,
    }
}

/// Whether `node` calls one of `SET_RETURNING_FUNCTIONS` anywhere in it, its subqueries too.
fn calls_set_returning(node: &impl Visit) -> bool {
    visit_expressions(node, |expression: &SqlExpr| {
        match set_returning_call(expression) {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        }
    })
    .is_break()
}

/// Finds a call of one of `SET_RETURNING_FUNCTIONS` written directly in the expression it visits, outside its subqueries, which return their own rows.
#[derive(Default)]
struct DirectSetReturning {
    depth: usize,
}

impl Visitor for DirectSetReturning {
    type Break = ();

    fn pre_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _query: &Query) -> ControlFlow<Self::Break> {
        self.depth -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expression: &SqlExpr) -> ControlFlow<Self::Break> {
        match self.depth == 0 && set_returning_call(expression) {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        }
    }
}

/// Whether `node` calls one of `SET_RETURNING_FUNCTIONS` outside its subqueries.
fn returns_set_directly(node: &impl Visit) -> bool {
    node.visit(&mut DirectSetReturning::default()).is_break()
}

/// The SQLSTATE and reason PostgreSQL refuses a set-returning function call in `expression` with, by where it sits: in a `CASE` condition, 42804 as its condition must not return a set; elsewhere in a `CASE` or in `COALESCE`, 0A000. DataFusion would answer these, so the guard refuses them before either engine reads the statement. A call inside a subquery of these returns that subquery's rows, which PostgreSQL answers, so it does not count.
fn set_returning_placement(expression: &SqlExpr) -> Option<(&'static str, String)> {
    let refused = |construct: &str| {
        Some((
            FEATURE_NOT_SUPPORTED,
            format!("set-returning functions are not allowed in {construct}"),
        ))
    };
    match expression {
        SqlExpr::Case { conditions, .. }
            if conditions
                .iter()
                .any(|when| returns_set_directly(&when.condition)) =>
        {
            Some((
                DATATYPE_MISMATCH,
                "argument of CASE/WHEN must not return a set".to_owned(),
            ))
        }
        SqlExpr::Case { .. } if returns_set_directly(expression) => refused("CASE"),
        SqlExpr::Function(function)
            if function
                .name
                .0
                .last()
                .and_then(|name| name.as_ident())
                .is_some_and(|name| name.value.eq_ignore_ascii_case(COALESCE))
                && returns_set_directly(&function.args) =>
        {
            refused("COALESCE")
        }
        _ => None,
    }
}

/// The SQLSTATE and reason a query `statement` runs, its own or a cursor's, is refused with: it passes a subquery to a function, as `ARRAY(SELECT ...)` does, which DataFusion would plan without the subquery; it calls a set-returning function in `FROM` `FromRefusals` refuses; it would answer a function's oid for its name, as `regproc_refusal` says, or another reg type's, as `reg_value_refusal` says; it uses `json_build_object`'s answer other than as a column it sends, as `misplaced_json` says; or, once planned, it passes `json_build_object` an argument whose JSON form dev does not write as PostgreSQL does, as `unwritten_json_argument` says, it passes a `regproc` through an expression that drops its type, as `passed_regproc` says, it writes, it compares an integer or `oid` column with text that reads as no number, as PostgreSQL refuses with 22P02, it holds a scalar subquery comparing the outer row other than by equality, which DataFusion does not decorrelate, or it reads a semantic view and calls a function outside `VIEW_QUERY_FUNCTIONS`. A query that does not plan passes, for DataFusion to report. The plan is checked before optimizing, so no function is folded away first.
async fn plan_refusal(
    statement: &Statement,
    session_context: &SessionContext,
    settings: &HashMap<String, String>,
) -> Option<(&'static str, String)> {
    if let ControlFlow::Break(function) =
        visit_expressions(statement, |expression: &SqlExpr| match expression {
            SqlExpr::Function(function)
                if matches!(function.args, FunctionArguments::Subquery(_)) =>
            {
                ControlFlow::Break(function.name.to_string())
            }
            _ => ControlFlow::Continue(()),
        })
    {
        return Some((
            FEATURE_NOT_SUPPORTED,
            format!(
                "sqlmetric dev cannot pass a subquery to a function, as {function}(SELECT ...) does; this statement is refused"
            ),
        ));
    }
    if let ControlFlow::Break(refusal) = statement.visit(&mut FromRefusals) {
        return Some(refusal);
    }
    if let Some(refusal) = regproc_refusal(statement).or_else(|| reg_value_refusal(statement)) {
        return Some((FEATURE_NOT_SUPPORTED, refusal));
    }
    if misplaced_json(statement) {
        return Some((FEATURE_NOT_SUPPORTED, JSON_REFUSAL.to_owned()));
    }
    let domains: bool = names_domains(statement);
    if domains && calls_named(statement, PG_TYPEOF) {
        return Some((FEATURE_NOT_SUPPORTED, DOMAIN_TYPE_REFUSAL.to_owned()));
    }
    if let ControlFlow::Break(refusal) =
        visit_expressions(
            statement,
            |expression: &SqlExpr| match set_returning_placement(expression) {
                Some(refusal) => ControlFlow::Break(refusal),
                None => ControlFlow::Continue(()),
            },
        )
    {
        return Some(refusal);
    }
    let queries: Vec<Box<Query>> = match statement {
        Statement::Query(query) => vec![query.clone()],
        Statement::Declare { stmts } => stmts
            .iter()
            .filter_map(|declare| declare.for_query.clone())
            .collect(),
        _ => Vec::new(),
    };
    let reads_only: SQLOptions = SQLOptions::new()
        .with_allow_ddl(false)
        .with_allow_dml(false)
        .with_allow_statements(false);
    for query in queries {
        let planned = session_context
            .state()
            .statement_to_plan(DataFusionStatement::Statement(Box::new(Statement::Query(
                query,
            ))))
            .await;
        let Ok(plan) = planned else {
            continue;
        };
        if reads_only.verify_plan(&plan).is_err() {
            return Some((FEATURE_NOT_SUPPORTED, REFUSED_STATEMENT.to_owned()));
        }
        if domains
            && plan.schema().fields().iter().any(|field| {
                matches!(
                    field.data_type(),
                    DataType::List(_)
                        | DataType::LargeList(_)
                        | DataType::FixedSizeList(..)
                        | DataType::Struct(_)
                )
            })
        {
            return Some((FEATURE_NOT_SUPPORTED, DOMAIN_TYPE_REFUSAL.to_owned()));
        }
        if let Some(argument) = unwritten_json_argument(&plan) {
            return Some((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev writes json_build_object's values as PostgreSQL 17 does only for booleans, smallint and bigint, text and NULL, not {argument}; this statement is refused"
                ),
            ));
        }
        if let Some(refusal) = session_refusal(&plan, session_context, settings) {
            return Some((FEATURE_NOT_SUPPORTED, refusal));
        }
        if let Some(refusal) = passed_regproc(&plan) {
            return Some((FEATURE_NOT_SUPPORTED, refusal));
        }
        if calls(&plan, CURRENT_TIME) {
            return Some((
                FEATURE_NOT_SUPPORTED,
                "sqlmetric dev has no time with time zone type, which current_time answers; this statement is refused. Use now() or localtime instead".to_owned(),
            ));
        }
        if let Some(float) = float_read_as_numeric(&plan, session_context.state().config_options())
        {
            return Some((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev reads a {float} meeting a numeric, in VALUES, a UNION, CASE, coalesce, an ARRAY or the like, as numeric, where PostgreSQL 17 reads both as {float}; this statement is refused. Cast both sides explicitly to one type, such as x::{float}"
                ),
            ));
        }
        if let Some(invalid) = invalid_number(&plan) {
            return Some((INVALID_TEXT_REPRESENTATION, invalid));
        }
        if let Some(named) = unnamed_setting(&plan) {
            return Some((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev reads a setting only when current_setting names it, as by current_setting('search_path'), not by {named}; this statement is refused"
                ),
            ));
        }
        let planned: LogicalPlan = PlannableSubqueries
            .analyze(plan.clone(), session_context.state().config_options())
            .unwrap_or_else(|_| plan.clone());
        if let Some(condition) = non_equality_correlation(&planned) {
            return Some((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev cannot answer a scalar subquery that compares the outer row other than by equality, as by {condition}; this statement is refused"
                ),
            ));
        }
        if let Some(refusal) = numeric_math(&plan) {
            return Some(refusal);
        }
        let scaled: LogicalPlan = NumericScales
            .analyze(planned.clone(), session_context.state().config_options())
            .unwrap_or(planned);
        if let Some(operation) = scale_dependent(&scaled) {
            return Some((FEATURE_NOT_SUPPORTED, unknown_scale_message(&operation)));
        }
        if let Some(function) = refused_function(&plan) {
            return Some((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "a query over a semantic view may call only the listed scalar functions; {function}() is not allowed"
                ),
            ));
        }
    }
    None
}

/// Refuses, with its SQLSTATE and reason, a set-returning function in `FROM` dev cannot answer: one whose arguments read a column, as Sigma's `generate_series(array_lower(con.conkey, 1), array_upper(con.conkey, 1))` reads the outer row's, or a `LATERAL` subquery selecting one of `SET_RETURNING_FUNCTIONS`, as `LATERAL (SELECT generate_subscripts(i.indkey, 1))` does, since PostgreSQL reads each row of the table before it and DataFusion cannot plan the reference, with 0A000; and a series of literal integers of more than `MAX_SERIES_VALUES` values, with 54000, since a client cannot cancel the rows dev is computing.
struct FromRefusals;

impl Visitor for FromRefusals {
    type Break = (&'static str, String);

    fn pre_visit_table_factor(&mut self, table: &TableFactor) -> ControlFlow<Self::Break> {
        let lateral = |function: String| {
            ControlFlow::Break((
                FEATURE_NOT_SUPPORTED,
                format!(
                    "sqlmetric dev cannot answer a set-returning function in FROM that reads another table's row, as {function} does; this statement is refused"
                ),
            ))
        };
        match table {
            TableFactor::Table {
                name,
                args: Some(args),
                ..
            } => {
                if args.args.iter().any(reads_column) {
                    return lateral(format!("{name}(...)"));
                }
                match literal_series_values(name, &args.args) {
                    Some(values) if values > MAX_SERIES_VALUES => {
                        ControlFlow::Break((PROGRAM_LIMIT_EXCEEDED, series_limit_message(values)))
                    }
                    _ => ControlFlow::Continue(()),
                }
            }
            TableFactor::Derived {
                lateral: true,
                subquery,
                ..
            } => match subquery.body.as_ref() {
                SetExpr::Select(select) => select
                    .projection
                    .iter()
                    .find_map(|item: &SelectItem| match item {
                        SelectItem::UnnamedExpr(SqlExpr::Function(function))
                        | SelectItem::ExprWithAlias {
                            expr: SqlExpr::Function(function),
                            ..
                        } if function.name.0.last().is_some_and(|name| {
                            name.as_ident().is_some_and(|name| {
                                SET_RETURNING_FUNCTIONS
                                    .contains(&name.value.to_ascii_lowercase().as_str())
                            })
                        }) =>
                        {
                            Some(format!("LATERAL (SELECT {}(...))", function.name))
                        }
                        _ => None,
                    })
                    .map_or(ControlFlow::Continue(()), lateral),
                _ => ControlFlow::Continue(()),
            },
            _ => ControlFlow::Continue(()),
        }
    }
}

/// How many values `name`, a series function called in `FROM` with `args`, returns, when they are integer literals, as `generate_series(1, 300000000)`; none otherwise: a stop alone counts from 0, `range`'s excluded stop is counted, and a zero step counts none, for DataFusion to refuse.
fn literal_series_values(name: &ObjectName, args: &[FunctionArg]) -> Option<u128> {
    let function: String = name.to_string().to_ascii_lowercase();
    if !SERIES_FUNCTIONS.contains(&function.as_str()) {
        return None;
    }
    let integers: Vec<i128> = args
        .iter()
        .map(|argument: &FunctionArg| match argument {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expression)) => integer_literal(expression),
            _ => None,
        })
        .collect::<Option<Vec<i128>>>()?;
    let (start, stop, step): (i128, i128, i128) = match integers.as_slice() {
        [stop] => (0, *stop, 1),
        [start, stop] => (*start, *stop, 1),
        [start, stop, step] => (*start, *stop, *step),
        _ => return None,
    };
    let span: i128 = stop - start;
    if step == 0 || (span != 0 && span.signum() != step.signum()) {
        return Some(0);
    }
    Some((span / step).unsigned_abs() + 1)
}

/// The integer `expression` writes, as `300000000` or `-2`, of at most `MAX_LITERAL_DIGITS` digits; none for any other expression.
fn integer_literal(expression: &SqlExpr) -> Option<i128> {
    match expression {
        SqlExpr::Value(ValueWithSpan {
            value: Value::Number(digits, _),
            ..
        }) if !digits.is_empty()
            && digits.len() <= MAX_LITERAL_DIGITS
            && digits.bytes().all(|byte: u8| byte.is_ascii_digit()) =>
        {
            Some(digits.bytes().fold(0, |value: i128, byte: u8| {
                value * 10 + i128::from(byte - b'0')
            }))
        }
        SqlExpr::UnaryOp {
            op: UnaryOperator::Minus,
            expr,
        } => integer_literal(expr).map(|value: i128| -value),
        SqlExpr::Nested(inner) => integer_literal(inner),
        _ => None,
    }
}

/// Whether `statement` reads a value of an `information_schema` domain: it reads a view of `information_schema`, every column of which has one of its domains, though not its one set-returning function, `_pg_expandarray`, whose columns have no domain, or casts to a type of that schema. PostgreSQL 17 names such a value's type, and its array's, by the domain, where dev holds the domain's base type.
fn names_domains(statement: &Statement) -> bool {
    let in_schema = |name: &ObjectName| {
        matches!(
            name.0.as_slice(),
            [schema, _] if schema
                .as_ident()
                .is_some_and(|schema| schema.value.eq_ignore_ascii_case(INFORMATION_SCHEMA))
        )
    };
    let typed = |data_type: &SqlDataType| match data_type {
        SqlDataType::Custom(name, _) => in_schema(name),
        SqlDataType::Array(ArrayElemTypeDef::SquareBracket(element, _))
        | SqlDataType::Array(ArrayElemTypeDef::AngleBracket(element))
        | SqlDataType::Array(ArrayElemTypeDef::Parenthesis(element)) => {
            matches!(&**element, SqlDataType::Custom(name, _) if in_schema(name))
        }
        _ => false,
    };
    let function = |name: &ObjectName| {
        name.0
            .last()
            .and_then(|part| part.as_ident())
            .is_some_and(|last| {
                last.value
                    .eq_ignore_ascii_case(INFORMATION_SCHEMA_ROWS_FUNCTION)
            })
    };
    visit_relations(statement, |relation: &ObjectName| {
        match in_schema(relation) && !function(relation) {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        }
    })
    .is_break()
        || visit_expressions(statement, |expression: &SqlExpr| match expression {
            SqlExpr::Cast { data_type, .. } if typed(data_type) => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        })
        .is_break()
}

/// Whether `statement` calls the function `name` anywhere, by its last name.
fn calls_named(statement: &Statement, name: &str) -> bool {
    visit_expressions(statement, |expression: &SqlExpr| match expression {
        SqlExpr::Function(function)
            if function
                .name
                .0
                .last()
                .and_then(|part| part.as_ident())
                .is_some_and(|ident| ident.value.eq_ignore_ascii_case(name)) =>
        {
            ControlFlow::Break(())
        }
        _ => ControlFlow::Continue(()),
    })
    .is_break()
}

/// The first function outside `VIEW_QUERY_FUNCTIONS` that `plan` calls anywhere, its subqueries included, when it reads a semantic view.
fn refused_function(plan: &LogicalPlan) -> Option<String> {
    let mut reads_view: bool = false;
    let mut refused: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node| {
        if let LogicalPlan::TableScan(scan) = node
            && view_table(scan).is_some()
        {
            reads_view = true;
        }
        node.apply_expressions(|expression| {
            expression.apply(|inner| {
                if let Expr::ScalarFunction(function) = inner
                    && refused.is_none()
                    && !VIEW_QUERY_FUNCTIONS.contains(&function.name())
                {
                    refused = Some(function.name().to_owned());
                }
                Ok(TreeNodeRecursion::Continue)
            })
        })
    });
    refused.filter(|_| reads_view)
}

/// The first condition by which a scalar subquery of `plan`, anywhere, still compares its own columns with the outer row other than by equality once `PlannableSubqueries` has rewritten it, as `n.oid > c.relnamespace` in an aggregate's filter does: DataFusion does not decorrelate such a subquery, so it is refused with that condition named.
fn non_equality_correlation(plan: &LogicalPlan) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node| {
        node.apply_expressions(|expression| {
            expression.apply(|inner| {
                if let Expr::ScalarSubquery(subquery) = inner
                    && found.is_none()
                {
                    found = compared_with_outer(&subquery.subquery);
                }
                Ok(TreeNodeRecursion::Continue)
            })
        })
    });
    found
}

/// The first condition of `subquery`'s own filters and joins, its nested subqueries aside, that compares its columns with the outer row other than by equality.
fn compared_with_outer(subquery: &LogicalPlan) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = subquery.apply(|node| {
        let conditions: Vec<&Expr> = match node {
            LogicalPlan::Filter(filter) => split_conjunction(&filter.predicate),
            LogicalPlan::Join(join) => join.filter.iter().flat_map(split_conjunction).collect(),
            _ => Vec::new(),
        };
        found = conditions
            .into_iter()
            .find(|condition: &&Expr| compares_with_outer(condition))
            .map(ToString::to_string);
        Ok(if found.is_some() {
            TreeNodeRecursion::Stop
        } else {
            TreeNodeRecursion::Continue
        })
    });
    found
}

/// The refusal of `plan`, a prepared statement's plan once its parameters are bound, when binding made it scale-dependent: a parameter cast to `numeric` is described with no places, and bound as text it holds `NUMERIC_SCALE` places, whose display scale dev does not carry, so a division, `avg` or another `SCALE_DEPENDENT_FUNCTIONS` call of it would answer at another scale than PostgreSQL's; checked once `NumericScales` has passed the scales it traces, as the simple protocol's guard does.
pub(crate) fn bound_refusal(plan: &LogicalPlan, options: &ConfigOptions) -> Option<PgWireError> {
    let scaled: LogicalPlan = NumericScales
        .analyze(plan.clone(), options)
        .unwrap_or_else(|_| plan.clone());
    scale_dependent(&scaled).map(|operation: String| {
        PgWireError::UserError(Box::new(ErrorInfo::new(
            "ERROR".to_owned(),
            FEATURE_NOT_SUPPORTED.to_owned(),
            unknown_scale_message(&operation),
        )))
    })
}

/// The first cast to text, function or aggregate anywhere in `plan`, its subqueries included, whose answer PostgreSQL writes or scales by the display scale of its argument, a cast to text or one of `SCALE_DEPENDENT_FUNCTIONS`, or a `numeric` division, called on a division's or an `avg`'s result, whose display scale dev does not carry: it would answer a value PostgreSQL does not. A division or `avg` that `NumericScales` passed its operands' display scales passes.
fn scale_dependent(plan: &LogicalPlan) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                if let Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field }) =
                    inner
                    && matches!(
                        field.data_type(),
                        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
                    )
                    && expr
                        .get_type(&schema)
                        .is_ok_and(|data_type: DataType| unscaled(&data_type))
                    && found.is_none()
                {
                    found = Some(TEXT_CAST.to_string());
                }
                if let Expr::BinaryExpr(BinaryExpr {
                    left,
                    op: Operator::StringConcat,
                    right,
                }) = inner
                    && [left, right].iter().any(|operand| {
                        operand
                            .get_type(&schema)
                            .is_ok_and(|data_type: DataType| unscaled(&data_type))
                    })
                    && found.is_none()
                {
                    found = Some(TEXT_CAST.to_string());
                }
                let called: Option<(&str, &[Expr])> = match inner {
                    Expr::ScalarFunction(ScalarFunction { func, args }) => {
                        Some((func.name(), args.as_slice()))
                    }
                    Expr::AggregateFunction(function) => {
                        Some((function.func.name(), function.params.args.as_slice()))
                    }
                    _ => None,
                };
                if let Some((name, args)) = called
                    && (SCALE_DEPENDENT_FUNCTIONS.contains(&name) || name == NUMERIC_DIVISION)
                    && !reads_display_scales(name, args)
                    && args.iter().any(|argument: &Expr| {
                        argument
                            .get_type(&schema)
                            .is_ok_and(|data_type: DataType| unscaled(&data_type))
                    })
                    && found.is_none()
                {
                    found = Some(match name == NUMERIC_DIVISION {
                        true => DIVISION_OPERATION.to_string(),
                        false => name.to_string(),
                    });
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(if found.is_some() {
            TreeNodeRecursion::Stop
        } else {
            TreeNodeRecursion::Continue
        })
    });
    found
}

/// The float type, as PostgreSQL names it, that DataFusion's type coercion of `plan` reads as `numeric` where `plan` does not write that cast: a float meeting a `numeric` in a common type, as in a `VALUES` or `UNION` column, a `CASE`, `coalesce` or `ARRAY[...]`, an array concatenation or a `lag` or `lead` default, which DataFusion resolves to `numeric(30, 15)`, rounding the float to 15 places, where PostgreSQL 17 resolves it to the float, since it casts no float to `numeric` implicitly. The casts DataFusion's planner writes into `VALUES` rows, to their column's type, count as coercion's, so a cast written to exactly that type there counts so too.
fn float_read_as_numeric(plan: &LogicalPlan, options: &ConfigOptions) -> Option<String> {
    let coerced: LogicalPlan = match TypeCoercion::new().analyze(plan.clone(), options) {
        Ok(coerced) => coerced,
        Err(_) => return None,
    };
    let written: Vec<DataType> = float_to_numeric_casts(plan, WRITTEN_CASTS);
    let mut planned: Vec<DataType> = float_to_numeric_casts(&coerced, PLANNED_CASTS);
    planned.extend(float_defaults(plan));
    if planned.len() <= written.len() {
        return None;
    }
    let float: &DataType = planned
        .iter()
        .max_by_key(|data_type| data_type.primitive_width())?;
    Some(postgres_type_name(float))
}

/// The float type of each cast of a float, or an array of floats, to `numeric` in `plan`, its subqueries included, but for an operand of a comparison, an `IN`, a `BETWEEN`, a simple `CASE` or the keys of a join other than the semi or anti join an `INTERSECT` or `EXCEPT` plans as, whose answer takes the `numeric` side's type, which DataFusion also compares as `numeric(30, 15)`, a difference past the fifteenth place this does not refuse; a `VALUES` row's cast to its column's type is passed over, its value read instead, unless `planned`, as `float_read_as_numeric` counts them.
fn float_to_numeric_casts(plan: &LogicalPlan, planned: bool) -> Vec<DataType> {
    let mut floats: Vec<DataType> = Vec::new();
    let mut compared: Vec<DataType> = Vec::new();
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        if let LogicalPlan::Join(join) = node
            && !matches!(join.join_type, JoinType::LeftSemi | JoinType::LeftAnti)
        {
            for (left, right) in &join.on {
                compared.extend(float_to_numeric(left, &schema));
                compared.extend(float_to_numeric(right, &schema));
            }
        }
        let mut read = |expression: &Expr| {
            expression.apply(|inner: &Expr| {
                floats.extend(float_to_numeric(inner, &schema));
                for operand in compared_operands(inner) {
                    compared.extend(float_to_numeric(operand, &schema));
                }
                Ok(TreeNodeRecursion::Continue)
            })
        };
        match node {
            LogicalPlan::Values(values) if !planned => {
                for row in &values.values {
                    for (column, value) in row.iter().enumerate() {
                        let _ = read(match value {
                            Expr::Cast(Cast { expr, field })
                                if field.data_type() == values.schema.field(column).data_type() =>
                            {
                                expr
                            }
                            value => value,
                        });
                    }
                }
            }
            node => {
                let _ = node.apply_expressions(|expression: &Expr| read(expression));
            }
        }
        Ok(TreeNodeRecursion::Continue)
    });
    for float in compared {
        if let Some(position) = floats.iter().position(|counted| *counted == float) {
            floats.swap_remove(position);
        }
    }
    floats
}

/// The operands `expression` compares, when it is a comparison, an `IN` list or subquery, a `BETWEEN` or a simple `CASE`; a join's keys are compared too, as `float_to_numeric_casts` reads them.
fn compared_operands(expression: &Expr) -> Vec<&Expr> {
    match expression {
        Expr::BinaryExpr(BinaryExpr {
            left,
            op:
                Operator::Eq
                | Operator::NotEq
                | Operator::Lt
                | Operator::LtEq
                | Operator::Gt
                | Operator::GtEq
                | Operator::IsDistinctFrom
                | Operator::IsNotDistinctFrom,
            right,
        }) => {
            vec![left, right]
        }
        Expr::InList(in_list) => {
            let mut operands: Vec<&Expr> = vec![&in_list.expr];
            operands.extend(in_list.list.iter());
            operands
        }
        Expr::Between(between) => vec![&between.expr, &between.low, &between.high],
        Expr::InSubquery(in_subquery) => vec![&in_subquery.expr],
        Expr::Case(case) => {
            let mut operands: Vec<&Expr> = Vec::new();
            if let Some(operand) = &case.expr {
                operands.push(operand);
                for (when, _) in &case.when_then_expr {
                    operands.push(when);
                }
            }
            operands
        }
        _ => Vec::new(),
    }
}

/// The float type of each float default of a `lag` or `lead` over a `numeric` value in `plan`, its subqueries included, which DataFusion reads as the value's `numeric` type where PostgreSQL 17 reads both as the float.
fn float_defaults(plan: &LogicalPlan) -> Vec<DataType> {
    let mut floats: Vec<DataType> = Vec::new();
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                let Expr::WindowFunction(window) = inner else {
                    return Ok(TreeNodeRecursion::Continue);
                };
                let [value, _, default] = window.params.args.as_slice() else {
                    return Ok(TreeNodeRecursion::Continue);
                };
                if !SHIFTING_WINDOW_FUNCTIONS.contains(&window.fun.name()) {
                    return Ok(TreeNodeRecursion::Continue);
                }
                if let (Ok(DataType::Decimal128(..) | DataType::Decimal256(..)), Ok(default)) =
                    (value.get_type(&schema), default.get_type(&schema))
                    && default.is_floating()
                {
                    floats.push(default);
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(TreeNodeRecursion::Continue)
    });
    floats
}

/// The float type `expression` casts to `numeric`, when it is a cast of a float, or an array of floats, to `numeric`, or an array of it, over `schema`.
fn float_to_numeric(expression: &Expr, schema: &DFSchema) -> Option<DataType> {
    let (value, field) = match expression {
        Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field }) => (expr, field),
        _ => return None,
    };
    let from: DataType = match value.get_type(schema) {
        Ok(from) => element_type(&from),
        Err(_) => return None,
    };
    let numeric: bool = matches!(
        element_type(field.data_type()),
        DataType::Decimal128(..) | DataType::Decimal256(..)
    );
    (numeric && from.is_floating()).then_some(from)
}

/// The type of `data_type`'s innermost elements when it is an array, else `data_type`.
fn element_type(data_type: &DataType) -> DataType {
    match data_type {
        DataType::List(field) | DataType::LargeList(field) | DataType::FixedSizeList(field, _) => {
            element_type(field.data_type())
        }
        data_type => data_type.clone(),
    }
}

/// The refusal of the first call anywhere in `plan`, its subqueries included, of a square root, exponential, logarithm or power PostgreSQL 17 computes over `numeric`, whose digits dev does not match: `log(b, x)`, which PostgreSQL has only over `numeric`, or another of `NUMERIC_MATH_FUNCTIONS` given a `numeric` argument and no float one, which PostgreSQL resolves to its `numeric` form, since it casts no float to `numeric` implicitly. A `log(b, x)` given a float is refused with 42883, as PostgreSQL finds no such function. Types are read as planned, before coercion: DataFusion resolves a `numeric` meeting a float in a `UNION`, `VALUES`, `CASE`, `coalesce` or array to `numeric(30, 15)`, where PostgreSQL resolves `double precision`, so such a call is refused too rather than answered from the rounded value. An argument whose type does not resolve counts as `numeric`, so the call is refused rather than answered in float.
fn numeric_math(plan: &LogicalPlan) -> Option<(&'static str, String)> {
    math_calls(plan)
        .iter()
        .find_map(|(name, arguments)| math_refusal(name, arguments))
}

/// The refusal of a call of `name`, one of `NUMERIC_MATH_FUNCTIONS`, over arguments of the types `settled`, an error for one that does not resolve; `None` when PostgreSQL computes it in float, as dev does.
fn math_refusal(
    name: &str,
    settled: &[Result<DataType, DataFusionError>],
) -> Option<(&'static str, String)> {
    let float: bool = settled
        .iter()
        .any(|data_type| matches!(data_type, Ok(data_type) if data_type.is_floating()));
    let numeric: bool = settled.iter().any(|data_type| {
        matches!(
            data_type,
            Err(_) | Ok(DataType::Decimal128(..) | DataType::Decimal256(..))
        )
    });
    let mut types: Vec<String> = Vec::new();
    for data_type in settled {
        types.push(match data_type {
            Ok(data_type) => postgres_type_name(data_type),
            Err(_) => NUMERIC_TYPE_NAME.to_owned(),
        });
    }
    match (
        name == LOG && settled.len() == BASE_LOG_ARGUMENTS,
        float,
        numeric,
    ) {
        (true, true, _) => Some((
            UNDEFINED_FUNCTION,
            format!("function {LOG}({}) does not exist", types.join(", ")),
        )),
        (true, false, _) | (false, false, true) => {
            let refusal: EngineError = numeric_math_refusal(name, settled.len());
            Some((refusal.code, refusal.message))
        }
        _ => None,
    }
}

/// Every call of `NUMERIC_MATH_FUNCTIONS` in `plan`, its subqueries included, in the order they are met: its name and its arguments' types, an error for one that does not resolve.
fn math_calls(plan: &LogicalPlan) -> Vec<(String, Vec<Result<DataType, DataFusionError>>)> {
    let mut calls: Vec<(String, Vec<Result<DataType, DataFusionError>>)> = Vec::new();
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                let Expr::ScalarFunction(ScalarFunction { func, args }) = inner else {
                    return Ok(TreeNodeRecursion::Continue);
                };
                if !NUMERIC_MATH_FUNCTIONS.contains(&func.name()) {
                    return Ok(TreeNodeRecursion::Continue);
                }
                let arguments: Vec<Result<DataType, DataFusionError>> = args
                    .iter()
                    .map(|argument: &Expr| argument.get_type(&schema))
                    .collect();
                calls.push((func.name().to_owned(), arguments));
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(TreeNodeRecursion::Continue)
    });
    calls
}

/// Why `plan` is refused under the session's `settings`, when its answer depends on one dev does not keep: a `timestamp with time zone` read or answered outside UTC, a `timestamp`, `time` or `interval` cast to text outside the ISO `DateStyle` and `postgres` `IntervalStyle`, or a float cast to text at an `extra_float_digits` below 1, where PostgreSQL rounds it. Each is judged on the plan as analyzed, so a rule's own casts count.
fn session_refusal(
    plan: &LogicalPlan,
    session_context: &SessionContext,
    settings: &HashMap<String, String>,
) -> Option<String> {
    let zone: Option<String> = non_utc_zone(settings);
    let style: Option<String> = non_iso_text_style(settings);
    let digits: Option<&String> =
        settings
            .get(EXTRA_FLOAT_DIGITS_METADATA)
            .filter(|digits: &&String| {
                digits
                    .parse::<i8>()
                    .is_ok_and(|digits: i8| digits < SHORTEST_FLOAT_DIGITS)
            });
    if zone.is_none() && style.is_none() && digits.is_none() {
        return None;
    }
    let state = session_context.state();
    let analyzed: LogicalPlan = state
        .analyzer()
        .execute_and_check(plan.clone(), state.config_options(), |_, _| {})
        .unwrap_or_else(|_| plan.clone());
    if let Some(zone) = zone
        && reads_zoned_time(&analyzed)
    {
        return Some(format!(
            "sqlmetric dev answers timestamp with time zone values in UTC only, and this session's TimeZone is {zone}; this statement is refused. SET TIME ZONE 'UTC' to run it"
        ));
    }
    if let Some(digits) = digits
        && calls(&analyzed, FLOAT_OUT)
    {
        return Some(format!(
            "sqlmetric dev writes a float as text in its shortest exact form only, as PostgreSQL writes it for an extra_float_digits of 1 or more, and this session's extra_float_digits is {digits}; this statement is refused"
        ));
    }
    let style: String = style?;
    calls(&analyzed, TEMPORAL_TEXT).then(|| format!(
        "sqlmetric dev writes a timestamp, time or interval as text in the ISO DateStyle and postgres IntervalStyle only, and this session's {style}; this statement is refused"
    ))
}

/// Whether `plan`, its subqueries included, calls the function `name`.
fn calls(plan: &LogicalPlan, name: &str) -> bool {
    let mut found: bool = false;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                found |= matches!(inner, Expr::ScalarFunction(call) if call.func.name() == name);
                Ok(match found {
                    true => TreeNodeRecursion::Stop,
                    false => TreeNodeRecursion::Continue,
                })
            })
        });
        Ok(match found {
            true => TreeNodeRecursion::Stop,
            false => TreeNodeRecursion::Continue,
        })
    });
    found
}

/// Whether `plan`, analyzed, reads or answers a `timestamp with time zone` value, whose answer depends on the session's time zone: an expression anywhere in it, its subqueries included, of that type, or a column it answers. A column of a table it never reads does not count.
fn reads_zoned_time(plan: &LogicalPlan) -> bool {
    if plan
        .schema()
        .fields()
        .iter()
        .any(|field| zoned(field.data_type()))
    {
        return true;
    }
    let mut found: bool = false;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                found |= inner
                    .get_type(&schema)
                    .is_ok_and(|data_type: DataType| zoned(&data_type));
                Ok(match found {
                    true => TreeNodeRecursion::Stop,
                    false => TreeNodeRecursion::Continue,
                })
            })
        });
        Ok(match found {
            true => TreeNodeRecursion::Stop,
            false => TreeNodeRecursion::Continue,
        })
    });
    found
}

/// Whether `data_type` is a `timestamp with time zone`.
fn zoned(data_type: &DataType) -> bool {
    matches!(data_type, DataType::Timestamp(_, Some(_)))
}

/// Whether a call of `name` on `args` reads its operands' display scales, as `NumericScales` passes them to `numeric_div` and `avg`.
fn reads_display_scales(name: &str, args: &[Expr]) -> bool {
    (name == NUMERIC_DIVISION && args.len() == SCALED_DIVISION_ARGS)
        || (name == AVG && args.len() == SCALED_AVG_ARGS)
}

/// PostgreSQL's refusal of the first comparison anywhere in `plan`, its subqueries included, of an integer or `oid` column with a text literal that reads as no number, as DBeaver's `c.relnamespace = 'public'`: PostgreSQL reads the literal as input to the column's type and refuses it, where DataFusion would fail casting it. A literal PostgreSQL reads as an integer passes, for DataFusion to answer or report, and so does a column of another `reg` type, which reads names.
fn invalid_number(plan: &LogicalPlan) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                if let Expr::BinaryExpr(BinaryExpr { left, op, right }) = inner
                    && matches!(
                        op,
                        Operator::Eq
                            | Operator::NotEq
                            | Operator::Lt
                            | Operator::LtEq
                            | Operator::Gt
                            | Operator::GtEq
                    )
                    && found.is_none()
                {
                    found = invalid_input(left, right, &schema)
                        .or_else(|| invalid_input(right, left, &schema));
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(if found.is_some() {
            TreeNodeRecursion::Stop
        } else {
            TreeNodeRecursion::Continue
        })
    });
    found
}

/// PostgreSQL's message refusing `literal` as input to the type of `column`, when `column` reads an integer or `oid` of `schema` and `literal` is text that reads as no number.
fn invalid_input(column: &Expr, literal: &Expr, schema: &DFSchema) -> Option<String> {
    let (Expr::Column(_), Expr::Literal(value, _)) = (column, literal) else {
        return None;
    };
    let text: &str = value.try_as_str().flatten()?;
    if reads_as_integer(text) {
        return None;
    }
    let Ok((_, field)) = column.to_field(schema) else {
        return None;
    };
    let type_name: &str = match (field.metadata().get(PG_OID_ALIAS_KEY), field.data_type()) {
        (Some(alias), _) if alias == OID => OID,
        (None, DataType::Int16) => "smallint",
        (None, DataType::Int32) => "integer",
        (None, DataType::Int64) => "bigint",
        _ => return None,
    };
    Some(format!(
        "invalid input syntax for type {type_name}: \"{text}\""
    ))
}

/// Whether `text` reads as an integer DataFusion can cast: an optional sign and decimal digits, within whitespace. Its range is left for DataFusion to check. PostgreSQL 17 also reads hex, octal and binary integers and digits split by `_`, which DataFusion cannot cast, so those are refused as invalid input too.
fn reads_as_integer(text: &str) -> bool {
    let trimmed: &str = text.trim();
    let digits: &str = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    !digits.is_empty() && digits.bytes().all(|byte: u8| byte.is_ascii_digit())
}

/// The first argument of a `current_setting` call anywhere in `plan` that names its setting other than by a literal or a parameter, as by a column: dev reads a connection's settings into the plan before it runs (`with_session_settings`), so it cannot read one named only as the rows run.
fn unnamed_setting(plan: &LogicalPlan) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                if let Expr::ScalarFunction(ScalarFunction { func, args }) = inner
                    && func.name() == CURRENT_SETTING
                    && let Some(named) = args.first()
                    && !matches!(named, Expr::Literal(..) | Expr::Placeholder(_))
                    && found.is_none()
                {
                    found = Some(named.to_string());
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(if found.is_some() {
            TreeNodeRecursion::Stop
        } else {
            TreeNodeRecursion::Continue
        })
    });
    found
}

/// What the guard does with `statement` by its kind alone, and whether it was sent in a failed transaction, where no savepoint is kept to return to.
fn kind(statement: &Statement, failed_transaction: bool) -> Verdict {
    match statement {
        Statement::Rollback {
            savepoint: Some(_), ..
        } if failed_transaction => {
            Verdict::Refuse(FEATURE_NOT_SUPPORTED, FAILED_TRANSACTION.to_owned())
        }
        Statement::Savepoint { .. } => Verdict::Acknowledge("SAVEPOINT"),
        Statement::ReleaseSavepoint { .. } => Verdict::Acknowledge("RELEASE"),
        Statement::Rollback {
            savepoint: Some(_), ..
        } => Verdict::Acknowledge("ROLLBACK"),
        Statement::Query(_)
        | Statement::StartTransaction { .. }
        | Statement::Commit { .. }
        | Statement::Rollback { .. }
        | Statement::Declare { .. }
        | Statement::Fetch { .. }
        | Statement::Close { .. }
        | Statement::ShowVariable { .. }
        | Statement::ShowVariables { .. } => Verdict::Pass,
        Statement::Set(Set::SetTimeZone { local: false, .. }) => Verdict::Pass,
        Statement::Set(Set::SingleAssignment {
            scope: None,
            hivevar: false,
            variable,
            ..
        }) if CONNECTION_VARIABLES.contains(&variable.to_string().to_lowercase().as_str()) => {
            Verdict::Pass
        }
        Statement::Set(_) => Verdict::Acknowledge("SET"),
        Statement::Reset(ResetStatement {
            reset: Reset::ConfigurationParameter(name),
        }) => {
            let name: String = name.to_string().to_lowercase();
            if CONNECTION_VARIABLES.contains(&name.as_str()) {
                Verdict::Pass
            } else {
                Verdict::Acknowledge("RESET")
            }
        }
        _ => Verdict::Refuse(FEATURE_NOT_SUPPORTED, REFUSED_STATEMENT.to_owned()),
    }
}

/// The error a refused statement gets: SQLSTATE `code`, with `reason`.
fn refused(code: &str, reason: String) -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        code.to_owned(),
        reason,
    )))
}

#[async_trait]
impl QueryHook for StatementGuard {
    fn guards_datafusion(&self) -> bool {
        true
    }

    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let failed_transaction: bool = client.transaction_status() == TransactionStatus::Error;
        match verdict(
            statement,
            session_context,
            failed_transaction,
            client.metadata(),
        )
        .await
        {
            Verdict::Pass => None,
            Verdict::Acknowledge(tag) => Some(Ok(Response::Execution(Tag::new(tag)))),
            Verdict::Refuse(code, reason) => Some(Err(refused(code, reason))),
        }
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        let failed_transaction: bool = client.transaction_status() == TransactionStatus::Error;
        match verdict(
            statement,
            session_context,
            failed_transaction,
            client.metadata(),
        )
        .await
        {
            Verdict::Pass => None,
            Verdict::Acknowledge(_) => Some(Ok(LogicalPlan::EmptyRelation(EmptyRelation {
                produce_one_row: false,
                schema: Arc::new(DFSchema::empty()),
            }))),
            Verdict::Refuse(code, reason) => Some(Err(refused(code, reason))),
        }
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        _params: &ParamValues,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let failed_transaction: bool = client.transaction_status() == TransactionStatus::Error;
        match verdict(
            statement,
            session_context,
            failed_transaction,
            client.metadata(),
        )
        .await
        {
            Verdict::Pass => None,
            Verdict::Acknowledge(tag) => Some(Ok(Response::Execution(Tag::new(tag)))),
            Verdict::Refuse(code, reason) => Some(Err(refused(code, reason))),
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/dev/test_statement_guard.rs"]
mod tests;
