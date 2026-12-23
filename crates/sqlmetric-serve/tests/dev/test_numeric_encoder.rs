//! Dev's `numeric` encoder: the binary `numeric` it writes from each value's text, and the rows it writes for a marked column, each with its own display scale, and NULL intervals.

use std::sync::Arc;

use pgwire::api::Type;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo};
use pgwire::messages::data::DataRow;

use crate::dev::_helpers::postgres::numeric_encoder::{encoded_row, numeric_binary};

use test_types::{NumericBinaryTestCase, NumericRowTestCase};

#[path = "test_types.rs"]
mod test_types;

#[test]
fn given_numeric_text_when_written_as_binary_then_it_is_postgresql_binary_numeric() {
    let test_cases = [
        NumericBinaryTestCase {
            description: "7.0 / 2 at its 16 places is the digits 3 and 5000, weight 0, scale 16",
            text: "3.5000000000000000",
            expected_bytes: Some(&[0, 2, 0, 0, 0, 0, 0, 16, 0, 3, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "5 / 100000.0 at 24 places is one digit, 5000, two groups below the point",
            text: "0.000050000000000000000000",
            expected_bytes: Some(&[0, 1, 0xff, 0xfe, 0, 0, 0, 24, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "a negative number carries the sign 0x4000 and keeps its two places",
            text: "-12.50",
            expected_bytes: Some(&[0, 2, 0, 0, 0x40, 0, 0, 2, 0, 12, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "(100000 / 3) * 3 groups its whole part from the point and drops no fraction digit",
            text: "99999.999999999999",
            expected_bytes: Some(&[
                0, 5, 0, 1, 0, 0, 0, 12, 0, 9, 0x27, 0x0f, 0x27, 0x0f, 0x27, 0x0f, 0x27, 0x0f,
            ]),
        },
        NumericBinaryTestCase {
            description: "trailing zero groups of a whole number are dropped, and its weight kept",
            text: "100000",
            expected_bytes: Some(&[0, 1, 0, 1, 0, 0, 0, 0, 0, 10]),
        },
        NumericBinaryTestCase {
            description: "zero at two places has no digits and a positive sign",
            text: "0.00",
            expected_bytes: Some(&[0, 0, 0, 0, 0, 0, 0, 2]),
        },
        NumericBinaryTestCase {
            description: "text that is no number is not written",
            text: "1e5",
            expected_bytes: None,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            numeric_binary(test_case.text.as_bytes()).as_deref(),
            test_case.expected_bytes,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_marked_binary_column_when_its_rows_are_written_then_each_row_keeps_its_scale_and_null_stays_null()
 {
    let fields: Arc<Vec<FieldInfo>> = Arc::new(vec![
        FieldInfo::new(
            "ratio".to_owned(),
            None,
            None,
            Type::TEXT,
            FieldFormat::Binary,
        ),
        FieldInfo::new(
            "label".to_owned(),
            None,
            None,
            Type::TEXT,
            FieldFormat::Binary,
        ),
        FieldInfo::new(
            "gap".to_owned(),
            None,
            None,
            Type::TEXT,
            FieldFormat::Binary,
        ),
    ]);
    let test_cases = [
        NumericRowTestCase {
            description: "3 / 2 is written at its display scale 16",
            ratio: Some("1.5000000000000000"),
            label: "3/2",
            null_interval: false,
            expected_data: &[
                0, 0, 0, 12, 0, 2, 0, 0, 0, 0, 0, 16, 0, 1, 19, 136, 0, 0, 0, 3, 51, 47, 50, 0, 0,
                0, 8, 48, 48, 58, 48, 48, 58, 48, 48,
            ],
        },
        NumericRowTestCase {
            description: "100000 / 3 in the same column is written at its own display scale 12",
            ratio: Some("33333.333333333333"),
            label: "100000/3",
            null_interval: false,
            expected_data: &[
                0, 0, 0, 18, 0, 5, 0, 1, 0, 0, 0, 12, 0, 3, 13, 5, 13, 5, 13, 5, 13, 5, 0, 0, 0, 8,
                49, 48, 48, 48, 48, 48, 47, 51, 0, 0, 0, 8, 48, 48, 58, 48, 48, 58, 48, 48,
            ],
        },
        NumericRowTestCase {
            description: "a NULL numeric stays NULL, and a NULL interval arrow-pg wrote as 00:00:00 is written as NULL",
            ratio: None,
            label: "null",
            null_interval: true,
            expected_data: &[
                255, 255, 255, 255, 0, 0, 0, 4, 110, 117, 108, 108, 255, 255, 255, 255,
            ],
        },
    ];
    for test_case in test_cases {
        let mut encoder: DataRowEncoder = DataRowEncoder::new(Arc::clone(&fields));
        encoder
            .encode_field(&test_case.ratio)
            .expect("the ratio encodes");
        encoder
            .encode_field(&test_case.label)
            .expect("the label encodes");
        encoder.encode_field(&"00:00:00").expect("the gap encodes");
        let written: Vec<u8> = encoded_row(
            encoder.take_row(),
            &[true, false, false],
            &[false, false, test_case.null_interval],
        )
        .expect("the row is written")
        .data
        .to_vec();
        assert_eq!(
            written, test_case.expected_data,
            "{}",
            test_case.description
        );
    }
}
