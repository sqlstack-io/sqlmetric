//! `FloatAggregates`: `sum` and `avg` of a `real` or `double precision`, aggregate or window, computed as PostgreSQL 17's `float.c` computes them, where DataFusion answers Infinity for a sum or average that overflows from finite values. `sum` adds as `float8pl`, or `float4pl` in single precision for a `real`, answering a `real`; `avg` accumulates as `float8_accum`, whose sum of squares overflows too, as in `avg` of 1e200 and -1e200; partial states combine as `float8pl` and `float8_combine`. Each refuses with 22003 an overflow from finite values. `DISTINCT` adds the distinct values in PostgreSQL's float order, NaN last and -0 equal to 0, or the reverse for `ORDER BY` the argument `DESC`; an `ORDER BY` is a hard requirement, so the values arrive, and are added, in its order. PostgreSQL has no inverse transition for these, and restarts a window's aggregate when its frame's start moves, so a sliding frame keeps its values and adds them up again, in order, for each row.

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, ListArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Float64Type, Int64Type};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode, TreeNodeRecursion};
use datafusion::common::{DFSchema, DataFusionError, NullEquality, Result, ScalarValue};
use datafusion::logical_expr::expr::{AggregateFunction, WindowFunction};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::function::{AccumulatorArgs, StateFieldsArgs};
use datafusion::logical_expr::utils::{AggregateOrderSensitivity, format_state_name, merge_schema};
use datafusion::logical_expr::{
    Accumulator, AggregateUDF, AggregateUDFImpl, Expr, ExprSchemable, Join, JoinType, LogicalPlan,
    ReversedUDAF, Signature, Volatility, WindowFunctionDefinition,
};
use datafusion::optimizer::AnalyzerRule;
use datafusion::physical_expr::PhysicalSortExpr;

use crate::dev::_helpers::postgres::numeric::refused;
use crate::dev::constants::{AVG, FEATURE_NOT_SUPPORTED, NUMERIC_VALUE_OUT_OF_RANGE, SUM};

/// Computes each `sum` and `avg` of a float with `FloatAggregate`; see the module. It runs before DataFusion's coercion, which would cast a `real` to `double precision` for both, so a `sum` of a `real` answers a `real` that coercion then types the expressions around it by, and a cast the query writes is kept. Each expression keeps its name, and each plan node's columns take the types its expressions now answer; a `sum` of a `real` in a plan holding a `UNION`, `INTERSECT`, `EXCEPT` or recursive `WITH` is refused, see `float_aggregate`.
#[derive(Debug)]
pub(crate) struct FloatAggregates;

impl AnalyzerRule for FloatAggregates {
    fn name(&self) -> &str {
        "sqlmetric_float_aggregates"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        let reals: bool = !combines_rows(&plan)?;
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            let computed: Transformed<LogicalPlan> = plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> = expression
                    .transform_up(|expression: Expr| computed(expression, &schema, reals))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })?;
            computed.map_data(LogicalPlan::recompute_schema)
        })
        .data()
    }
}

/// Whether `plan` holds a `UNION`, an `INTERSECT` or `EXCEPT`, planned as a semi or anti join matching NULLs, or a recursive `WITH`, whose columns keep the types DataFusion planned for them, a `sum` of a `real` among them as `double precision`.
fn combines_rows(plan: &LogicalPlan) -> Result<bool> {
    let mut found: bool = false;
    plan.apply_with_subqueries(|node: &LogicalPlan| {
        found = matches!(
            node,
            LogicalPlan::Union(_)
                | LogicalPlan::RecursiveQuery(_)
                | LogicalPlan::Join(Join {
                    join_type: JoinType::LeftSemi | JoinType::LeftAnti,
                    null_equality: NullEquality::NullEqualsNull,
                    ..
                })
        );
        Ok(match found {
            true => TreeNodeRecursion::Stop,
            false => TreeNodeRecursion::Continue,
        })
    })?;
    Ok(found)
}

