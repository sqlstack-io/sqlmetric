//! `with_reg_casts`: a statement's casts of a name to a reg type answered as PostgreSQL answers them, with the oid it names, since DataFusion has no reg types. Adapted from datafusion-pg-catalog 0.19's `RewriteRegCastToSubquery`.

use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::{
    BinaryOperator, DataType, Expr, Function, FunctionArg, FunctionArgExpr, FunctionArguments,
    GroupByExpr, Ident, ObjectNamePart, Query, SelectItem, SetExpr, Statement, Value,
    ValueWithSpan, VisitMut, VisitorMut, visit_expressions,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::{Parser, ParserError};

use crate::dev::constants::{
    FORMAT, FORMAT_REG_ARGUMENT, NO_FUNCTION, OID, OID_CAST_TYPES, PG_CATALOG, REG_CAST_LOOKUPS,
    REGCLASS, REGCLASS_LOOKUP_COLUMN_PREFIXES, REGPROC, REGTYPE, REGTYPE_LOOKUP, TEXT_FUNCTIONS,
};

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

/// `expression`, when it casts a name, or a parameter, to a reg type, rewritten into the oid it names; a name cast to `regproc` is read untrimmed, `-` as 0, no function, as PostgreSQL's `regprocin` reads it.
fn looked_up(expression: Expr) -> Expr {
    let Expr::Cast { expr: operand, .. } = &expression else {
        return expression;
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
            return searched.unwrap_or(expression);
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
    looked_up.unwrap_or(expression)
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

/// `expression`, when it casts a literal array of type names, such as domo's `'{int,int8,int2}'::regtype[]`, to `regtype[]`, as the array of the oids `REGTYPE_LOOKUP` gives each name, refusing one no type has. An empty array stays as it is.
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
            Some(name) => format!("{REGTYPE_LOOKUP}('{}')", name.replace('\'', "''")),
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
