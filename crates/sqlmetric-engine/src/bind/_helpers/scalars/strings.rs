//! The text operators PostgreSQL resolves apart from its catalog's plain forms: `||` with a value of another type, `LIKE` and `ILIKE` with their `ESCAPE`, `concat` and `concat_ws` over values of any type, and `format` over a format and values of any type.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::operators::models::LikeOp;

use crate::bind::_helpers::scalars::expressions::{bound, plain};
use crate::bind::models::{Binder, Bound, Expr, Op, Unbound};
use crate::constants::MAX_LIKE_WILDCARDS;
use crate::values::models::{PgType, Value};

/// Whether `operand` is text, `character varying` or untyped, which `||` takes as text.
fn textual(operand: &Bound) -> bool {
    matches!(
        operand.sql_type.pg_type,
        PgType::Text | PgType::Varchar | PgType::Unknown
    )
}

impl Binder<'_> {
    /// `left || right`: two texts joined, or a text and a value of another type cast to text, as PostgreSQL's `textanycat` and `anytextcat` cast it; two values of other types fall back, as does a `"char"`, which PostgreSQL finds ambiguous, and a catalog type, which may be an array PostgreSQL appends to.
    pub(crate) fn bind_text_concat(
        &mut self,
        left: &Expression,
        right: &Expression,
    ) -> Result<Bound, Unbound> {
        let left: Bound = self.bind_expression(left)?;
        let right: Bound = self.bind_expression(right)?;
        let text = plain(PgType::Text);
        if [&left, &right]
            .iter()
            .any(|operand| matches!(operand.sql_type.pg_type, PgType::Char | PgType::Catalog(_)))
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

    /// `left [NOT] LIKE right [ESCAPE escape]`, or `ILIKE` when `insensitive`: the pattern rewritten by `like_escape` when it has an escape; a quantified `LIKE ANY` falls back, as does a constant pattern with more wildcards than the matcher recurses through.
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

    /// `concat(args)` or `concat_ws(separator, args)`: each value of any type written by its output function, NULLs skipped; an untyped argument read as text, and a separator that is not text falls back.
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

    /// `format(format, args...)`: a text or `character varying` format, or an untyped one taken as text, and arguments of any type, an untyped one taken as text, as PostgreSQL's `VARIADIC "any"` takes them; a format of another type falls back.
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
