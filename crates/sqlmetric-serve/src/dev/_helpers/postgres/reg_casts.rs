//! `with_reg_casts`: a statement's casts of a name to a reg type answered as PostgreSQL answers them, with the oid it names, since DataFusion has no reg types. Adapted from datafusion-pg-catalog 0.19's `RewriteRegCastToSubquery`.

use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::{
    BinaryOperator, CastKind, DataType, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArguments, GroupByExpr, Ident, ObjectNamePart, OrderByKind, Query, SelectItem, SetExpr,
    Statement, Value, ValueWithSpan, Visit, VisitMut, Visitor, VisitorMut, visit_expressions,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::{Parser, ParserError};

use crate::dev::constants::{
    FORMAT, FORMAT_REG_ARGUMENT, NO_FUNCTION, OID, OID_ALIASES, OID_CAST_TYPES, PG_CATALOG,
    PG_TYPEOF, REG_CAST_LOOKUPS, REGCLASS, REGCLASS_LOOKUP_COLUMN_PREFIXES, REGPROC, REGTYPE,
    REGTYPE_LOOKUP, TEXT_FUNCTIONS,
};

/// The reg types the fallback holds as oids and writes as numbers where PostgreSQL 17 writes the name each names; `regproc` and `regprocedure` aside, which `regproc_refusal` and `passed_regproc` refuse.
const REG_VALUE_TYPES: [&str; 9] = [
    "regclass",
    "regtype",
    "regnamespace",
    "regoper",
    "regoperator",
    "regrole",
    "regconfig",
    "regdictionary",
    "regcollation",
];

/// The functions answering a reg type the fallback holds as an oid, as `to_regtype` answers a `regtype`.
const REG_VALUE_FUNCTIONS: [&str; 1] = ["to_regtype"];

/// The functions reading a reg type as the oid it is, besides the `pg_` and `has_` ones but `pg_typeof`: `format_type` and the description lookups.
const OID_READING_FUNCTIONS: [&str; 4] = [
    "format_type",
    "obj_description",
    "col_description",
    "shobj_description",
];

/// The fallback's `pg_get_serial_sequence`, which answers NULL whatever text it is passed, so a reg type cast to text for it writes nothing.
const PG_GET_SERIAL_SEQUENCE: &str = "pg_get_serial_sequence";

/// The prefixes of the catalog functions that read a reg type as the oid it is, as `pg_get_indexdef` and `has_table_privilege` do.
const OID_READING_PREFIXES: [&str; 2] = ["pg_", "has_"];

/// `statement` with each cast of a name, or a parameter, to a reg type answered with the oid it names. A number cast so is that oid. An unqualified relation name cast to `regclass` is looked up in `pg_catalog` first, then in the current schema, as PostgreSQL's search path looks it up; each other name is looked up as `REG_CAST_LOOKUPS` says. Text a row answers, such as Metabase's `format('%I.%I', schema, table)`, cast to `regclass` is looked up for each row the same way. A `regtype` the select list answers reads as the type's name, named as PostgreSQL names the column, unless the select groups or the query orders by it, where it stays the oid it is grouped and sorted by. An oid no type has reads `oid(N)`, where PostgreSQL reads the number, and a name no object has answers NULL, where PostgreSQL refuses it, but for a type or a function, which is refused as PostgreSQL refuses it, as is a function name several functions have.
pub(crate) fn with_reg_casts(mut statement: Statement) -> Statement {
    if let Statement::Query(query) = &mut statement {
        named_types(query);
    }
    let _ = VisitMut::visit(&mut statement, &mut RegCasts);
    statement
}

/// `query`'s select list with each `regtype` it answers read as the type's name, unless it groups or orders by them.
fn named_types(query: &mut Query) {
    if query.order_by.is_some() {
        return;
    }
    let SetExpr::Select(select) = query.body.as_mut() else {
        return;
    };
    if grouped(&select.group_by) {
        return;
    }
    let names: Vec<String> = select.projection.iter().map(output_name).collect();
    for (position, item) in select.projection.iter_mut().enumerate() {
        let (expression, alias): (&Expr, Option<&Ident>) = match &*item {
            SelectItem::UnnamedExpr(expression) => (expression, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias)),
            _ => continue,
        };
        if !is_reg_cast(expression, REGTYPE) {
            continue;
        }
        let Ok(named) = parsed_expression(&format!("{PG_CATALOG}.format_type({expression}, NULL)"))
        else {
            continue;
        };
        let derived: Ident = cast_column_name(expression);
        let unique: bool = names
            .iter()
            .filter(|name: &&String| **name == derived.value)
            .count()
            == 1;
        *item = match (alias, unique) {
            (Some(alias), _) => SelectItem::ExprWithAlias {
                expr: named,
                alias: alias.clone(),
            },
            (None, true) => SelectItem::ExprWithAlias {
                expr: named,
                alias: derived,
            },
            (None, false) => SelectItem::ExprWithAlias {
                expr: named,
                alias: Ident::new(format!("{}_{}", derived.value, position + 1)),
            },
        };
    }
}

