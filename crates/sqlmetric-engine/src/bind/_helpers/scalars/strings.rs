//! The text operators PostgreSQL resolves apart from its catalog's plain forms: `||` with a value of another type, `LIKE` and `ILIKE` with their `ESCAPE`, regular-expression matches and `SIMILAR TO`, `concat` and `concat_ws` over values of any type, and `format` over a format and values of any type.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::operators::models::{LikeOp, SimilarToExpr};

use crate::bind::_helpers::scalars::expressions::{bound, plain};
use crate::bind::_helpers::scalars::reg_types::reg_kind;
use crate::bind::models::{Binder, Bound, Expr, Op, Unbound};
use crate::constants::{FEATURE_NOT_SUPPORTED, MAX_LIKE_WILDCARDS};
use crate::errors::EngineError;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{CatalogType, PgType, Value};

/// Whether `operand` is text, `character varying` or untyped, which `||` takes as text.
fn textual(operand: &Bound) -> bool {
    matches!(
        operand.sql_type.pg_type,
        PgType::Text | PgType::Varchar | PgType::Unknown
    )
}

/// The 0A000 refusal for `||` over a value of `pg_type`, an array of a type the engine does not concatenate, which PostgreSQL joins as an array where joining it as text would differ.
pub(crate) fn unconcatenated(pg_type: PgType) -> Unbound {
    Unbound::Refused(EngineError::new(
        FEATURE_NOT_SUPPORTED,
        format!(
            "sqlmetric dev cannot concatenate values of type {}; this statement is refused",
            type_facts(pg_type).name
        ),
    ))
}