/// `expression`, a `sum` or `avg` of one float, aggregate or window, computed by `FloatAggregate` as `float_aggregate` picks it with `reals`; any other as it is, as is one reading a column `schema` lacks, an outer query's in a subquery.
fn computed(expression: Expr, schema: &DFSchema, reals: bool) -> Result<Transformed<Expr>> {
    Ok(match expression {
        Expr::AggregateFunction(AggregateFunction { func, params }) => {
            match float_aggregate(func.name(), &params.args, schema, reals)? {
                Some(func) => {
                    Transformed::yes(Expr::AggregateFunction(AggregateFunction { func, params }))
                }
                None => {
                    Transformed::no(Expr::AggregateFunction(AggregateFunction { func, params }))
                }
            }
        }
        Expr::WindowFunction(window) => {
            let found = match &window.fun {
                WindowFunctionDefinition::AggregateUDF(func) => {
                    float_aggregate(func.name(), &window.params.args, schema, reals)?
                }
                _ => None,
            };
            match found {
                Some(func) => {
                    let mut computed: WindowFunction = *window;
                    computed.fun = WindowFunctionDefinition::AggregateUDF(func);
                    Transformed::yes(Expr::WindowFunction(Box::new(computed)))
                }
                None => Transformed::no(Expr::WindowFunction(window)),
            }
        }
        other => Transformed::no(other),
    })
}

/// The `FloatAggregate` computing `name` over `args`, when `name` is `sum` or `avg` of one float. A `sum` of a `real` is refused unless `reals`: PostgreSQL answers a `real`, which the columns DataFusion planned around it as `double precision` would not keep.
fn float_aggregate(
    name: &str,
    args: &[Expr],
    schema: &DFSchema,
    reals: bool,
) -> Result<Option<Arc<AggregateUDF>>> {
    let average: bool = match name {
        SUM => false,
        AVG => true,
        _ => return Ok(None),
    };
    let [argument] = args else {
        return Ok(None);
    };
    let single: bool = match argument.get_type(schema) {
        Ok(DataType::Float32) if reals || average => true,
        Ok(DataType::Float32) => {
            return Err(refused(
                FEATURE_NOT_SUPPORTED,
                "sqlmetric dev types a sum of a real in a UNION, INTERSECT, EXCEPT or recursive WITH as double precision, where PostgreSQL 17 answers a real; this statement is refused. Cast its argument explicitly, such as sum(x::double precision)".to_string(),
            ));
        }
        Ok(DataType::Float64) => false,
        _ => return Ok(None),
    };
    Ok(Some(Arc::new(AggregateUDF::new_from_impl(
        FloatAggregate {
            signature: Signature::any(1, Volatility::Immutable),
            average,
            single,
            reversed: false,
        },
    ))))
}

/// `sum` or `avg` of a float, as PostgreSQL computes it; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
struct FloatAggregate {
    signature: Signature,
    /// Whether it averages, rather than adds.
    average: bool,
    /// Whether it reads a `real`, which `sum` adds in single precision.
    single: bool,
    /// Whether it reads its values in the reverse of the order its `ORDER BY` asks, as DataFusion reads them when the reverse is the order they arrive in, and adds them in reverse.
    reversed: bool,
}

impl FloatAggregate {
    /// A fresh accumulator, keeping a sliding frame's values when `sliding`, and a `DISTINCT` or reversed aggregate's.
    fn fresh(&self, distinct: bool, sliding: bool) -> FloatAccumulator {
        FloatAccumulator {
            kind: Kind {
                average: self.average,
                single: self.single && !self.average,
            },
            running: Running::default(),
            kept: (distinct || sliding || self.reversed).then(VecDeque::new),
            sliding,
            distinct,
            reversed: self.reversed,
            descending: false,
        }
    }
}