/// Whether `group_by` groups the select, whose regtype items must then stay oids, as they are grouped by.
fn grouped(group_by: &GroupByExpr) -> bool {
    match group_by {
        GroupByExpr::All(_) => true,
        GroupByExpr::Expressions(expressions, _) => !expressions.is_empty(),
    }
}

/// The name of `item`'s column as this pass compares names: its alias, the name an unaliased reg cast is given, or its text, so a derived name that repeats one takes its position too, since DataFusion refuses two columns of one name where PostgreSQL allows them.
fn output_name(item: &SelectItem) -> String {
    match item {
        SelectItem::ExprWithAlias { alias, .. } => alias.value.clone(),
        SelectItem::UnnamedExpr(expression) if is_reg_cast(expression, REGTYPE) => {
            cast_column_name(expression).value
        }
        other => other.to_string(),
    }
}

/// The name PostgreSQL gives an unaliased cast column: the cast column's own name, quoted as written, or the type's.
fn cast_column_name(expression: &Expr) -> Ident {
    let fallback = || Ident::new(REGTYPE);
    let Expr::Cast { expr: operand, .. } = expression else {
        return fallback();
    };
    match operand.as_ref() {
        Expr::Identifier(name) => name.clone(),
        Expr::CompoundIdentifier(parts) => parts.last().cloned().unwrap_or_else(fallback),
        _ => fallback(),
    }
}

/// Rewrites each cast of a name, or a parameter, to a reg type into the oid it names; one to `regproc` only where an oid is compared with it, since the fallback writes the oid it answers where PostgreSQL writes the function's name, and `regproc_refusal` refuses any other.
struct RegCasts;

impl VisitorMut for RegCasts {
    type Break = ();

    fn pre_visit_expr(&mut self, expression: &mut Expr) -> ControlFlow<Self::Break> {
        if let Expr::Function(function) = expression {
            refuse_formatted_reg_casts(function);
            return ControlFlow::Continue(());
        }
        if let Some(Ok(types)) = type_array(expression) {
            *expression = types;
            return ControlFlow::Continue(());
        }
        match expression {
            Expr::BinaryOp {
                left,
                op:
                    BinaryOperator::Eq
                    | BinaryOperator::NotEq
                    | BinaryOperator::Lt
                    | BinaryOperator::LtEq
                    | BinaryOperator::Gt
                    | BinaryOperator::GtEq,
                right,
            } => {
                for side in [left, right] {
                    **side = compared(std::mem::replace(&mut **side, null()));
                }
            }
            Expr::InList { expr, list, .. } => {
                for item in std::iter::once(expr.as_mut()).chain(list.iter_mut()) {
                    *item = compared(std::mem::replace(item, null()));
                }
            }
            Expr::IsDistinctFrom(left, right) | Expr::IsNotDistinctFrom(left, right) => {
                for side in [left, right] {
                    **side = compared(std::mem::replace(&mut **side, null()));
                }
            }
            Expr::Between {
                expr, low, high, ..
            } => {
                for item in [expr, low, high] {
                    **item = compared(std::mem::replace(&mut **item, null()));
                }
            }
            Expr::AnyOp { left, right, .. } | Expr::AllOp { left, right, .. } => {
                **left = compared(std::mem::replace(&mut **left, null()));
                if let Expr::Array(array) = right.as_mut() {
                    for element in &mut array.elem {
                        *element = compared(std::mem::replace(element, null()));
                    }
                }
            }
            _ if is_reg_cast(expression, REGPROC) => {}
            _ => *expression = looked_up(std::mem::replace(expression, null())),
        }
        ControlFlow::Continue(())
    }
}