impl Binder<'_> {
    /// `left || right`: arrays concatenated or an element added to an array when either side is an array, else two texts joined, or a text and a value of another type cast to text, as PostgreSQL's `textanycat` and `anytextcat` cast it; two values of other types are refused, as does a `"char"`, which PostgreSQL finds ambiguous, and a catalog type other than a reg type, which is written as its output function writes it; an `int2vector` or `oidvector` is concatenated as the array it holds, and an `aclitem[]`, which PostgreSQL concatenates as an array, is refused with 0A000.
    pub(crate) fn bind_text_concat(
        &mut self,
        left: &Expression,
        right: &Expression,
    ) -> Result<Bound, Unbound> {
        let left: Bound = self.bind_expression(left)?;
        let right: Bound = self.bind_expression(right)?;
        if [&left, &right].iter().any(|operand| {
            matches!(
                operand.sql_type.pg_type,
                PgType::Array(_) | PgType::Int2Vector | PgType::OidVector
            )
        }) {
            return self.bind_array_concat(left, right);
        }
        if let Some(operand) = [&left, &right].into_iter().find(|operand| {
            matches!(
                operand.sql_type.pg_type,
                PgType::Catalog(CatalogType::AclitemArray)
            )
        }) {
            return Err(unconcatenated(operand.sql_type.pg_type));
        }
        let text = plain(PgType::Text);
        if [&left, &right]
            .iter()
            .any(|operand| match operand.sql_type.pg_type {
                PgType::Char => true,
                PgType::Catalog(_) => reg_kind(operand.sql_type.pg_type).is_none(),
                _ => false,
            })
        {
            return Err(Unbound::Unsupported);
        }
        let (left, right) = match (textual(&left), textual(&right)) {
            (true, true) => (left, right),
            (true, false) => (left, self.cast_to(right, text)?),
            (false, true) => (self.cast_to(left, text)?, right),
            (false, false) => return Err(Unbound::Unsupported),
        };
        self.call("||", vec![left, right], true)
    }

    /// `left [NOT] LIKE right [ESCAPE escape]`, or `ILIKE` when `insensitive`: the pattern rewritten by `like_escape` when it has an escape; a quantified `LIKE ANY` is refused, as is a constant pattern with more wildcards than the matcher recurses through.
    pub(crate) fn bind_like(&mut self, like: &LikeOp, insensitive: bool) -> Result<Bound, Unbound> {
        if like.quantifier.is_some() {
            return Err(Unbound::Unsupported);
        }
        let left: Bound = self.bind_expression(&like.left)?;
        let mut pattern: Bound = self.bind_expression(&like.right)?;
        if let Expr::Constant(Value::Text(text)) = &pattern.expr
            && text.bytes().filter(|byte| *byte == b'%').count() > MAX_LIKE_WILDCARDS
        {
            return Err(Unbound::Unsupported);
        }
        if let Some(escape) = &like.escape {
            let escape: Bound = self.bind_expression(escape)?;
            pattern = self.call("like_escape", vec![pattern, escape], false)?;
        }
        let operator: &str = match insensitive {
            true => "~~*",
            false => "~~",
        };
        let matched: Bound = self.call(operator, vec![left, pattern], true)?;
        Ok(match like.negated {
            true => bound(Expr::Not(Box::new(matched)), PgType::Bool),
            false => matched,
        })
    }

    /// `left op right` for the regular-expression match `op`: `~` or `~*`, and `!~` or `!~*` as their negations. A pattern no rule reads as PostgreSQL does is refused with 0A000 when a row needs it.
    pub(crate) fn bind_regex_match(
        &mut self,
        op: &str,
        left: &Expression,
        right: &Expression,
    ) -> Result<Bound, Unbound> {
        let args: Vec<Bound> = vec![self.bind_expression(left)?, self.bind_expression(right)?];
        let matched: Bound = self.call(op.trim_start_matches('!'), args, true)?;
        Ok(match op.starts_with('!') {
            true => bound(Expr::Not(Box::new(matched)), PgType::Bool),
            false => matched,
        })
    }

    /// `left [NOT] SIMILAR TO pattern [ESCAPE escape]`: `left ~ similar_to_escape(pattern[, escape])`, as PostgreSQL's parser writes it.
    pub(crate) fn bind_similar_to(&mut self, similar: &SimilarToExpr) -> Result<Bound, Unbound> {
        let left: Bound = self.bind_expression(&similar.this)?;
        let mut args: Vec<Bound> = vec![self.bind_expression(&similar.pattern)?];
        if let Some(escape) = &similar.escape {
            args.push(self.bind_expression(escape)?);
        }
        let pattern: Bound = self.call("similar_to_escape", args, false)?;
        let matched: Bound = self.call("~", vec![left, pattern], true)?;
        Ok(match similar.not {
            true => bound(Expr::Not(Box::new(matched)), PgType::Bool),
            false => matched,
        })
    }

    /// `concat(args)` or `concat_ws(separator, args)`: each value of any type written by its output function, NULLs skipped; an untyped argument read as text, and a separator that is not text is refused.
    pub(crate) fn bind_concat(&mut self, op: Op, args: Vec<Bound>) -> Result<Bound, Unbound> {
        let fewest: usize = match op {
            Op::ConcatWs => 2,
            _ => 1,
        };
        if args.len() < fewest {
            return Err(Unbound::Unsupported);
        }
        let mut typed: Vec<Bound> = Vec::with_capacity(args.len());
        for arg in args {
            typed.push(match arg.sql_type.pg_type {
                PgType::Unknown => self.cast_to(arg, plain(PgType::Text))?,
                _ => arg,
            });
        }
        if op == Op::ConcatWs
            && !matches!(typed[0].sql_type.pg_type, PgType::Text | PgType::Varchar)
        {
            return Err(Unbound::Unsupported);
        }
        Ok(bound(Expr::Call(op, typed), PgType::Text))
    }

    /// `format(format, args...)`: a text or `character varying` format, or an untyped one taken as text, and arguments of any type, an untyped one taken as text, as PostgreSQL's `VARIADIC "any"` takes them; a format of another type is refused.
    pub(crate) fn bind_format(&mut self, args: Vec<Bound>) -> Result<Bound, Unbound> {
        if args.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let mut typed: Vec<Bound> = Vec::with_capacity(args.len());
        for arg in args {
            typed.push(match arg.sql_type.pg_type {
                PgType::Unknown => self.cast_to(arg, plain(PgType::Text))?,
                _ => arg,
            });
        }
        if !matches!(typed[0].sql_type.pg_type, PgType::Text | PgType::Varchar) {
            return Err(Unbound::Unsupported);
        }
        Ok(bound(Expr::Call(Op::Format, typed), PgType::Text))
    }
}
