//! `SingleValue`: the aggregate a correlated scalar subquery's one column is taken through, so DataFusion decorrelates it, answering the value of a row it saw with how many it saw; and `SingleRow`, which reads that answer on the outer row: NULL over no row, the row's value over one, and over more a failure, as PostgreSQL fails a subquery used as an expression that returns more than one row for the outer row that reads it.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, StructArray, UInt64Array};
use datafusion::arrow::compute::{is_null, nullif};
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Fields};
use datafusion::common::cast::{as_struct_array, as_uint64_array};
use datafusion::common::{DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::function::{AccumulatorArgs, StateFieldsArgs};
use datafusion::logical_expr::utils::format_state_name;
use datafusion::logical_expr::{
    Accumulator, AggregateUDFImpl, ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature,
    Volatility,
};

use crate::dev::constants::{SINGLE_ROW, SINGLE_VALUE};

/// The aggregate `SINGLE_VALUE(column)`, of the module: a struct of a row's value and the number of rows.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct SingleValue {
    signature: Signature,
}

impl SingleValue {
    /// The aggregate, taking a column of any type.
    pub(crate) fn new() -> Self {
        Self {
            signature: Signature::any(1, Volatility::Immutable),
        }
    }
}

/// The struct `SingleValue` answers for a column of `value` type: the value, then the number of rows.
fn answer_fields(value: &DataType) -> Fields {
    Fields::from(vec![
        Field::new("value", value.clone(), true),
        Field::new("rows", DataType::UInt64, false),
    ])
}

/// The function `SINGLE_ROW(answer)`, of the module, failing with `too_many` where an answer counts more than one row.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct SingleRow {
    signature: Signature,
    too_many: &'static str,
}

impl SingleRow {
    /// The function, failing with `too_many`.
    pub(crate) fn new(too_many: &'static str) -> Self {
        Self {
            signature: Signature::any(1, Volatility::Immutable),
            too_many,
        }
    }
}

impl ScalarUDFImpl for SingleRow {
    fn name(&self) -> &str {
        SINGLE_ROW
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        if let Some(DataType::Struct(fields)) = arg_types.first()
            && let [value, _rows] = fields.as_ref()
        {
            return Ok(value.data_type().clone());
        }
        Err(DataFusionError::Plan(format!(
            "{SINGLE_ROW}() takes the answer of {SINGLE_VALUE}()"
        )))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let answers: ArrayRef = args.args[0].to_array(args.number_rows)?;
        let answers: &StructArray = as_struct_array(&answers)?;
        let rows: &UInt64Array = as_uint64_array(answers.column(1))?;
        if (0..answers.len()).any(|row: usize| answers.is_valid(row) && rows.value(row) > 1) {
            return Err(DataFusionError::Execution(self.too_many.to_string()));
        }
        let values: &ArrayRef = answers.column(0);
        Ok(ColumnarValue::Array(if answers.null_count() == 0 {
            Arc::clone(values)
        } else {
            nullif(values, &is_null(answers)?)?
        }))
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
            .map(|value: &DataType| DataType::Struct(answer_fields(value)))
            .ok_or_else(|| DataFusionError::Plan(format!("{SINGLE_VALUE}() takes one column")))
    }

    fn accumulator(&self, acc_args: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        let value: DataType = acc_args.exprs[0].data_type(acc_args.schema)?;
        Ok(Box::new(OneRow {
            value: ScalarValue::try_from(&value)?,
            rows: 0,
            fields: answer_fields(&value),
        }))
    }

    fn state_fields(&self, args: StateFieldsArgs) -> Result<Vec<FieldRef>> {
        Ok(vec![
            Arc::new(
                args.input_fields[0]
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

/// The value of the first row seen, how many rows were seen, and the fields of the struct answering both.
#[derive(Debug)]
struct OneRow {
    value: ScalarValue,
    rows: u64,
    fields: Fields,
}

impl OneRow {
    /// Counts `rows` more rows, keeping `value` when they are the first.
    fn seen(&mut self, rows: u64, value: impl FnOnce() -> Result<ScalarValue>) -> Result<()> {
        if rows == 0 {
            return Ok(());
        }
        if self.rows == 0 {
            self.value = value()?;
        }
        self.rows += rows;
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
        Ok(ScalarValue::Struct(Arc::new(StructArray::try_new(
            self.fields.clone(),
            vec![
                self.value.to_array()?,
                ScalarValue::UInt64(Some(self.rows)).to_array()?,
            ],
            None,
        )?)))
    }

    fn size(&self) -> usize {
        size_of_val(self) + self.value.size() - size_of_val(&self.value) + self.fields.size()
    }
}