/// `side`, a side of a comparison with an oid, with the cast to `regproc` it compares, inside parentheses or a cast to an oid or an integer, rewritten into the oid it names.
fn compared(side: Expr) -> Expr {
    match side {
        Expr::Nested(inner) => Expr::Nested(Box::new(compared(*inner))),
        Expr::Cast {
            kind,
            expr,
            data_type,
            array,
            format,
        } if OID_CAST_TYPES.contains(&data_type.to_string().to_lowercase().as_str()) => {
            Expr::Cast {
                kind,
                expr: Box::new(compared(*expr)),
                data_type,
                array,
                format,
            }
        }
        side if is_reg_cast(&side, REGPROC) => looked_up(side),
        side => side,
    }
}

/// `expression`, when it casts a name, or a parameter, to a reg type, rewritten into the oid it names; a name cast to `regproc` is read untrimmed, `-` as 0, no function, as PostgreSQL's `regprocin` reads it. The oid of another reg type stays cast to it, which plans as the oid it is, so `reg_value_refusal` still finds where it is written.
fn looked_up(expression: Expr) -> Expr {
    let Expr::Cast {
        expr: operand,
        data_type,
        ..
    } = &expression
    else {
        return expression;
    };
    let data_type: DataType = data_type.clone();
    let regproc: bool = is_reg_cast(&expression, REGPROC);
    let marked = |oid: Expr| match regproc {
        true => oid,
        false => Expr::Cast {
            kind: CastKind::Cast,
            expr: Box::new(Expr::Nested(Box::new(oid))),
            data_type: data_type.clone(),
            array: false,
            format: None,
        },
    };
    let Some((kind, lookup)) = REG_CAST_LOOKUPS
        .iter()
        .find(|(kind, _)| is_reg_cast(&expression, kind))
    else {
        return expression;
    };
    let name: Option<&str> = match operand.as_ref() {
        Expr::Value(ValueWithSpan {
            value: Value::SingleQuotedString(name),
            ..
        }) => Some(match *kind {
            REGPROC => name.as_str(),
            _ => name.trim(),
        }),
        Expr::Value(ValueWithSpan {
            value: Value::Placeholder(_),
            ..
        }) => None,
        operand if *kind == REGCLASS && is_text(operand) && !names_catalog_column(operand) => {
            let searched: Result<Expr, ParserError> = searched_per_row(operand);
            return searched.map(marked).unwrap_or(expression);
        }
        _ => return expression,
    };
    let looked_up: Result<Expr, ParserError> = match name {
        Some(number)
            if !number.is_empty() && number.bytes().all(|byte: u8| byte.is_ascii_digit()) =>
        {
            Ok(Expr::Value(Value::Number(number.to_owned(), false).into()))
        }
        Some(NO_FUNCTION) if *kind == REGPROC => {
            Ok(Expr::Value(Value::Number("0".to_owned(), false).into()))
        }
        Some(name) if *kind == REGCLASS && !name.is_empty() && !name.contains(['.', '"']) => {
            searched(name)
        }
        _ => parsed_expression(&format!("({})", lookup.replace("$1", &operand.to_string()))),
    };
    looked_up.map(marked).unwrap_or(expression)
}

/// A `NULL` literal, held in an expression's place while it is rewritten.
fn null() -> Expr {
    Expr::Value(Value::Null.into())
}

