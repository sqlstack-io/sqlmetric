//! Arrays in expressions, as PostgreSQL 17's parse analysis reads them: `ARRAY[...]`, subscripts, `op ANY` and `op ALL` over an array, comparisons of two arrays, and the functions that read an array's dimensions.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Identifier;
use sqlbabel_syntax::expressions::operators::models::QuantifiedOp;
use sqlbabel_syntax::expressions::typed_functions::models::ArrayConstructor;

use crate::bind::_helpers::scalars::coercion::{common_type, implicit, resolve};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::strings::unconcatenated;
use crate::bind::models::{ArrayCompare, Binder, Bound, Expr, Op, Unbound};
use crate::constants::{
    ARRAY_CONTEXT, ARRAY_MAX_DIMENSIONS, COMPARISON_OPERATORS, DATATYPE_MISMATCH,
    INDETERMINATE_DATATYPE, UNDEFINED_COLUMN, UNDEFINED_FUNCTION,
};
use crate::errors::EngineError;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{CatalogType, Domain, PgType, SqlType, Value};

/// The functions that read an array's dimensions, each with how many arguments it takes and the call it is.
const DIMENSION_FUNCTIONS: [(&str, usize, Op); 5] = [
    ("array_lower", 2, Op::ArrayLower),
    ("array_upper", 2, Op::ArrayUpper),
    ("array_length", 2, Op::ArrayLength),
    ("array_ndims", 1, Op::ArrayNdims),
    ("cardinality", 1, Op::Cardinality),
];

/// `pg_type` with no type modifier.
fn plain(pg_type: PgType) -> SqlType {
    SqlType {
        pg_type,
        typmod: -1,
        domain: None,
    }
}

/// The 42883 refusal PostgreSQL gives a comparison `name` of `left` and `right`, an array type and another type it has no operator for.
fn no_operator(left: SqlType, name: &str, right: SqlType) -> Unbound {
    Unbound::Refused(EngineError::new(
        UNDEFINED_FUNCTION,
        format!(
            "operator does not exist: {} {name} {}",
            left.type_name(),
            right.type_name()
        ),
    ))
}

/// Whether `pg_type` is one an array compares with only when both sides are of the same type: an engine array or a type the engine computes that is neither an `int2vector`, an `oidvector` nor a catalog type.
fn strictly_compared(pg_type: PgType) -> bool {
    !matches!(
        pg_type,
        PgType::Unknown | PgType::Int2Vector | PgType::OidVector | PgType::Catalog(_)
    )
}

/// The comparison `op` of two `oid[]` `sides` as `btoidvectorcmp` orders the `oidvector`s they hold: by length, then as arrays when the lengths are equal; equality and inequality as arrays, which compare lengths too.
fn shorter_first(op: Op, sides: Vec<Bound>) -> Bound {
    let boolean = |expr: Expr| Bound {
        expr,
        sql_type: plain(PgType::Bool),
    };
    let strict: Op = match op {
        Op::Less | Op::LessEqual => Op::Less,
        Op::Greater | Op::GreaterEqual => Op::Greater,
        _ => return boolean(Expr::Call(op, sides)),
    };
    let lengths: Vec<Bound> = sides
        .iter()
        .map(|side| Bound {
            expr: Expr::Call(Op::Cardinality, vec![side.clone()]),
            sql_type: plain(PgType::Int4),
        })
        .collect();
    let by_length: Bound = boolean(Expr::Call(strict, lengths.clone()));
    let same_length: Bound = boolean(Expr::Call(Op::Equal, lengths));
    let ordered: Bound = boolean(Expr::Call(op, sides));
    boolean(Expr::Or(
        Box::new(by_length),
        Box::new(boolean(Expr::And(Box::new(same_length), Box::new(ordered)))),
    ))
}

/// A record field's index as the constant argument `Op::RecordField` reads it.
fn bound_index(index: i32) -> Bound {
    Bound {
        expr: Expr::Constant(Value::Int4(index)),
        sql_type: plain(PgType::Int4),
    }
}

/// The comparison a quantified operator names.
fn quantified_op(op: &QuantifiedOp) -> &'static str {
    match op {
        QuantifiedOp::Eq => "=",
        QuantifiedOp::Neq => "<>",
        QuantifiedOp::Lt => "<",
        QuantifiedOp::Lte => "<=",
        QuantifiedOp::Gt => ">",
        QuantifiedOp::Gte => ">=",
    }
}

