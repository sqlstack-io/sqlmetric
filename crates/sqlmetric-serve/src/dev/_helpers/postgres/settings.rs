//! `ServerSettings`: answers `SET` for the settings a connection keeps and `SHOW` for the settings drivers read, as PostgreSQL 17.12 would. Its handling of `SET`, and of `SHOW` beyond `SHOW_SETTINGS` and the time zone, is adapted from datafusion-postgres 0.19's settings hook.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{DataType, Field, Schema};
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, ParamValues, Result as DataFusionResult, ToDFSchema};
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{
    EmptyRelation, Expr as PlanExpr, LogicalPlan, LogicalPlanBuilder, lit,
};
use datafusion::prelude::{DataFrame, SessionContext};
use datafusion::sql::parser::Statement as DataFusionStatement;
use datafusion::sql::sqlparser::ast::{
    Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments, Ident, Reset, ResetStatement,
    Select, SelectItem, Set, Statement, UnaryOperator, Value, ValueWithSpan, VisitMut, VisitorMut,
};
use pgwire::api::auth::DefaultServerParameterProvider;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::api::{ClientInfo, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::startup::ParameterStatus;
use pgwire::types::format::FormatOptions;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::constants::{
    CATALOGS_COLUMN, CATALOGS_SETTING, CURRENT_SETTING, DEFAULT_VALUE, FEATURE_NOT_SUPPORTED,
    PARAMETER_SETTINGS, SHOW_SETTINGS, STATEMENT_TIMEOUT_METADATA, STATEMENT_TIMEOUT_SETTING,
    STATEMENT_TIMEOUT_UNITS, TIME_ZONE, TIME_ZONE_COLUMN, TIME_ZONE_METADATA, TIME_ZONE_NAMES,
    TIME_ZONE_SETTING, UNSUPPORTED_SHOW_COLUMN,
};
use crate::dev::models::{Assignment, SetValue};

/// Answers `SET` and `SHOW`.
#[derive(Debug)]
pub(crate) struct ServerSettings;

/// The column and value `statement` shows, when it shows a setting: each in `SHOW_SETTINGS`; the time zone, `zone`, the one the client set, else Etc/UTC, as the startup parameter says, where `SET TIME ZONE DEFAULT` and `LOCAL` mean Etc/UTC too; and the catalogs and the `statement_timeout`. Any other setting is the one the client set or pgwire's default, else an empty `unsupported_show_statement`.
fn shown(
    statement: &Statement,
    client: &(dyn ClientInfo + Send + Sync),
    session_context: &SessionContext,
) -> Option<(String, String)> {
    let catalogs = || {
        (
            CATALOGS_COLUMN.to_owned(),
            session_context.catalog_names().join(", "),
        )
    };
    let variable = match statement {
        Statement::ShowCatalogs { .. } => return Some(catalogs()),
        Statement::ShowVariable { variable } => variable,
        _ => return None,
    };
    let names: Vec<String> = variable
        .iter()
        .map(|part| part.value.to_lowercase())
        .collect();
    let asked: String = names.join(" ");
    if TIME_ZONE_NAMES.contains(&asked.as_str()) {
        let zone: String = client
            .metadata()
            .get(TIME_ZONE_METADATA)
            .filter(|zone| {
                !zone.eq_ignore_ascii_case("default") && !zone.eq_ignore_ascii_case("local")
            })
            .map_or_else(|| TIME_ZONE.to_owned(), String::clone);
        return Some((TIME_ZONE_COLUMN.to_owned(), zone));
    }
    if let Some((_, column, value)) = SHOW_SETTINGS.iter().find(|(name, _, _)| *name == asked) {
        return Some(((*column).to_owned(), (*value).to_owned()));
    }
    if asked == CATALOGS_SETTING {
        return Some(catalogs());
    }
    if asked == STATEMENT_TIMEOUT_SETTING {
        let timeout: String = match client
            .metadata()
            .get(STATEMENT_TIMEOUT_METADATA)
            .map(|milliseconds| milliseconds.parse::<u64>())
        {
            Some(Ok(milliseconds)) => format!("{milliseconds}ms"),
            _ => "0".to_owned(),
        };
        return Some((asked, timeout));
    }
    let first: String = names.into_iter().next().unwrap_or_default();
    match client
        .metadata()
        .get(&first)
        .cloned()
        .or_else(|| default_setting(&first))
    {
        Some(value) => Some((first, value)),
        None => Some((UNSUPPORTED_SHOW_COLUMN.to_owned(), String::new())),
    }
}

/// `statement` with each unnamed select-list column calling `current_setting` of a setting a connection keeps named `current_setting`, as PostgreSQL names it; the call itself is answered when the statement runs (`with_session_settings`).
pub(crate) fn with_setting_columns_named(mut statement: Statement) -> Statement {
    let _ = VisitMut::visit(&mut statement, &mut SettingColumns);
    statement
}

/// Names each unnamed column calling `current_setting` of a setting a connection keeps.
struct SettingColumns;

impl VisitorMut for SettingColumns {
    type Break = ();

    fn pre_visit_select(&mut self, select: &mut Select) -> ControlFlow<Self::Break> {
        for item in &mut select.projection {
            if let SelectItem::UnnamedExpr(expression) = item
                && reads_session_setting(expression)
            {
                *item = SelectItem::ExprWithAlias {
                    expr: expression.clone(),
                    alias: Ident::new(CURRENT_SETTING),
                };
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether `expression` is `current_setting('name' [, missing_ok])` of a setting a connection keeps.
fn reads_session_setting(expression: &Expr) -> bool {
    let Expr::Function(Function {
        name,
        args: FunctionArguments::List(list),
        ..
    }) = expression
    else {
        return false;
    };
    let called: bool = name
        .0
        .last()
        .and_then(|part| part.as_ident())
        .is_some_and(|called: &Ident| called.value.eq_ignore_ascii_case(CURRENT_SETTING));
    let named: Option<&String> = match list.args.first() {
        Some(FunctionArg::Unnamed(FunctionArgExpr::Expr(Expr::Value(ValueWithSpan {
            value: Value::SingleQuotedString(setting),
            ..
        })))) => Some(setting),
        _ => None,
    };
    called
        && (1..=2).contains(&list.args.len())
        && named.is_some_and(|setting: &String| {
            default_setting(&setting.to_ascii_lowercase()).is_some()
        })
}

/// `plan`, about to run on a connection with `settings`, with each `current_setting('name' [, missing_ok])` of a setting the connection keeps answered with its value as it stands now, the one the connection set, else pgwire's default, as `SHOW` answers it: a `SET` earlier in the same message, or between a prepared statement's runs, applies. Each expression keeps its name.
pub(crate) fn with_session_settings(
    plan: LogicalPlan,
    settings: &HashMap<String, String>,
) -> DataFusionResult<LogicalPlan> {
    plan.transform_up_with_subqueries(|plan: LogicalPlan| {
        let names: NamePreserver = NamePreserver::new(&plan);
        plan.map_expressions(|expression: PlanExpr| {
            let name = names.save(&expression);
            let rewritten: Transformed<PlanExpr> =
                expression.transform_up(|expression: PlanExpr| {
                    Ok(match session_value(&expression, settings) {
                        Some(value) => Transformed::yes(lit(value)),
                        None => Transformed::no(expression),
                    })
                })?;
            Ok(rewritten.update_data(|expression: PlanExpr| name.restore(expression)))
        })
    })
    .data()
}

/// The rows of `statement`, planned in `context` and run with `settings` as they stand now (`with_session_settings`).
pub(crate) async fn run_with_settings(
    context: &SessionContext,
    statement: &Statement,
    settings: &HashMap<String, String>,
) -> DataFusionResult<DataFrame> {
    let plan: LogicalPlan = context
        .state()
        .statement_to_plan(DataFusionStatement::Statement(Box::new(statement.clone())))
        .await?;
    context
        .execute_logical_plan(with_session_settings(plan, settings)?)
        .await
}

/// The value `expression` reads, when it calls `current_setting` with the literal name of a setting a connection keeps: the one `settings` holds, else pgwire's default.
fn session_value(expression: &PlanExpr, settings: &HashMap<String, String>) -> Option<String> {
    let PlanExpr::ScalarFunction(ScalarFunction { func, args }) = expression else {
        return None;
    };
    if func.name() != CURRENT_SETTING || !(1..=2).contains(&args.len()) {
        return None;
    }
    let Some(PlanExpr::Literal(value, _)) = args.first() else {
        return None;
    };
    let setting: String = value.try_as_str().flatten()?.to_ascii_lowercase();
    let default: String = default_setting(&setting)?;
    Some(settings.get(&setting).cloned().unwrap_or(default))
}

/// pgwire's default for the setting `name`, of those a connection may set.
fn default_setting(name: &str) -> Option<String> {
    let format: FormatOptions = FormatOptions::default();
    let server: DefaultServerParameterProvider = DefaultServerParameterProvider::default();
    match name {
        "bytea_output" => Some(format.bytea_output),
        "datestyle" => Some(format.date_style),
        "intervalstyle" => Some(format.interval_style),
        "extra_float_digits" => Some(format.extra_float_digits.to_string()),
        "application_name" => Some(server.application_name.unwrap_or_default()),
        "search_path" => Some(server.search_path),
        _ => None,
    }
}

/// One text row holding `value` under `column`.
fn answer((column, value): (String, String)) -> PgWireResult<Response> {
    let fields: Arc<Vec<FieldInfo>> = Arc::new(vec![FieldInfo::new(
        column,
        None,
        None,
        Type::VARCHAR,
        FieldFormat::Text,
    )]);
    let mut encoder: DataRowEncoder = DataRowEncoder::new(Arc::clone(&fields));
    encoder.encode_field(&Some(value))?;
    let row = encoder.take_row();
    Ok(Response::Query(QueryResponse::new(
        fields,
        Box::pin(futures::stream::iter([Ok(row)])),
    )))
}

/// The milliseconds `text`, a `statement_timeout` as a client sets it, says: a number, of milliseconds unless it ends in one of `STATEMENT_TIMEOUT_UNITS`; none for 0, which turns it off, and for a value that is no number.
fn timeout_milliseconds(text: &str) -> Option<u64> {
    let mut number: &str = text;
    let mut scale: u64 = 1;
    for (suffix, milliseconds) in STATEMENT_TIMEOUT_UNITS {
        if let Some(count) = text.strip_suffix(suffix) {
            (number, scale) = (count, milliseconds);
            break;
        }
    }
    match number.parse::<u64>() {
        Ok(0) | Err(_) => None,
        Ok(count) => Some(count.saturating_mul(scale)),
    }
}

/// What `statement`, a `SET` or `RESET`, does to the connection: a `statement_timeout`, a setting of `PARAMETER_SETTINGS` or the time zone is kept for it, or cleared by `DEFAULT` or `RESET`, and the last two reported back to the client as PostgreSQL reports them; any other `SET` is answered without effect, as DataFusion takes none of them. A kept setting's value in a form dev does not read is refused, with why, rather than answered without effect.
fn assignment(statement: &Statement) -> Option<Result<Assignment, String>> {
    match statement {
        Statement::Set(Set::SingleAssignment {
            scope: None,
            hivevar: false,
            variable,
            values,
        }) => {
            let name: String = variable.to_string().to_lowercase();
            if name == STATEMENT_TIMEOUT_SETTING {
                let value: String = values.first().map(ToString::to_string).unwrap_or_default();
                return Some(Ok(Assignment {
                    kept: Some((
                        STATEMENT_TIMEOUT_METADATA.to_owned(),
                        timeout_milliseconds(value.trim_matches('"').trim_matches('\''))
                            .map(|milliseconds| milliseconds.to_string()),
                    )),
                    reported: None,
                }));
            }
            let Some(reported) = reported_name(&name) else {
                return Some(Ok(Assignment::default()));
            };
            Some(match set_value(values) {
                SetValue::Default => Ok(reset(name, reported)),
                SetValue::Text(value) => Ok(Assignment {
                    kept: Some((name, Some(value.clone()))),
                    reported: Some((reported.to_owned(), value)),
                }),
                SetValue::Unreadable => Err(format!(
                    "sqlmetric dev cannot read the value given to {name} in {statement}; this statement is refused"
                )),
            })
        }
        Statement::Set(Set::SetTimeZone {
            local: false,
            value,
        }) => {
            let zone: String = value
                .to_string()
                .trim_matches('"')
                .trim_matches('\'')
                .to_owned();
            Some(Ok(Assignment {
                kept: Some((TIME_ZONE_METADATA.to_owned(), Some(zone.clone()))),
                reported: Some((TIME_ZONE_COLUMN.to_owned(), zone)),
            }))
        }
        Statement::Reset(ResetStatement {
            reset: Reset::ConfigurationParameter(name),
        }) => {
            let name: String = name.to_string().to_lowercase();
            Some(Ok(if name == STATEMENT_TIMEOUT_SETTING {
                Assignment {
                    kept: Some((STATEMENT_TIMEOUT_METADATA.to_owned(), None)),
                    reported: None,
                }
            } else if name == TIME_ZONE_SETTING {
                Assignment {
                    kept: Some((TIME_ZONE_METADATA.to_owned(), None)),
                    reported: Some((TIME_ZONE_COLUMN.to_owned(), TIME_ZONE.to_owned())),
                }
            } else {
                match reported_name(&name) {
                    Some(reported) => reset(name, reported),
                    None => Assignment::default(),
                }
            }))
        }
        Statement::Set(_) => Some(Ok(Assignment::default())),
        _ => None,
    }
}

/// The name PostgreSQL reports the setting `name` of `PARAMETER_SETTINGS` back to the client by.
fn reported_name(name: &str) -> Option<&'static str> {
    PARAMETER_SETTINGS
        .iter()
        .find(|(setting, _)| *setting == name)
        .map(|(_, reported)| *reported)
}

/// The setting `name` cleared, reported back by `reported` as its default.
fn reset(name: String, reported: &str) -> Assignment {
    let default: String = default_setting(&name).unwrap_or_default();
    Assignment {
        kept: Some((name, None)),
        reported: Some((reported.to_owned(), default)),
    }
}

/// The value `values`, a `SET`'s, give a setting, as PostgreSQL 17 shows it: `DEFAULT`, or each value's text, a string unquoted, a number, negative or not, and an identifier as written, joined by `, `.
fn set_value(values: &[Expr]) -> SetValue {
    if let [Expr::Identifier(word)] = values
        && word.quote_style.is_none()
        && word.value.eq_ignore_ascii_case(DEFAULT_VALUE)
    {
        return SetValue::Default;
    }
    let mut texts: Vec<String> = Vec::with_capacity(values.len());
    for value in values {
        let text: Option<String> = match value {
            Expr::Value(ValueWithSpan {
                value: Value::SingleQuotedString(text) | Value::Number(text, _),
                ..
            }) => Some(text.clone()),
            Expr::Identifier(word) => Some(word.to_string()),
            Expr::UnaryOp {
                op: UnaryOperator::Minus,
                expr,
            } => match expr.as_ref() {
                Expr::Value(ValueWithSpan {
                    value: Value::Number(number, _),
                    ..
                }) => Some(format!("-{number}")),
                _ => None,
            },
            _ => None,
        };
        let Some(text) = text else {
            return SetValue::Unreadable;
        };
        texts.push(text);
    }
    if texts.is_empty() {
        return SetValue::Unreadable;
    }
    SetValue::Text(texts.join(", "))
}

/// A plan of one row of `schema`'s columns, which a prepared `SET` or `SHOW` is described by.
fn one_row(schema: Schema) -> PgWireResult<LogicalPlan> {
    let schema: DFSchema = Arc::new(schema)
        .to_dfschema()
        .map_err(|error| PgWireError::ApiError(Box::new(error)))?;
    Ok(LogicalPlan::EmptyRelation(EmptyRelation {
        produce_one_row: true,
        schema: Arc::new(schema),
    }))
}

#[async_trait]
impl QueryHook for ServerSettings {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        if let Some(shown) = shown(statement, &*client, session_context) {
            return Some(answer(shown));
        }
        let Assignment { kept, reported } = match assignment(statement)? {
            Ok(assignment) => assignment,
            Err(reason) => {
                return Some(Err(PgWireError::UserError(Box::new(ErrorInfo::new(
                    "ERROR".to_owned(),
                    FEATURE_NOT_SUPPORTED.to_owned(),
                    reason,
                )))));
            }
        };
        match kept {
            Some((key, Some(value))) => client.metadata_mut().insert(key, value),
            Some((key, None)) => client.metadata_mut().remove(&key),
            None => None,
        };
        if let Some((name, value)) = reported
            && let Err(error) = client
                .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                    name, value,
                )))
                .await
        {
            return Some(Err(error));
        }
        let tag: &str = if matches!(statement, Statement::Reset(_)) {
            "RESET"
        } else {
            "SET"
        };
        Some(Ok(Response::Execution(Tag::new(tag))))
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        if let Some((column, value)) = shown(statement, client, session_context) {
            return Some(
                LogicalPlanBuilder::empty(true)
                    .project(vec![lit(value).alias(column)])
                    .and_then(LogicalPlanBuilder::build)
                    .map_err(|error| PgWireError::ApiError(Box::new(error))),
            );
        }
        match statement {
            Statement::Set(_) | Statement::Reset(_) => Some(one_row(Schema::empty())),
            Statement::ShowStatus { .. } => Some(one_row(Schema::new(vec![Field::new(
                "show",
                DataType::Utf8,
                false,
            )]))),
            _ => None,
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
        self.handle_simple_query(statement, session_context, client)
            .await
    }
}