/// `function`, when it is `format()`, with each argument cast to a reg type replaced by `FORMAT_REG_ARGUMENT` of the type's name, which refuses it, since PostgreSQL's `format()` writes the name a reg type names where dev holds its oid.
fn refuse_formatted_reg_casts(function: &mut Function) {
    let [ObjectNamePart::Identifier(name)] = function.name.0.as_slice() else {
        return;
    };
    if !name.value.eq_ignore_ascii_case(FORMAT) {
        return;
    }
    let FunctionArguments::List(list) = &mut function.args else {
        return;
    };
    for argument in &mut list.args {
        let FunctionArg::Unnamed(FunctionArgExpr::Expr(argument)) = argument else {
            continue;
        };
        for (kind, _) in REG_CAST_LOOKUPS {
            if is_reg_cast(argument, kind)
                && let Ok(refused) = parsed_expression(&format!("{FORMAT_REG_ARGUMENT}('{kind}')"))
            {
                *argument = refused;
            }
        }
    }
}

/// The oid of the relation `name`, unqualified, looked up in `pg_catalog` first, then in the current schema, as PostgreSQL's search path looks it up. Each lookup is an aggregate, so DataFusion keeps the second when the first finds nothing.
fn searched(name: &str) -> Result<Expr, ParserError> {
    let quoted: String = name.to_ascii_lowercase().replace('\'', "''");
    let lookup = |schema: &str| {
        format!(
            "(SELECT max(c.oid) FROM {PG_CATALOG}.pg_class c JOIN {PG_CATALOG}.pg_namespace n \
             ON c.relnamespace = n.oid WHERE n.nspname = {schema} AND c.relname = '{quoted}')"
        )
    };
    parsed_expression(&format!(
        "COALESCE({}, {})",
        lookup(&format!("'{PG_CATALOG}'")),
        lookup("current_schema()")
    ))
}

/// `expression`, when it casts a literal array of type names, such as domo's `'{int,int8,int2}'::regtype[]`, to `regtype[]`, as the array of the oids `REGTYPE_LOOKUP` gives each name, each cast to `regtype` so `reg_value_refusal` still finds where it is written, refusing one no type has. An empty array stays as it is.
fn type_array(expression: &Expr) -> Option<Result<Expr, ParserError>> {
    let Expr::Cast {
        expr: operand,
        data_type,
        ..
    } = expression
    else {
        return None;
    };
    let kind: String = data_type.to_string().to_lowercase();
    if kind
        .strip_prefix(&format!("{PG_CATALOG}."))
        .unwrap_or(&kind)
        != format!("{REGTYPE}[]")
    {
        return None;
    }
    let Expr::Value(ValueWithSpan {
        value: Value::SingleQuotedString(literal),
        ..
    }) = operand.as_ref()
    else {
        return None;
    };
    let names: Vec<Option<String>> = array_elements(literal)?;
    if names.is_empty() {
        return None;
    }
    let oids: Vec<String> = names
        .iter()
        .map(|name: &Option<String>| match name {
            Some(name) => format!(
                "CAST(({REGTYPE_LOOKUP}('{}')) AS {REGTYPE})",
                name.replace('\'', "''")
            ),
            None => "CAST(NULL AS INT)".to_string(),
        })
        .collect();
    Some(parsed_expression(&format!("ARRAY[{}]", oids.join(", "))))
}

/// The elements of the one-dimensional PostgreSQL array literal `literal`, such as `{int,"double precision",NULL}`, an unquoted `NULL` as `None`; `None` when it is not one.
fn array_elements(literal: &str) -> Option<Vec<Option<String>>> {
    let inner: &str = literal.trim().strip_prefix('{')?.strip_suffix('}')?;
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    let mut elements: Vec<Option<String>> = Vec::new();
    let mut characters = inner.chars().peekable();
    loop {
        while characters
            .next_if(|character: &char| character.is_whitespace())
            .is_some()
        {}
        let mut element: String = String::new();
        let quoted: bool = characters.next_if_eq(&'"').is_some();
        while let Some(character) = characters.next() {
            match character {
                '\\' => element.push(characters.next()?),
                '"' if quoted => break,
                ',' if !quoted => break,
                '{' | '}' | '"' => return None,
                _ => element.push(character),
            }
        }
        if quoted {
            while characters
                .next_if(|character: &char| character.is_whitespace())
                .is_some()
            {}
            if characters
                .next()
                .is_some_and(|character: char| character != ',')
            {
                return None;
            }
            elements.push(Some(element));
        } else {
            let element: &str = element.trim();
            elements.push((!element.eq_ignore_ascii_case("null")).then(|| element.to_string()));
        }
        if characters.peek().is_none() {
            return Some(elements);
        }
    }
}

