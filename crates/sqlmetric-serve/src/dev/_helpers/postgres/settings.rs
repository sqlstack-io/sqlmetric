//! `ServerSettings`: answers `SET` for the settings a connection keeps and `SHOW` for the settings drivers read, as PostgreSQL 17.12 would. Its handling of `SET`, and of `SHOW` beyond `SHOW_SETTINGS` and the time zone, is adapted from datafusion-postgres 0.19's settings hook.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{DataType, Field, Schema};
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{
    DFSchema, DataFusionError, ParamValues, Result as DataFusionResult, ScalarValue, ToDFSchema,
};
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{
    EmptyRelation, Expr as PlanExpr, LogicalPlan, LogicalPlanBuilder, lit,
};
use datafusion::prelude::{DataFrame, SessionContext};
use datafusion::sql::parser::Statement as DataFusionStatement;
use datafusion::sql::sqlparser::ast::{
    Expr, Function, Ident, Reset, ResetStatement, Select, SelectItem, Set, Statement,
    UnaryOperator, Value, ValueWithSpan, VisitMut, VisitorMut,
};
use pgwire::api::auth::DefaultServerParameterProvider;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::api::{ClientInfo, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::startup::ParameterStatus;
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::{SessionStatement, SettingWord};

use crate::dev::_helpers::postgres::engine::session_date;
use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::_helpers::postgres::numeric::refused;
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::_helpers::postgres::transactions::transaction_clock;
use crate::dev::constants::{
    AGE, CATALOGS_COLUMN, CATALOGS_SETTING, CURRENT_DATE, CURRENT_SETTING, DATESTYLE_SETTING,
    DEFAULT_VALUE, FEATURE_NOT_SUPPORTED, INTERVAL_STYLE_SETTING, ISO_DATE_STYLE, MICROS_PER_DAY,
    NOW, PARAMETER_SETTINGS, POSTGRES_EPOCH_MICROS, POSTGRES_INTERVAL_STYLE, SEARCH_PATH_SETTING,
    SHOW_SETTINGS, STARTUP_SETTING_PREFIX, STATEMENT_TIMEOUT_METADATA, STATEMENT_TIMEOUT_SETTING,
    STATEMENT_TIMEOUT_UNITS, STATEMENT_TIMESTAMP, TIME_ZONE, TIME_ZONE_COLUMN, TIME_ZONE_METADATA,
    TIME_ZONE_NAMES, TIME_ZONE_SETTING, TRANSACTION_TIMESTAMP, UNSUPPORTED_SHOW_COLUMN, UTC,
    UTC_ZONES,
};
use crate::dev::models::{Assignment, SetValue};

/// Answers `SET` and `SHOW`, `SHOW catalogs` with the catalogs of `context`.
pub(crate) struct ServerSettings {
    pub(crate) context: Arc<SessionContext>,
}

/// The column and value `statement` shows, when it shows a setting: each in `SHOW_SETTINGS`; the time zone, `zone`, the one the client set, else Etc/UTC, as the startup parameter says, where `SET TIME ZONE DEFAULT` and `LOCAL` mean Etc/UTC too; and the catalogs and the `statement_timeout`. Any other setting is the one the client set or pgwire's default, else an empty `unsupported_show_statement`.
fn shown(
    statement: &Statement,
    client: &(dyn ClientInfo + Send + Sync),
    session_context: &SessionContext,
) -> Option<(String, String)> {
    let names: Vec<String> = match statement {
        Statement::ShowCatalogs { .. } => vec![CATALOGS_SETTING.to_owned()],
        Statement::ShowVariable { variable } => variable
            .iter()
            .map(|part| part.value.to_lowercase())
            .collect(),
        _ => return None,
    };
    Some(shown_setting(&names, client, session_context))
}

/// The column and value `SHOW` answers for the setting named by `names`, its words in lower case, as `shown` describes.
fn shown_setting(
    names: &[String],
    client: &(dyn ClientInfo + Send + Sync),
    session_context: &SessionContext,
) -> (String, String) {
    let catalogs = || {
        (
            CATALOGS_COLUMN.to_owned(),
            session_context.catalog_names().join(", "),
        )
    };
    let asked: String = names.join(" ");
    if TIME_ZONE_NAMES.contains(&asked.as_str()) {
        return (TIME_ZONE_COLUMN.to_owned(), session_zone(client.metadata()));
    }
    if let Some((_, column, value)) = SHOW_SETTINGS.iter().find(|(name, _, _)| *name == asked) {
        return ((*column).to_owned(), (*value).to_owned());
    }
    if asked == CATALOGS_SETTING {
        return catalogs();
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
        return (asked, timeout);
    }
    let first: String = names.first().cloned().unwrap_or_default();
    match client
        .metadata()
        .get(&first)
        .cloned()
        .or_else(|| default_setting(&first))
    {
        Some(value) => (first, value),
        None => (UNSUPPORTED_SHOW_COLUMN.to_owned(), String::new()),
    }
}

/// The time zone a connection with `metadata` is in: the one it set, else Etc/UTC, as the startup parameter says, where `DEFAULT` and `LOCAL` mean Etc/UTC too.
fn session_zone(metadata: &HashMap<String, String>) -> String {
    metadata
        .get(TIME_ZONE_METADATA)
        .filter(|zone| !zone.eq_ignore_ascii_case("default") && !zone.eq_ignore_ascii_case("local"))
        .map_or_else(|| TIME_ZONE.to_owned(), String::clone)
}

/// What `current_setting(name)` answers on a connection with `metadata`, as the one registered on DataFusion answers it with `with_session_settings`: a setting of `SHOW_SETTINGS` by its name, the time zone, and a setting the connection keeps, the one it set, else pgwire's default; none for another name.
pub(crate) fn current_setting_value(
    name: &str,
    metadata: &HashMap<String, String>,
) -> Option<String> {
    let name: String = name.to_ascii_lowercase();
    if let Some((_, _, value)) = SHOW_SETTINGS
        .iter()
        .find(|(_, setting, _)| *setting == name)
    {
        return Some((*value).to_owned());
    }
    if name == TIME_ZONE_METADATA {
        return Some(session_zone(metadata));
    }
    let default: String = default_setting(&name)?;
    Some(metadata.get(&name).cloned().unwrap_or(default))
}

/// `statement` with the first unnamed select-list column calling `current_setting` in each select named `current_setting`, as PostgreSQL names it, when no column there has that name yet; DataFusion refuses two columns of one name, so any later one keeps DataFusion's. The call itself is answered when the statement runs (`with_session_settings`).
pub(crate) fn with_setting_columns_named(mut statement: Statement) -> Statement {
    let _ = VisitMut::visit(&mut statement, &mut SettingColumns);
    statement
}

/// Names the first unnamed column calling `current_setting` in each select.
struct SettingColumns;

impl VisitorMut for SettingColumns {
    type Break = ();

    fn pre_visit_select(&mut self, select: &mut Select) -> ControlFlow<Self::Break> {
        let named: bool = select.projection.iter().any(|item: &SelectItem| {
            matches!(item, SelectItem::ExprWithAlias { alias, .. } if match alias.quote_style {
                None => alias.value.eq_ignore_ascii_case(CURRENT_SETTING),
                Some(_) => alias.value == CURRENT_SETTING,
            })
        });
        if named {
            return ControlFlow::Continue(());
        }
        let first: Option<&mut SelectItem> = select.projection.iter_mut().find(|item| {
            matches!(item, SelectItem::UnnamedExpr(expression) if calls_current_setting(expression))
        });
        if let Some(item) = first
            && let SelectItem::UnnamedExpr(expression) = item
        {
            *item = SelectItem::ExprWithAlias {
                expr: expression.clone(),
                alias: Ident::new(CURRENT_SETTING),
            };
        }
        ControlFlow::Continue(())
    }
}

/// Whether `expression` calls `current_setting`.
fn calls_current_setting(expression: &Expr) -> bool {
    let Expr::Function(Function { name, .. }) = expression else {
        return false;
    };
    name.0
        .last()
        .and_then(|part| part.as_ident())
        .is_some_and(|called: &Ident| called.value.eq_ignore_ascii_case(CURRENT_SETTING))
}

/// The value of `expression` when it reads the connection's transaction clock: `now()`, `current_timestamp` and `transaction_timestamp()` the start of its transaction, `statement_timestamp()` the arrival of its message, and `current_date` the date of its transaction's start in the session's time zone, refused in a zone the engine does not read.
fn clock_value(
    expression: &PlanExpr,
    settings: &HashMap<String, String>,
) -> DataFusionResult<Option<ScalarValue>> {
    let PlanExpr::ScalarFunction(ScalarFunction { func, args }) = expression else {
        return Ok(None);
    };
    let (transaction, statement) = transaction_clock(settings);
    if !args.is_empty() {
        return Ok(None);
    }
    let instant = |micros: i64| {
        ScalarValue::TimestampMicrosecond(Some(micros + POSTGRES_EPOCH_MICROS), Some(UTC.into()))
    };
    Ok(match func.name() {
        NOW | TRANSACTION_TIMESTAMP => Some(instant(transaction)),
        STATEMENT_TIMESTAMP => Some(instant(statement)),
        CURRENT_DATE => match session_date(settings, transaction) {
            Some(days) => Some(ScalarValue::Date32(Some(days))),
            None => return Err(zone_refusal(settings)),
        },
        _ => None,
    })
}

/// The refusal of a statement reading today's date in a time zone the engine does not read.
fn zone_refusal(settings: &HashMap<String, String>) -> DataFusionError {
    refused(
        FEATURE_NOT_SUPPORTED,
        format!(
            "sqlmetric dev cannot read the date in this session's TimeZone, {}; this statement is refused",
            session_setting(settings, TIME_ZONE_METADATA).unwrap_or(TIME_ZONE)
        ),
    )
}

/// `age(x)`, which counts from today's midnight, as `age(today, x)`, today being the date of the connection's transaction start in its time zone (`clock_value`); none for any other expression.
fn age_from_today(
    expression: &PlanExpr,
    settings: &HashMap<String, String>,
) -> DataFusionResult<Option<PlanExpr>> {
    let PlanExpr::ScalarFunction(ScalarFunction { func, args }) = expression else {
        return Ok(None);
    };
    let [only] = args.as_slice() else {
        return Ok(None);
    };
    if func.name() != AGE {
        return Ok(None);
    }
    let (transaction, _) = transaction_clock(settings);
    let days: i32 = session_date(settings, transaction).ok_or_else(|| zone_refusal(settings))?;
    let midnight: ScalarValue =
        ScalarValue::TimestampMicrosecond(Some(i64::from(days) * MICROS_PER_DAY), None);
    Ok(Some(PlanExpr::ScalarFunction(ScalarFunction {
        func: Arc::clone(func),
        args: vec![lit(midnight), only.clone()],
    })))
}

/// `plan`, about to run on a connection with `settings`, with each `current_setting('name' [, missing_ok])` of a setting the connection keeps answered with its value as it stands now, the one the connection set, else pgwire's default, as `SHOW` answers it: a `SET` earlier in the same message, or between a prepared statement's runs, applies. The functions reading the connection's transaction clock answer its times (`clock_value`). Each expression keeps its name.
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
                    if let Some(value) = clock_value(&expression, settings)? {
                        return Ok(Transformed::yes(lit(value)));
                    }
                    if let Some(aged) = age_from_today(&expression, settings)? {
                        return Ok(Transformed::yes(aged));
                    }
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
    let fields: Arc<Vec<FieldInfo>> = Arc::new(shown_fields(column));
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

/// What `statement`, a `SET` or `RESET` only the fallback's parser read, does to the connection (`set_assignment`, `reset_assignment`); `SET TIME ZONE` keeps its value as written, and any other `SET` is answered without effect.
fn assignment(statement: &Statement) -> Option<Result<Assignment, String>> {
    match statement {
        Statement::Set(Set::SingleAssignment {
            scope: None,
            hivevar: false,
            variable,
            values,
        }) => {
            let name: String = variable.to_string().to_lowercase();
            let value: SetValue = set_value(values, name == SEARCH_PATH_SETTING);
            Some(set_assignment(&name, value, &statement.to_string()))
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
            Some(Ok(zone_assignment(zone)))
        }
        Statement::Reset(ResetStatement {
            reset: Reset::ConfigurationParameter(name),
        }) => Some(Ok(reset_assignment(&name.to_string().to_lowercase()))),
        Statement::Set(_) => Some(Ok(Assignment::default())),
        _ => None,
    }
}

/// What a `SET` of the setting `name`, in lower case, to `value`, in the statement `written`, does to the connection: a `statement_timeout`, a setting of `PARAMETER_SETTINGS` or the time zone is kept for it, or cleared by `DEFAULT`, and the last two reported back to the client as PostgreSQL reports them; a `SET` of any other setting is answered without effect, as DataFusion takes none of them. A kept setting's value in a form dev does not read is refused, with why, rather than answered without effect.
fn set_assignment(name: &str, value: SetValue, written: &str) -> Result<Assignment, String> {
    let unreadable = || {
        format!(
            "sqlmetric dev cannot read the value given to {name} in {written}; this statement is refused"
        )
    };
    if name == STATEMENT_TIMEOUT_SETTING {
        let milliseconds: Option<u64> = match value {
            SetValue::Text(text) => timeout_milliseconds(&text),
            SetValue::Default | SetValue::Unreadable => None,
        };
        return Ok(Assignment {
            kept: Some((
                STATEMENT_TIMEOUT_METADATA.to_owned(),
                milliseconds.map(|milliseconds| milliseconds.to_string()),
            )),
            reported: None,
        });
    }
    if name == TIME_ZONE_SETTING {
        return match value {
            SetValue::Default => Ok(zone_reset()),
            SetValue::Text(zone) => Ok(zone_assignment(zone)),
            SetValue::Unreadable => Err(unreadable()),
        };
    }
    let Some(reported) = reported_name(name) else {
        return Ok(Assignment::default());
    };
    match value {
        SetValue::Default => Ok(reset(name.to_owned(), reported)),
        SetValue::Text(value) => {
            let value: String = if name == DATESTYLE_SETTING {
                value.to_uppercase()
            } else {
                value
            };
            Ok(Assignment {
                kept: Some((name.to_owned(), Some(value.clone()))),
                reported: Some((reported.to_owned(), value)),
            })
        }
        SetValue::Unreadable => Err(unreadable()),
    }
}

/// What a `RESET` of the setting `name`, in lower case, does to the connection: a setting `set_assignment` keeps is cleared, and reported back as its default; any other is answered without effect.
fn reset_assignment(name: &str) -> Assignment {
    if name == STATEMENT_TIMEOUT_SETTING {
        Assignment {
            kept: Some((STATEMENT_TIMEOUT_METADATA.to_owned(), None)),
            reported: None,
        }
    } else if name == TIME_ZONE_SETTING {
        zone_reset()
    } else {
        match reported_name(name) {
            Some(reported) => reset(name.to_owned(), reported),
            None => Assignment::default(),
        }
    }
}

/// The value `words`, a `SET`'s list as SQLBabel reads it, give the setting `name`, as PostgreSQL 17 shows it: `DEFAULT` for none, else each word's text joined by `, `, each string of a list setting that quotes its names, as `search_path` does, as `quote_identifier` writes it.
fn word_value(name: &str, words: Option<&[SettingWord]>) -> SetValue {
    let Some(words) = words else {
        return SetValue::Default;
    };
    let quotes_names: bool = name == SEARCH_PATH_SETTING;
    let texts: Vec<String> = words
        .iter()
        .map(|word: &SettingWord| match word {
            SettingWord::Text(text) if quotes_names => quote_identifier(text),
            SettingWord::Text(text) | SettingWord::Number(text) => text.clone(),
        })
        .collect();
    SetValue::Text(texts.join(", "))
}

/// The time zone `zone` kept for the connection and reported back as its `TimeZone`, by `SET TIME ZONE` or `SET timezone`.
fn zone_assignment(zone: String) -> Assignment {
    Assignment {
        kept: Some((TIME_ZONE_METADATA.to_owned(), Some(zone.clone()))),
        reported: Some((TIME_ZONE_COLUMN.to_owned(), zone)),
    }
}

/// The time zone cleared by `RESET` or `DEFAULT`, reported back as the default.
fn zone_reset() -> Assignment {
    Assignment {
        kept: Some((TIME_ZONE_METADATA.to_owned(), None)),
        reported: Some((TIME_ZONE_COLUMN.to_owned(), TIME_ZONE.to_owned())),
    }
}

/// The session's `setting`, a lowercase name, as set by `SET` or else sent on connecting, without its quotes.
pub(crate) fn session_setting<'a>(
    metadata: &'a HashMap<String, String>,
    setting: &str,
) -> Option<&'a str> {
    let value: &String = metadata.get(setting).or_else(|| {
        metadata
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(setting))
            .map(|(_, value)| value)
    })?;
    Some(value.trim_matches('\'').trim_matches('"'))
}