impl Binder<'_> {
    /// `ARRAY[items]`, as `transformArrayExpr` reads it. Under a cast to the array type `cast_to`, each item, and each item of a nested `[...]`, is cast explicitly to its element type, or each item to the array type when they are arrays. Otherwise it is an array of the items' common type, each coerced to it, or, when that type is itself an array type, a further dimension over the items' arrays. Refused with 42P18 when it has no items and no cast gives its type; `Unsupported` when the engine has no array of the type.
    pub(crate) fn bind_array_constructor(
        &mut self,
        array: &ArrayConstructor,
        cast_to: Option<PgType>,
    ) -> Result<Bound, Unbound> {
        if array.use_list_keyword {
            return Err(Unbound::Unsupported);
        }
        if let Some(array_type) = cast_to {
            let element: PgType = array_type.element_type().ok_or(Unbound::Unsupported)?;
            let mut nested: bool = false;
            let mut items: Vec<Bound> = Vec::new();
            for item in &array.expressions {
                let bound: Bound = match item {
                    Expression::ArrayFunc(inner) => {
                        nested = true;
                        self.bind_array_constructor(inner, cast_to)?
                    }
                    item => self.bind_expression(item)?,
                };
                nested |= matches!(bound.sql_type.pg_type, PgType::Array(_));
                items.push(bound);
            }
            let each: PgType = if nested { array_type } else { element };
            let items: Vec<Bound> = items
                .into_iter()
                .map(|item| self.cast_to(item, plain(each)))
                .collect::<Result<_, _>>()?;
            let op: Op = if nested {
                Op::StackArrays
            } else {
                Op::MakeArray
            };
            return Ok(Bound {
                expr: Expr::Call(op, items),
                sql_type: plain(array_type),
            });
        }
        if array.expressions.is_empty() {
            return Err(Unbound::Refused(EngineError::new(
                INDETERMINATE_DATATYPE,
                "cannot determine type of empty array",
            )));
        }
        let items: Vec<Bound> = array
            .expressions
            .iter()
            .map(|item| self.bind_expression(item))
            .collect::<Result<_, _>>()?;
        let types: Vec<SqlType> = items.iter().map(|item| item.sql_type).collect();
        let common: SqlType = common_type(&types, ARRAY_CONTEXT)?;
        let (op, result): (Op, PgType) = match common.pg_type {
            PgType::Array(_) => (Op::StackArrays, common.pg_type),
            element => (
                Op::MakeArray,
                element.array_type().ok_or(Unbound::Unsupported)?,
            ),
        };
        let items: Vec<Bound> = items
            .into_iter()
            .map(|item| self.coerced(item, plain(common.pg_type)))
            .collect::<Result<_, _>>()?;
        Ok(Bound {
            expr: Expr::Call(op, items),
            sql_type: SqlType {
                domain: common.domain,
                ..plain(result)
            },
        })
    }

    /// `expression`, a chain of subscripts and slices read together, as PostgreSQL reads `a[1][2]` and `a[1:2][3]`: the element the subscripts name, NULL when they name none; or, when any is a slice, the slice of the array, each plain subscript `i` read as `1:i` and an omitted bound as the array's own; each subscript coerced to `integer`. `Unsupported` for anything but an array, an `int2vector` or an `oidvector`, or more subscripts than an array has dimensions at most.
    pub(crate) fn bind_subscripts(&mut self, expression: &Expression) -> Result<Bound, Unbound> {
        let mut subscripts: Vec<(Option<&Expression>, Option<&Expression>, bool)> = Vec::new();
        let mut base: &Expression = expression;
        loop {
            match base {
                Expression::Subscript(subscript) => {
                    subscripts.push((None, Some(&subscript.index), false));
                    base = &subscript.this;
                }
                Expression::ArraySlice(slice) => {
                    subscripts.push((slice.start.as_ref(), slice.end.as_ref(), true));
                    base = &slice.this;
                }
                _ => break,
            }
        }
        subscripts.reverse();
        if subscripts.len() > ARRAY_MAX_DIMENSIONS {
            return Err(Unbound::Unsupported);
        }
        let array: Bound = self.bind_expression(base)?;
        let domain: Option<Domain> = array.sql_type.domain;
        let element: PgType = array
            .sql_type
            .pg_type
            .element_type()
            .ok_or(Unbound::Unsupported)?;
        let sliced: bool = subscripts.iter().any(|(_, _, slice)| *slice);
        let int4 = |value: i32| Bound {
            expr: Expr::Constant(Value::Int4(value)),
            sql_type: plain(PgType::Int4),
        };
        let mut args: Vec<Bound> = vec![array];
        let mut omitted: u16 = 0;
        for (position, (lower, upper, slice)) in subscripts.into_iter().enumerate() {
            let mut given: Vec<Option<Bound>> = Vec::new();
            for written in [lower, upper] {
                given.push(match written {
                    Some(written) => {
                        let index: Bound = self.bind_expression(written)?;
                        Some(self.subscript_integer(index)?)
                    }
                    None => None,
                });
            }
            let [lower, upper]: [Option<Bound>; 2] =
                given.try_into().map_err(|_| Unbound::Unsupported)?;
            if !sliced {
                args.push(upper.ok_or(Unbound::Unsupported)?);
                continue;
            }
            let lower: Option<Bound> = match (lower, slice) {
                (None, false) => Some(int4(1)),
                (lower, _) => lower,
            };
            for (side, bound) in [lower, upper].into_iter().enumerate() {
                match bound {
                    Some(bound) => args.push(bound),
                    None => {
                        omitted |= 1 << (2 * position + side);
                        args.push(int4(0));
                    }
                }
            }
        }
        Ok(match sliced {
            true => Bound {
                expr: Expr::Call(Op::Slice(omitted), args),
                sql_type: SqlType {
                    domain,
                    ..plain(element.array_type().ok_or(Unbound::Unsupported)?)
                },
            },
            false => Bound {
                expr: Expr::Call(Op::Subscript, args),
                sql_type: SqlType {
                    domain,
                    ..plain(element)
                },
            },
        })
    }

    /// A subscript coerced to `integer`, refused with 42804 as PostgreSQL refuses a type that does not coerce to one.
    fn subscript_integer(&mut self, index: Bound) -> Result<Bound, Unbound> {
        match index.sql_type.pg_type {
            PgType::Int2 | PgType::Int4 | PgType::Unknown => {
                self.coerced(index, plain(PgType::Int4))
            }
            PgType::Int8 | PgType::Numeric | PgType::Float4 | PgType::Float8 => {
                self.cast_to(index, plain(PgType::Int4))
            }
            other => Err(Unbound::Refused(EngineError::new(
                DATATYPE_MISMATCH,
                format!(
                    "array subscript must have type integer, not {}",
                    type_facts(other).name
                ),
            ))),
        }
    }

    /// `this op ANY (array)`, or `ALL` when `all`: the comparison resolved over `this` and the array's element type, an untyped `this` read as that type and an untyped `array` as an array of the type the comparison takes; each element cast to that type when it casts implicitly. `Unsupported` when `array` is no array or the comparison is not one the engine computes.
    pub(crate) fn bind_array_compare(
        &mut self,
        this: &Expression,
        op: &QuantifiedOp,
        array: &Expression,
        all: bool,
    ) -> Result<Bound, Unbound> {
        let name: &str = quantified_op(op);
        let left: Bound = self.bind_expression(this)?;
        let array: Bound = self.bind_expression(array)?;
        let element: PgType = match array.sql_type.pg_type {
            PgType::Unknown => PgType::Unknown,
            pg_type => pg_type.element_type().ok_or(Unbound::Unsupported)?,
        };
        if let PgType::Array(_) = left.sql_type.pg_type
            && strictly_compared(element)
            && matches!(array.sql_type.pg_type, PgType::Array(_))
        {
            return Err(no_operator(
                left.sql_type,
                name,
                SqlType {
                    domain: array.sql_type.domain,
                    ..plain(element)
                },
            ));
        }
        let signature = resolve(name, &[left.sql_type.pg_type, element], true)?;
        let (takes_left, takes): (PgType, PgType) = (signature.args[0], signature.args[1]);
        let left: Bound = self.coerced(left, plain(takes_left))?;
        let (array, element): (Bound, PgType) = match element {
            PgType::Unknown => {
                let array_type: PgType = takes.array_type().ok_or(Unbound::Unsupported)?;
                (self.cast_to(array, plain(array_type))?, takes)
            }
            element if implicit(element, takes) => (array, element),
            _ => return Err(Unbound::Unsupported),
        };
        Ok(Bound {
            expr: Expr::ArrayCompare(Box::new(ArrayCompare {
                all,
                op: signature.op,
                left,
                array,
                element,
                takes: plain(takes),
            })),
            sql_type: plain(PgType::Bool),
        })
    }

    /// A comparison of two arrays of one type, an untyped side read as the other's type, ordered as `array_cmp` orders them; two `oidvector`s ordered as `btoidvectorcmp` orders them, the shorter first and then as `oid[]`; none when neither side is an array.
    pub(crate) fn array_comparison(
        &mut self,
        name: &str,
        args: &[Bound],
    ) -> Option<Result<Bound, Unbound>> {
        let [left, right] = args else {
            return None;
        };
        let (left_type, right_type) = (left.sql_type.pg_type, right.sql_type.pg_type);
        let vector: Option<PgType> = match (left_type, right_type) {
            (PgType::Int2Vector | PgType::OidVector, PgType::Unknown) => Some(left_type),
            (PgType::Unknown, PgType::Int2Vector | PgType::OidVector) => Some(right_type),
            (PgType::Int2Vector, PgType::Int2Vector) | (PgType::OidVector, PgType::OidVector) => {
                Some(left_type)
            }
            _ => None,
        };
        let array_type: PgType = match (left_type, right_type) {
            _ if vector.is_some() => vector
                .and_then(PgType::element_type)
                .and_then(PgType::array_type)
                .unwrap_or(left_type),
            (PgType::Array(_), PgType::Unknown) => left_type,
            (PgType::Unknown, PgType::Array(_)) => right_type,
            (PgType::Array(_), PgType::Array(_))
                if left_type == right_type
                    && left.sql_type.domain != right.sql_type.domain
                    && COMPARISON_OPERATORS.contains(&name) =>
            {
                return Some(Err(no_operator(left.sql_type, name, right.sql_type)));
            }
            (PgType::Array(_), _) | (_, PgType::Array(_)) if left_type == right_type => left_type,
            (PgType::Array(_), _) | (_, PgType::Array(_))
                if strictly_compared(left_type)
                    && strictly_compared(right_type)
                    && COMPARISON_OPERATORS.contains(&name) =>
            {
                return Some(Err(no_operator(left.sql_type, name, right.sql_type)));
            }
            (PgType::Array(_), _) | (_, PgType::Array(_)) => {
                return Some(Err(Unbound::Unsupported));
            }
            _ => return None,
        };
        let op: Op = match name {
            "=" => Op::Equal,
            "<>" => Op::NotEqual,
            "<" => Op::Less,
            "<=" => Op::LessEqual,
            ">" => Op::Greater,
            ">=" => Op::GreaterEqual,
            _ => return Some(Err(Unbound::Unsupported)),
        };
        let sides: Result<Vec<Bound>, Unbound> = [left.clone(), right.clone()]
            .into_iter()
            .map(|side| {
                let side: Bound = match (vector, side.sql_type.pg_type) {
                    (Some(vector), PgType::Unknown) => self.cast_to(side, plain(vector))?,
                    _ => side,
                };
                self.cast_to(side, plain(array_type))
            })
            .collect();
        Some(sides.map(|sides| match vector {
            Some(PgType::OidVector) => shorter_first(op, sides),
            _ => Bound {
                expr: Expr::Call(op, sides),
                sql_type: plain(PgType::Bool),
            },
        }))
    }

    /// `name(args)` when it is an array function: `array_to_string` of an array and a delimiter and NULL text, an untyped array refused with 42804 as PostgreSQL cannot type it, `string_to_array` of a text, a delimiter and NULL text, each but the array coerced to `text`; an `aclitem[]` read as `as_text_array` reads it; `array_lower`, `array_upper` and `array_length` of a dimension, coerced to `integer`, and `array_ndims` and `cardinality`. None for any other function or arguments that are no array.
    pub(crate) fn array_function(
        &mut self,
        name: &str,
        args: &[Bound],
    ) -> Option<Result<Bound, Unbound>> {
        let texts = |binder: &mut Self, texts: &[Bound]| -> Result<Vec<Bound>, Unbound> {
            texts
                .iter()
                .map(|text| binder.coerced(text.clone(), plain(PgType::Text)))
                .collect()
        };
        let read: Vec<Bound>;
        let args: &[Bound] = match args.split_first() {
            Some((array, rest))
                if array.sql_type.pg_type == PgType::Catalog(CatalogType::AclitemArray) =>
            {
                let array: Result<Bound, Unbound> = self.as_text_array(array.clone());
                read = match array {
                    Ok(array) => [vec![array], rest.to_vec()].concat(),
                    Err(failure) => return Some(Err(failure)),
                };
                &read
            }
            _ => args,
        };
        match (name, args) {
            ("array_to_string", [array, rest @ ..]) if matches!(rest, [_] | [_, _]) => {
                let array_type: PgType = match array.sql_type.pg_type {
                    PgType::Array(_) => array.sql_type.pg_type,
                    PgType::Int2Vector | PgType::OidVector => {
                        array.sql_type.pg_type.element_type()?.array_type()?
                    }
                    PgType::Unknown => {
                        return Some(Err(Unbound::Refused(EngineError::new(
                            DATATYPE_MISMATCH,
                            "could not determine polymorphic type because input has type unknown",
                        ))));
                    }
                    _ => return Some(Err(Unbound::Unsupported)),
                };
                let bound = self
                    .coerced(array.clone(), plain(array_type))
                    .and_then(|array| {
                        let mut bound: Vec<Bound> = vec![array];
                        bound.extend(texts(self, rest)?);
                        Ok(bound)
                    });
                return Some(bound.map(|bound| Bound {
                    expr: Expr::Call(Op::ArrayToString, bound),
                    sql_type: plain(PgType::Text),
                }));
            }
            ("string_to_array", [_, _] | [_, _, _]) => {
                let array_type: PgType = PgType::Text.array_type()?;
                return Some(texts(self, args).map(|bound| Bound {
                    expr: Expr::Call(Op::StringToArray, bound),
                    sql_type: plain(array_type),
                }));
            }
            _ => {}
        }
        let (_, _, op) = DIMENSION_FUNCTIONS
            .iter()
            .find(|(each, arity, _)| *each == name && *arity == args.len())?;
        args[0].sql_type.pg_type.element_type()?;
        let mut bound: Vec<Bound> = vec![args[0].clone()];
        if let [_, dimension] = args {
            match self.coerced(dimension.clone(), plain(PgType::Int4)) {
                Ok(dimension) => bound.push(dimension),
                Err(failure) => return Some(Err(failure)),
            }
        }
        Some(Ok(Bound {
            expr: Expr::Call(*op, bound),
            sql_type: plain(PgType::Int4),
        }))
    }

    /// An `aclitem[]` as a `text[]` of its items, each as `aclitemout` writes it, which is how PostgreSQL's array functions write and count them: read through its text, which `array_in` reads back.
    fn as_text_array(&mut self, array: Bound) -> Result<Bound, Unbound> {
        let text_array: PgType = PgType::Text.array_type().ok_or(Unbound::Unsupported)?;
        let text: Bound = self.cast_to(array, plain(PgType::Text))?;
        self.cast_to(text, plain(text_array))
    }

    /// `ROW(...)`: an anonymous record of its fields, an untyped literal among them read as text, as PostgreSQL resolves it.
    pub(crate) fn bind_row(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let mut fields: Vec<Bound> = Vec::with_capacity(args.len());
        for arg in args {
            let field: Bound = self.bind_expression(arg)?;
            let field: Bound = match field.sql_type.pg_type {
                PgType::Unknown => self.cast_to(field, plain(PgType::Text))?,
                _ => field,
            };
            fields.push(field);
        }
        Ok(Bound {
            expr: Expr::Call(Op::MakeRow, fields),
            sql_type: plain(PgType::Record),
        })
    }

    /// `information_schema._pg_expandarray(array)`: a record of each element of the array and its position from 1, `x` and `n`, an `int2vector` or `oidvector` read as its array type. Any other argument is `Unsupported`.
    pub(crate) fn bind_expand_array(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let [arg] = args else {
            return Err(Unbound::Unsupported);
        };
        let array: Bound = self.bind_expression(arg)?;
        let array_type: PgType = match array.sql_type.pg_type {
            PgType::Array(_) => array.sql_type.pg_type,
            PgType::Int2Vector | PgType::OidVector => array
                .sql_type
                .pg_type
                .element_type()
                .and_then(PgType::array_type)
                .ok_or(Unbound::Unsupported)?,
            _ => return Err(Unbound::Unsupported),
        };
        let PgType::Array(element) = array_type else {
            return Err(Unbound::Unsupported);
        };
        let domain: Option<Domain> = array.sql_type.domain;
        let array: Bound = self.coerced(array, plain(array_type))?;
        Ok(Bound {
            expr: Expr::Call(Op::ExpandArray, vec![array]),
            sql_type: SqlType {
                domain,
                ..plain(PgType::ExpandedArray(element))
            },
        })
    }

    /// `(record).field`: the field of a record, named as written, of its type; refused with 42703 for a field the record does not have, as PostgreSQL refuses it; `Unsupported` for anything but a record the engine types.
    pub(crate) fn bind_field_select(
        &mut self,
        record: &Expression,
        field: &Identifier,
    ) -> Result<Bound, Unbound> {
        let record: Bound = self.bind_expression(record)?;
        let name: String = identifier_name(field);
        let fields = record
            .sql_type
            .pg_type
            .fields()
            .ok_or(Unbound::Unsupported)?;
        let (index, field_type): (usize, PgType) = fields
            .iter()
            .position(|(each, _)| *each == name)
            .map(|index| (index, fields[index].1))
            .ok_or_else(|| {
                Unbound::Refused(EngineError::new(
                    UNDEFINED_COLUMN,
                    format!("could not identify column \"{name}\" in record data type"),
                ))
            })?;
        let domain: Option<Domain> = record.sql_type.domain.filter(|_| index == 0);
        let index: i32 = i32::try_from(index).map_err(|_| Unbound::Unsupported)?;
        Ok(Bound {
            expr: Expr::Call(Op::RecordField, vec![record, bound_index(index)]),
            sql_type: SqlType {
                domain,
                ..plain(field_type)
            },
        })
    }

    /// `left || right` when either side is an array, as PostgreSQL 17 resolves `||` over arrays: `array_cat` for two arrays, an untyped side read as the other's array type; `array_append` for an array and an element, `array_prepend` for an element and an array. Both sides are cast to the array type, or the element type, of their elements' common type, as `anycompatible` picks it. An `int2vector` or an `oidvector` is the `smallint[]` or `oid[]` it holds, indexed from 0, as PostgreSQL's `anycompatiblearray` reads it; beside an untyped side it is refused with 0A000. Elements of different categories are refused with 42883, as PostgreSQL finds no operator for them; arrays of a catalog type are refused with 0A000.
    pub(crate) fn bind_array_concat(
        &mut self,
        left: Bound,
        right: Bound,
    ) -> Result<Bound, Unbound> {
        let element = |pg_type: PgType| pg_type.element_type();
        let (left_type, right_type) = (left.sql_type.pg_type, right.sql_type.pg_type);
        let vector = |pg_type: PgType| matches!(pg_type, PgType::Int2Vector | PgType::OidVector);
        if (vector(left_type) || vector(right_type))
            && (left_type == PgType::Unknown || right_type == PgType::Unknown)
        {
            return Err(unconcatenated(left_type));
        }
        let op: Op = match (element(left_type), element(right_type)) {
            (Some(_), Some(_)) => Op::ArrayCat,
            (Some(_), None) if right_type == PgType::Unknown => Op::ArrayCat,
            (None, Some(_)) if left_type == PgType::Unknown => Op::ArrayCat,
            (Some(_), None) => Op::ArrayAppend,
            (None, Some(_)) => Op::ArrayPrepend,
            (None, None) => return Err(Unbound::Unsupported),
        };
        let elements: Vec<SqlType> = [left.sql_type, right.sql_type]
            .into_iter()
            .filter(|sql_type| sql_type.pg_type != PgType::Unknown)
            .map(|sql_type| SqlType {
                domain: sql_type.domain,
                ..plain(element(sql_type.pg_type).unwrap_or(sql_type.pg_type))
            })
            .collect();
        if elements.iter().any(|each| !strictly_compared(each.pg_type)) {
            let array: PgType = [left_type, right_type]
                .into_iter()
                .find(|pg_type| element(*pg_type).is_some())
                .unwrap_or(left_type);
            return Err(unconcatenated(array));
        }
        let common_element: SqlType = common_type(&elements, "||")
            .map_err(|_| no_operator(left.sql_type, "||", right.sql_type))?;
        let common: PgType = common_element.pg_type;
        let array: PgType = common.array_type().ok_or(Unbound::Unsupported)?;
        let mut cast = |side: Bound, is_element: bool| match is_element {
            true => self.cast_to(side, plain(common)),
            false => self.cast_to(side, plain(array)),
        };
        let args: Vec<Bound> = vec![
            cast(left, op == Op::ArrayPrepend)?,
            cast(right, op == Op::ArrayAppend)?,
        ];
        Ok(Bound {
            expr: Expr::Call(op, args),
            sql_type: SqlType {
                domain: common_element.domain,
                ..plain(array)
            },
        })
    }
}