/// Whether `operand` is text whatever its arguments are, as a call to `format`, `quote_ident`, `concat` or `concat_ws`, a `||` or a cast to text is. A column may hold an oid, which is already the relation's.
fn is_text(operand: &Expr) -> bool {
    match operand {
        Expr::Nested(inner) => is_text(inner),
        Expr::Function(function) => matches!(
            function.name.0.as_slice(),
            [.., ObjectNamePart::Identifier(name)]
                if TEXT_FUNCTIONS
                    .iter()
                    .any(|text: &&str| name.value.eq_ignore_ascii_case(text))
        ),
        Expr::BinaryOp {
            op: BinaryOperator::StringConcat,
            ..
        } => true,
        Expr::Cast { data_type, .. } => matches!(
            data_type,
            DataType::Text | DataType::Varchar(_) | DataType::CharacterVarying(_)
        ),
        _ => false,
    }
}

/// Whether `operand` names, unqualified, a column `pg_class` or `pg_namespace` also has, which the lookup `searched_per_row` writes would read in place of the row's.
fn names_catalog_column(operand: &Expr) -> bool {
    visit_expressions(operand, |expression: &Expr| match expression {
        Expr::Identifier(name)
            if {
                let name: String = name.value.to_ascii_lowercase();
                name == OID
                    || REGCLASS_LOOKUP_COLUMN_PREFIXES
                        .iter()
                        .any(|prefix: &&str| name.starts_with(prefix))
            } =>
        {
            ControlFlow::Break(())
        }
        _ => ControlFlow::Continue(()),
    })
    .is_break()
}

/// The oid of the relation each row's `operand` names, as Metabase's `format('%I.%I', schema, table)::regclass` names it: a qualified name in its schema, an unqualified one in `pg_catalog` first, then in the current schema. Each lookup is correlated by equality only, which DataFusion plans as a join.
fn searched_per_row(operand: &Expr) -> Result<Expr, ParserError> {
    let parts: String = format!("parse_ident(({operand})::TEXT)");
    let count: String = format!("CAST(array_length({parts}, 1) AS BIGINT)");
    let name: String = format!("{parts}[{count}]");
    let schema: String = format!("CASE WHEN {count} > 1 THEN {parts}[{count} - 1] END");
    let lookup = |fallback: &str| {
        format!(
            "(SELECT max(regclass_c.oid) FROM {PG_CATALOG}.pg_class regclass_c \
             JOIN {PG_CATALOG}.pg_namespace regclass_n ON regclass_c.relnamespace = regclass_n.oid \
             WHERE regclass_c.relname = {name} AND regclass_n.nspname = COALESCE({schema}, {fallback}))"
        )
    };
    parsed_expression(&format!(
        "COALESCE({}, {})",
        lookup(&format!("'{PG_CATALOG}'")),
        lookup("current_schema()")
    ))
}

/// Why `statement` is refused where the fallback would answer a function's oid for its name: a cast to `regprocedure` or a `regproc` array, or a name or parameter cast to `regproc`, which `with_reg_casts` leaves as it is outside a comparison with an oid. A column or a number cast to `regproc` passes, as the fallback writes its name.
pub(crate) fn regproc_refusal(statement: &Statement) -> Option<String> {
    let ControlFlow::Break(refused) = visit_expressions(statement, |expression: &Expr| {
        let Expr::Cast {
            data_type, expr, ..
        } = expression
        else {
            return ControlFlow::Continue(());
        };
        let name: String = data_type.to_string().to_lowercase();
        let name: &str = name
            .strip_prefix(&format!("{PG_CATALOG}."))
            .unwrap_or(&name);
        let mut operand: &Expr = expr;
        while let Expr::Nested(inner) = operand {
            operand = inner;
        }
        let refused: bool = (name.starts_with(REGPROC) && name != REGPROC)
            || (name == REGPROC
                && matches!(
                    operand,
                    Expr::Value(ValueWithSpan { value, .. })
                        if !matches!(value, Value::Number(..) | Value::Null)
                ));
        match refused {
            true => ControlFlow::Break(expression.to_string()),
            false => ControlFlow::Continue(()),
        }
    }) else {
        return None;
    };
    Some(regproc_message(&refused))
}