impl AggregateUDFImpl for FloatAggregate {
    fn name(&self) -> &str {
        match self.average {
            true => AVG,
            false => SUM,
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(match self.single && !self.average {
            true => DataType::Float32,
            false => DataType::Float64,
        })
    }

    fn accumulator(&self, acc_args: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        let mut accumulator: FloatAccumulator = self.fresh(acc_args.is_distinct, false);
        accumulator.descending = acc_args
            .order_bys
            .first()
            .is_some_and(|order: &PhysicalSortExpr| order.options.descending)
            != self.reversed;
        Ok(Box::new(accumulator))
    }

    fn create_sliding_accumulator(&self, args: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        Ok(Box::new(self.fresh(args.is_distinct, true)))
    }

    fn order_sensitivity(&self) -> AggregateOrderSensitivity {
        AggregateOrderSensitivity::HardRequirement
    }

    fn reverse_expr(&self) -> ReversedUDAF {
        ReversedUDAF::Reversed(Arc::new(AggregateUDF::new_from_impl(FloatAggregate {
            signature: self.signature.clone(),
            average: self.average,
            single: self.single,
            reversed: !self.reversed,
        })))
    }

    fn state_fields(&self, args: StateFieldsArgs) -> Result<Vec<FieldRef>> {
        if args.is_distinct || self.reversed {
            return Ok(vec![Arc::new(Field::new_list(
                format_state_name(args.name, "kept"),
                Field::new_list_field(DataType::Float64, true),
                true,
            ))]);
        }
        Ok([
            ("count", DataType::Int64),
            ("sum", DataType::Float64),
            ("squares", DataType::Float64),
        ]
        .into_iter()
        .map(|(part, data_type): (&str, DataType)| {
            Arc::new(Field::new(
                format_state_name(args.name, part),
                data_type,
                true,
            ))
        })
        .collect())
    }
}

/// What a `FloatAccumulator` computes.
#[derive(Clone, Copy, Debug)]
struct Kind {
    /// An average, as `float8_accum`, rather than a sum, as `float8pl`.
    average: bool,
    /// A sum of `real`s, added in single precision as `float4pl`.
    single: bool,
}

/// PostgreSQL's transition state: how many values were added, their sum, and, for an average, the sum of their squared differences from the running mean.
#[derive(Clone, Copy, Debug, Default)]
struct Running {
    count: i64,
    sum: f64,
    squares: f64,
}

/// PostgreSQL's float overflow, as an aggregate raises it.
fn overflow() -> DataFusionError {
    refused(
        NUMERIC_VALUE_OUT_OF_RANGE,
        "value out of range: overflow".to_owned(),
    )
}

/// `left + right` as `float8pl` adds, or `float4pl` when `single`: refused when finite values overflow.
fn added(left: f64, right: f64, single: bool) -> Result<f64> {
    let sum: f64 = match single {
        true => f64::from(left as f32 + right as f32),
        false => left + right,
    };
    match sum.is_infinite() && !left.is_infinite() && !right.is_infinite() {
        true => Err(overflow()),
        false => Ok(sum),
    }
}

impl Running {
    /// The state with `value` added, as `float8pl` or `float8_accum` adds it for `kind`.
    fn add(self, value: f64, kind: Kind) -> Result<Self> {
        if !kind.average {
            return Ok(Self {
                count: self.count + 1,
                sum: match self.count == 0 {
                    true => value,
                    false => added(self.sum, value, kind.single)?,
                },
                squares: 0.0,
            });
        }
        let count: i64 = self.count + 1;
        let sum: f64 = self.sum + value;
        let mut squares: f64 = self.squares;
        if self.count > 0 {
            let deviation: f64 = value * count as f64 - sum;
            squares += deviation * deviation / (count as f64 * self.count as f64);
            if sum.is_infinite() || squares.is_infinite() {
                if !self.sum.is_infinite() && !value.is_infinite() {
                    return Err(overflow());
                }
                squares = f64::NAN;
            }
        } else if value.is_nan() || value.is_infinite() {
            squares = f64::NAN;
        }
        Ok(Self {
            count,
            sum,
            squares,
        })
    }

    /// The state combining `self` and `other`, two partial states, as `float8pl` or `float8_combine` combines them for `kind`.
    fn combined(self, other: Self, kind: Kind) -> Result<Self> {
        if other.count == 0 {
            return Ok(self);
        }
        if self.count == 0 {
            return Ok(other);
        }
        let count: i64 = self.count + other.count;
        let sum: f64 = added(self.sum, other.sum, kind.single)?;
        if !kind.average {
            return Ok(Self {
                count,
                sum,
                squares: 0.0,
            });
        }
        let (left, right): (f64, f64) = (self.count as f64, other.count as f64);
        let difference: f64 = self.sum / left - other.sum / right;
        let squares: f64 =
            self.squares + other.squares + left * right * difference * difference / count as f64;
        if squares.is_infinite() && !self.squares.is_infinite() && !other.squares.is_infinite() {
            return Err(overflow());
        }
        Ok(Self {
            count,
            sum,
            squares,
        })
    }

    /// The aggregate's answer: NULL over no values, else the sum, a `real` when `kind` adds them, or the average.
    fn answer(self, kind: Kind) -> ScalarValue {
        match (self.count == 0, kind.average, kind.single) {
            (true, _, true) => ScalarValue::Float32(None),
            (true, _, false) => ScalarValue::Float64(None),
            (false, true, _) => ScalarValue::Float64(Some(self.sum / self.count as f64)),
            (false, false, true) => ScalarValue::Float32(Some(self.sum as f32)),
            (false, false, false) => ScalarValue::Float64(Some(self.sum)),
        }
    }
}

/// How PostgreSQL orders two floats: NaN equal to itself and after every other value, -0 equal to 0.
fn float_order(left: &f64, right: &f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => left.partial_cmp(right).unwrap_or(Ordering::Equal),
    }
}

