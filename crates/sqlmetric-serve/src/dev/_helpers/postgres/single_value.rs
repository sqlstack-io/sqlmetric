//! `SingleValue`: the aggregate a correlated scalar subquery's one column is taken through, so DataFusion decorrelates it: its value over no row is NULL and over one row that row's, and a second row fails as PostgreSQL fails a subquery used as an expression that returns more than one.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, UInt64Array};
use datafusion::arrow::datatypes::{DataType, Field, FieldRef};
use datafusion::common::cast::as_uint64_array;
use datafusion::common::{DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::function::{AccumulatorArgs, StateFieldsArgs};
use datafusion::logical_expr::utils::format_state_name;
use datafusion::logical_expr::{Accumulator, AggregateUDFImpl, Signature, Volatility};

use crate::dev::constants::SINGLE_VALUE;

/// The aggregate `SINGLE_VALUE(column)`, of the module.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct SingleValue {
    signature: Signature,
    too_many: &'static str,
}

impl SingleValue {
    /// The aggregate, taking a column of any type and failing with `too_many` on a second row.
    pub(crate) fn new(too_many: &'static str) -> Self {
        Self {
            signature: Signature::any(1, Volatility::Immutable),
            too_many,
        }
    }
}

impl AggregateUDFImpl for SingleValue {
    fn name(&self) -> &str {
        SINGLE_VALUE
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        arg_types
            .first()
            .cloned()
            .ok_or_else(|| DataFusionError::Plan(format!("{SINGLE_VALUE}() takes one column")))
    }

    fn accumulator(&self, acc_args: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        Ok(Box::new(OneRow {
            value: ScalarValue::try_from(acc_args.return_field.data_type())?,
            rows: 0,
            too_many: self.too_many,
        }))
    }

    fn state_fields(&self, args: StateFieldsArgs) -> Result<Vec<FieldRef>> {
        Ok(vec![
            Arc::new(
                args.return_field
                    .as_ref()
                    .clone()
                    .with_name(format_state_name(args.name, "value"))
                    .with_nullable(true),
            ),
            Arc::new(Field::new(
                format_state_name(args.name, "rows"),
                DataType::UInt64,
                false,
            )),
        ])
    }
}

/// The value of the one row seen, how many rows were seen, and the failure for a second.
#[derive(Debug)]
struct OneRow {
    value: ScalarValue,
    rows: u64,
    too_many: &'static str,
}

impl OneRow {
    /// Counts `rows` more rows, `value` the last; fails once two are counted.
    fn seen(&mut self, rows: u64, value: impl FnOnce() -> Result<ScalarValue>) -> Result<()> {
        if rows == 0 {
            return Ok(());
        }
        self.rows += rows;
        if self.rows > 1 {
            return Err(DataFusionError::Execution(self.too_many.to_string()));
        }
        self.value = value()?;
        Ok(())
    }
}

impl Accumulator for OneRow {
    fn update_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        let Some(column) = values.first() else {
            return Ok(());
        };
        for row in 0..column.len() {
            self.seen(1, || ScalarValue::try_from_array(column, row))?;
        }
        Ok(())
    }

    fn merge_batch(&mut self, states: &[ArrayRef]) -> Result<()> {
        let (Some(values), Some(counts)) = (states.first(), states.get(1)) else {
            return Ok(());
        };
        let counts: &UInt64Array = as_uint64_array(counts)?;
        for row in 0..counts.len() {
            self.seen(counts.value(row), || {
                ScalarValue::try_from_array(values, row)
            })?;
        }
        Ok(())
    }

    fn state(&mut self) -> Result<Vec<ScalarValue>> {
        Ok(vec![
            self.value.clone(),
            ScalarValue::UInt64(Some(self.rows)),
        ])
    }

    fn evaluate(&mut self) -> Result<ScalarValue> {
        Ok(self.value.clone())
    }

    fn size(&self) -> usize {
        size_of_val(self) + self.value.size() - size_of_val(&self.value)
    }
}