/// The session's `TimeZone` when it names a zone other than UTC, the only one dev answers `timestamp with time zone` values in.
pub(crate) fn non_utc_zone(metadata: &HashMap<String, String>) -> Option<String> {
    let zone: &str = session_setting(metadata, TIME_ZONE_METADATA)?;
    (!UTC_ZONES.contains(&zone.to_ascii_lowercase().as_str())).then(|| zone.to_owned())
}

/// The session's `DateStyle` or `IntervalStyle` when it is not the ISO or `postgres` style, the only ones dev writes a `timestamp`, `time` or `interval` cast to text in.
pub(crate) fn non_iso_text_style(metadata: &HashMap<String, String>) -> Option<String> {
    let date: Option<&str> = session_setting(metadata, DATESTYLE_SETTING)
        .filter(|style| !style.to_ascii_uppercase().starts_with(ISO_DATE_STYLE));
    let interval: Option<&str> = session_setting(metadata, INTERVAL_STYLE_SETTING)
        .filter(|style| !style.eq_ignore_ascii_case(POSTGRES_INTERVAL_STYLE));
    date.map(|style| format!("DateStyle is {style}"))
        .or_else(|| interval.map(|style| format!("IntervalStyle is {style}")))
}

/// `assignment` with a setting it clears restored instead to the value the client gave it on connecting, kept apart under `STARTUP_SETTING_PREFIX` (`DevStartup`), as PostgreSQL's `RESET` restores a session's default, and reported back with that value.
fn restored(assignment: Assignment, metadata: &HashMap<String, String>) -> Assignment {
    let Some((key, None)) = &assignment.kept else {
        return assignment;
    };
    let Some(startup) = metadata.get(&format!("{STARTUP_SETTING_PREFIX}{key}")) else {
        return assignment;
    };
    Assignment {
        kept: Some((key.clone(), Some(startup.clone()))),
        reported: assignment.reported.map(|(name, _)| (name, startup.clone())),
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

/// The value `values`, a `SET`'s, give a setting, as PostgreSQL 17 shows it: `DEFAULT`, or each value's text, joined by `, `: a string unquoted, a number, negative or not, a boolean, and an identifier in lower case unless quoted; for a list setting that quotes its names, as `search_path` does, each string, boolean and identifier as `quote_identifier` writes it, so `'MySchema'` and `"$user"` are both shown quoted.
fn set_value(values: &[Expr], quotes_names: bool) -> SetValue {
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
                value: Value::SingleQuotedString(text),
                ..
            }) if quotes_names => Some(quote_identifier(text)),
            Expr::Value(ValueWithSpan {
                value: Value::SingleQuotedString(text) | Value::Number(text, _),
                ..
            }) => Some(text.clone()),
            Expr::Value(ValueWithSpan {
                value: Value::Boolean(flag),
                ..
            }) if quotes_names => Some(quote_identifier(&flag.to_string())),
            Expr::Value(ValueWithSpan {
                value: Value::Boolean(flag),
                ..
            }) => Some(flag.to_string()),
            Expr::Identifier(word) => {
                let name: String = match word.quote_style {
                    None => word.value.to_lowercase(),
                    Some(_) => word.value.clone(),
                };
                Some(if quotes_names {
                    quote_identifier(&name)
                } else {
                    name
                })
            }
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

/// The answer to a `SET` or `RESET`, tagged `tag`, that does `assignment` to `client`'s connection, or refuses it with why: the setting kept or cleared, restored to its value on connecting where cleared (`restored`), and reported back to the client when PostgreSQL reports it.
async fn applied(
    assignment: Result<Assignment, String>,
    tag: &str,
    client: &mut dyn HookClient,
) -> PgWireResult<Response> {
    let Assignment { kept, reported } = match assignment {
        Ok(assignment) => restored(assignment, client.metadata()),
        Err(reason) => {
            return Err(PgWireError::UserError(Box::new(ErrorInfo::new(
                "ERROR".to_owned(),
                FEATURE_NOT_SUPPORTED.to_owned(),
                reason,
            ))));
        }
    };
    match kept {
        Some((key, Some(value))) => client.metadata_mut().insert(key, value),
        Some((key, None)) => client.metadata_mut().remove(&key),
        None => None,
    };
    if let Some((name, value)) = reported {
        client
            .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                name, value,
            )))
            .await?;
    }
    Ok(Response::Execution(Tag::new(tag)))
}

