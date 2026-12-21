//! `RegprocByName`: matches a function's oid against a `regproc` column of `pg_catalog`, as in Npgsql's `pg_proc.oid = a.typreceive`, by the function's name, because the bundled catalog holds each `regproc` as that name.

use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DFSchemaRef, ExprSchema, Result};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{BinaryExpr, Expr, Join, LogicalPlan, Operator};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::constants::{FUNCTION_NAME, OID_COLUMN, REGPROC_COLUMNS};

/// Rewrites each equality between a relation's `oid`, where that relation names functions in `proname`, and one of `REGPROC_COLUMNS` into one between `proname` and that column, which PostgreSQL answers alike, since a `regproc` prints as its function's name. Other text columns are left as written, so a cast a query writes keeps its meaning. A name PostgreSQL qualifies, an overloaded function's such as `pg_catalog.avg`, matches no `proname`.
#[derive(Debug)]
pub(crate) struct RegprocByName;

impl AnalyzerRule for RegprocByName {
    fn name(&self) -> &str {
        "sqlmetric_regproc_by_name"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let inputs: Vec<DFSchemaRef> = plan
                .inputs()
                .iter()
                .map(|input: &&LogicalPlan| Arc::clone(input.schema()))
                .collect();
            let plan: LogicalPlan = match plan {
                LogicalPlan::Join(join) => {
                    let on: Vec<(Expr, Expr)> = join
                        .on
                        .iter()
                        .map(|(left, right)| {
                            Ok(by_name(left, right, &inputs)?
                                .unwrap_or_else(|| (left.clone(), right.clone())))
                        })
                        .collect::<Result<Vec<(Expr, Expr)>>>()?;
                    LogicalPlan::Join(Join { on, ..join })
                }
                other => other,
            };
            let names: NamePreserver = NamePreserver::new(&plan);
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| match expression {
                        Expr::BinaryExpr(BinaryExpr {
                            left,
                            op: Operator::Eq,
                            right,
                        }) => Ok(match by_name(&left, &right, &inputs)? {
                            Some((left, right)) => Transformed::yes(left.eq(right)),
                            None => Transformed::no(Expr::BinaryExpr(BinaryExpr {
                                left,
                                op: Operator::Eq,
                                right,
                            })),
                        }),
                        other => Ok(Transformed::no(other)),
                    })?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `left` and `right` with the function's oid on one side replaced by its `proname` and the cast around the `regproc` column on the other side removed, when they compare the two.
fn by_name(left: &Expr, right: &Expr, inputs: &[DFSchemaRef]) -> Result<Option<(Expr, Expr)>> {
    if let (Some(name), Some(text)) = (proname_of(left, inputs), text_column(right, inputs)?) {
        return Ok(Some((name, text)));
    }
    Ok(
        match (text_column(left, inputs)?, proname_of(right, inputs)) {
            (Some(text), Some(name)) => Some((text, name)),
            _ => None,
        },
    )
}

/// The `proname` column beside `expression`, when `expression` is an `oid` column of a relation that has one.
fn proname_of(expression: &Expr, inputs: &[DFSchemaRef]) -> Option<Expr> {
    let Expr::Column(column) = expression else {
        return None;
    };
    if column.name != OID_COLUMN {
        return None;
    }
    let name: Column = Column::new(column.relation.clone(), FUNCTION_NAME);
    inputs
        .iter()
        .any(|schema: &DFSchemaRef| schema.has_column(&name))
        .then_some(Expr::Column(name))
}

/// `expression`'s column without the cast around it, when the column is one of `REGPROC_COLUMNS` and holds text; casting a `regproc` to an integer means its function's oid.
fn text_column(expression: &Expr, inputs: &[DFSchemaRef]) -> Result<Option<Expr>> {
    let column: &Expr = match expression {
        Expr::Cast(cast) => cast.expr.as_ref(),
        other => other,
    };
    let Expr::Column(name) = column else {
        return Ok(None);
    };
    if !REGPROC_COLUMNS.contains(&name.name.as_str()) {
        return Ok(None);
    }
    let Some(schema) = inputs
        .iter()
        .find(|schema: &&DFSchemaRef| schema.has_column(name))
    else {
        return Ok(None);
    };
    let text: bool = matches!(
        schema.field_from_column(name)?.data_type(),
        DataType::Utf8 | DataType::Utf8View | DataType::LargeUtf8
    );
    Ok(text.then(|| column.clone()))
}