/// Why `statement` is refused where the fallback would write a reg type's oid for the name PostgreSQL 17 writes: it holds a value of one of `REG_VALUE_TYPES`, as a cast or a call of `REG_VALUE_FUNCTIONS`, anywhere but where its oid is read, as `RegPlacements` counts them. Run over the statement `with_reg_casts` wrote, whose lookups stay cast to their reg type.
pub(crate) fn reg_value_refusal(statement: &Statement) -> Option<String> {
    let mut placements: RegPlacements = RegPlacements::default();
    let _ = statement.visit(&mut placements);
    (placements.placed < placements.values).then(|| {
        "sqlmetric dev holds a reg type as its oid, which it writes where PostgreSQL 17 writes the name it names, so it answers one only compared, cast to an oid or an integer, sorted, grouped or passed to a catalog function; this statement is refused".to_owned()
    })
}

/// How many reg type values a statement holds, as `reg_value` finds them, and how many of them are `placed` where the fallback reads them as the oids they are: a side of a comparison, or an element of an `ARRAY[...]` that is one, `IN`, `ANY`, `ALL`, `BETWEEN`, `IS NULL` or `IS DISTINCT FROM`; cast to an oid, an integer or a reg type; an argument of a catalog function, as `reads_oids` names one; cast to text for `PG_GET_SERIAL_SEQUENCE`; or an `ORDER BY` or `GROUP BY` item, which PostgreSQL also sorts and groups by oid.
#[derive(Default)]
struct RegPlacements {
    values: usize,
    placed: usize,
}

impl RegPlacements {
    /// Counts each of `children` that is a reg type value as placed.
    fn place<'a>(&mut self, children: impl IntoIterator<Item = &'a Expr>) {
        self.placed += children
            .into_iter()
            .filter(|child: &&Expr| reg_value(child))
            .count();
    }
}