/// The one text column, `column`, a `SHOW` answers, as the client is told of it before it runs.
pub(crate) fn shown_fields(column: String) -> Vec<FieldInfo> {
    vec![FieldInfo::new(
        column,
        None,
        None,
        Type::TEXT,
        FieldFormat::Text,
    )]
}

/// The column `SHOW` of the setting `name`, in lower case, answers under, for a connection `client`, as `shown` names it.
pub(crate) fn shown_column(
    name: &str,
    client: &(dyn ClientInfo + Send + Sync),
    session_context: &SessionContext,
) -> String {
    shown_setting(&[name.to_owned()], client, session_context).0
}

#[async_trait]
impl QueryHook for ServerSettings {
    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        sql: &str,
        _params: Option<&ParamValues>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        Some(match statement {
            SessionStatement::Show { name } => answer(shown_setting(
                std::slice::from_ref(name),
                &*client,
                &self.context,
            )),
            SessionStatement::Set { name, value } => {
                let value: SetValue = word_value(name, value.as_deref());
                applied(set_assignment(name, value, sql), "SET", client).await
            }
            SessionStatement::Reset { name } => {
                applied(Ok(reset_assignment(name)), "RESET", client).await
            }
            _ => return None,
        })
    }

    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        if let Some(shown) = shown(statement, &*client, session_context) {
            return Some(answer(shown));
        }
        let assignment: Result<Assignment, String> = assignment(statement)?;
        let tag: &str = if matches!(statement, Statement::Reset(_)) {
            "RESET"
        } else {
            "SET"
        };
        Some(applied(assignment, tag, client).await)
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