/// A float `sum` or `avg`'s accumulator: its running state, and the values it keeps, for `DISTINCT`, a sliding frame or a reversed order, which it adds up when it answers.
#[derive(Debug)]
struct FloatAccumulator {
    kind: Kind,
    running: Running,
    kept: Option<VecDeque<f64>>,
    sliding: bool,
    distinct: bool,
    reversed: bool,
    /// Whether `DISTINCT` adds its values in descending order, as `ORDER BY` the argument `DESC` asks.
    descending: bool,
}

impl FloatAccumulator {
    /// The state of the values it keeps, added in order, or in reverse when `reversed`, a sliding frame's too, or in PostgreSQL's float order without repeats for `DISTINCT`, reversed when `descending`; the running state when it keeps none.
    fn state_of_kept(&self) -> Result<Running> {
        let Some(kept) = &self.kept else {
            return Ok(self.running);
        };
        let mut values: Vec<f64> = kept.iter().copied().collect();
        if self.reversed && !self.distinct {
            values.reverse();
        }
        if self.distinct && !self.sliding {
            values.sort_by(float_order);
            values.dedup_by(|later: &mut f64, earlier: &mut f64| {
                float_order(later, earlier) == Ordering::Equal
            });
            if self.descending {
                values.reverse();
            }
        }
        let mut running: Running = Running::default();
        for value in values {
            running = running.add(value, self.kind)?;
        }
        Ok(running)
    }
}

/// The non-NULL floats of `values`, read as `double precision`s.
fn floats(values: &ArrayRef) -> Result<Vec<f64>> {
    let read: ArrayRef = cast(values, &DataType::Float64)?;
    Ok(read
        .as_primitive::<Float64Type>()
        .iter()
        .flatten()
        .collect())
}

impl Accumulator for FloatAccumulator {
    fn update_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        let added: Vec<f64> = floats(&values[0])?;
        match &mut self.kept {
            Some(kept) => kept.extend(added),
            None => {
                for value in added {
                    self.running = self.running.add(value, self.kind)?;
                }
            }
        }
        Ok(())
    }

    fn retract_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        let leaving: usize = floats(&values[0])?.len();
        if let Some(kept) = &mut self.kept {
            kept.drain(..leaving.min(kept.len()));
        }
        Ok(())
    }

    fn supports_retract_batch(&self) -> bool {
        self.sliding
    }

    fn evaluate(&mut self) -> Result<ScalarValue> {
        Ok(self.state_of_kept()?.answer(self.kind))
    }

    fn size(&self) -> usize {
        size_of_val(self)
            + self
                .kept
                .as_ref()
                .map_or(0, |kept: &VecDeque<f64>| kept.capacity() * size_of::<f64>())
    }

    fn state(&mut self) -> Result<Vec<ScalarValue>> {
        if let (Some(kept), false) = (&self.kept, self.sliding) {
            let values: Vec<Option<f64>> = kept.iter().copied().map(Some).collect();
            let list: ListArray =
                ListArray::from_iter_primitive::<Float64Type, _, _>(vec![Some(values)]);
            return Ok(vec![ScalarValue::List(Arc::new(list))]);
        }
        let running: Running = self.state_of_kept()?;
        Ok(vec![
            ScalarValue::Int64(Some(running.count)),
            ScalarValue::Float64(Some(running.sum)),
            ScalarValue::Float64(Some(running.squares)),
        ])
    }

    fn merge_batch(&mut self, states: &[ArrayRef]) -> Result<()> {
        if let Some(kept) = &mut self.kept {
            let lists = states[0].as_list::<i32>();
            for row in 0..lists.len() {
                if lists.is_valid(row) {
                    kept.extend(floats(&lists.value(row))?);
                }
            }
            return Ok(());
        }
        let [counts, sums, squares] = states else {
            return Err(DataFusionError::Internal(
                "a float sum or avg merges three states".to_owned(),
            ));
        };
        let (counts, sums, squares) = (
            counts.as_primitive::<Int64Type>(),
            sums.as_primitive::<Float64Type>(),
            squares.as_primitive::<Float64Type>(),
        );
        for row in 0..counts.len() {
            let partial: Running = Running {
                count: counts.value(row),
                sum: sums.value(row),
                squares: squares.value(row),
            };
            self.running = self.running.combined(partial, self.kind)?;
        }
        Ok(())
    }
}