impl Visitor for RegPlacements {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<Self::Break> {
        if let Some(order_by) = &query.order_by
            && let OrderByKind::Expressions(items) = &order_by.kind
        {
            self.place(items.iter().map(|item| &item.expr));
        }
        if let SetExpr::Select(select) = query.body.as_ref()
            && let GroupByExpr::Expressions(items, _) = &select.group_by
        {
            self.place(items);
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<Self::Break> {
        if !matches!(expression, Expr::Nested(_)) && reg_value(expression) {
            self.values += 1;
        }
        match expression {
            Expr::BinaryOp {
                left,
                op:
                    BinaryOperator::Eq
                    | BinaryOperator::NotEq
                    | BinaryOperator::Lt
                    | BinaryOperator::LtEq
                    | BinaryOperator::Gt
                    | BinaryOperator::GtEq,
                right,
            }
            | Expr::IsDistinctFrom(left, right)
            | Expr::IsNotDistinctFrom(left, right) => {
                for side in [&**left, &**right] {
                    self.place([side]);
                    if let Expr::Array(array) = bare(side) {
                        self.place(&array.elem);
                    }
                }
            }
            Expr::InList { expr, list, .. } => self.place(std::iter::once(&**expr).chain(list)),
            Expr::InSubquery { expr, .. } | Expr::IsNull(expr) | Expr::IsNotNull(expr) => {
                self.place([&**expr]);
            }
            Expr::Between {
                expr, low, high, ..
            } => self.place([&**expr, &**low, &**high]),
            Expr::AnyOp { left, right, .. } | Expr::AllOp { left, right, .. } => {
                self.place([&**left]);
                if let Expr::Array(array) = right.as_ref() {
                    self.place(&array.elem);
                }
            }
            Expr::Cast {
                expr, data_type, ..
            } if oid_cast(data_type) => self.place([&**expr]),
            Expr::Function(function) => {
                let name: String = function_name(function);
                let arguments: Vec<&Expr> = function_arguments(function);
                if name == PG_GET_SERIAL_SEQUENCE {
                    self.place(arguments.into_iter().filter_map(|argument| match argument {
                        Expr::Cast { expr, .. } => Some(&**expr),
                        _ => None,
                    }));
                } else if reads_oids(&name) {
                    self.place(arguments);
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// `expression` inside any parentheses.
fn bare(expression: &Expr) -> &Expr {
    match expression {
        Expr::Nested(inner) => bare(inner),
        other => other,
    }
}

/// Whether `expression`, inside any parentheses, is a value of one of `REG_VALUE_TYPES`: a cast to one, or a call of one of `REG_VALUE_FUNCTIONS`.
fn reg_value(expression: &Expr) -> bool {
    match bare(expression) {
        Expr::Cast { data_type, .. } => REG_VALUE_TYPES.contains(&type_name(data_type).as_str()),
        Expr::Function(function) => REG_VALUE_FUNCTIONS.contains(&function_name(function).as_str()),
        _ => false,
    }
}

/// Whether a cast to `data_type` reads a reg type as the oid it is: to an oid or an integer, as `OID_CAST_TYPES` lists them, or to another oid alias.
fn oid_cast(data_type: &DataType) -> bool {
    let name: String = type_name(data_type);
    OID_CAST_TYPES.contains(&name.as_str()) || OID_ALIASES.contains(&name.as_str())
}

/// Whether the function `name` reads a reg type argument as the oid it is: one of `OID_READING_FUNCTIONS`, or a catalog function, as `OID_READING_PREFIXES` names them, but `PG_TYPEOF`, which writes its type.
fn reads_oids(name: &str) -> bool {
    OID_READING_FUNCTIONS.contains(&name)
        || (name != PG_TYPEOF
            && OID_READING_PREFIXES
                .iter()
                .any(|prefix: &&str| name.starts_with(prefix)))
}

/// `data_type`'s name, in lower case, without a `pg_catalog.` qualifier.
fn type_name(data_type: &DataType) -> String {
    let name: String = data_type.to_string().to_lowercase();
    name.strip_prefix(&format!("{PG_CATALOG}."))
        .map(str::to_owned)
        .unwrap_or(name)
}

/// `function`'s last name, in lower case.
fn function_name(function: &Function) -> String {
    function
        .name
        .0
        .last()
        .and_then(ObjectNamePart::as_ident)
        .map(|ident: &Ident| ident.value.to_lowercase())
        .unwrap_or_default()
}

/// The expressions `function` is passed, named or not.
fn function_arguments(function: &Function) -> Vec<&Expr> {
    let FunctionArguments::List(list) = &function.args else {
        return Vec::new();
    };
    list.args
        .iter()
        .filter_map(|argument: &FunctionArg| match argument {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expression))
            | FunctionArg::Named {
                arg: FunctionArgExpr::Expr(expression),
                ..
            }
            | FunctionArg::ExprNamed {
                arg: FunctionArgExpr::Expr(expression),
                ..
            } => Some(expression),
            _ => None,
        })
        .collect()
}

/// Why a statement answering `refused` is refused: the fallback would answer a function's oid where PostgreSQL 17 answers its name.
pub(crate) fn regproc_message(refused: &str) -> String {
    format!(
        "sqlmetric dev cannot answer {refused}, which it would answer with a function's oid where PostgreSQL 17 answers its name; this statement is refused"
    )
}

/// Whether `expression` casts to the reg type `kind`, named bare or in `pg_catalog`, in any case.
fn is_reg_cast(expression: &Expr, kind: &str) -> bool {
    let Expr::Cast { data_type, .. } = expression else {
        return false;
    };
    let name: String = data_type.to_string().to_lowercase();
    name.strip_prefix(&format!("{PG_CATALOG}."))
        .unwrap_or(&name)
        == kind
}

/// `sql` parsed as one PostgreSQL expression.
fn parsed_expression(sql: &str) -> Result<Expr, ParserError> {
    Parser::new(&PostgreSqlDialect {})
        .try_with_sql(sql)
        .and_then(|mut parser| parser.parse_expr())
}
