//! Dev's `numeric` encoder: the binary `numeric` it writes from each value's text, and the rows it writes for a marked column, each with its own display scale, and NULL intervals.

use std::sync::Arc;

use pgwire::api::Type;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo};
use pgwire::messages::data::DataRow;

use crate::dev::_helpers::postgres::numeric_encoder::{encoded_row, numeric_binary};

use test_types::NumericBinaryTestCase;

#[path = "test_types.rs"]
mod test_types;

#[test]
fn given_numeric_text_when_written_as_binary_then_it_is_postgresql_binary_numeric() {
    let test_cases = [
        NumericBinaryTestCase {
            description: "7.0 / 2 at its 16 places is the digits 3 and 5000, weight 0, scale 16",
            text: "3.5000000000000000",
            expected: Some(&[0, 2, 0, 0, 0, 0, 0, 16, 0, 3, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "5 / 100000.0 at 24 places is one digit, 5000, two groups below the point",
            text: "0.000050000000000000000000",
            expected: Some(&[0, 1, 0xff, 0xfe, 0, 0, 0, 24, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "a negative number carries the sign 0x4000 and keeps its two places",
            text: "-12.50",
            expected: Some(&[0, 2, 0, 0, 0x40, 0, 0, 2, 0, 12, 0x13, 0x88]),
        },
        NumericBinaryTestCase {
            description: "(100000 / 3) * 3 groups its whole part from the point and drops no fraction digit",
            text: "99999.999999999999",
            expected: Some(&[
                0, 5, 0, 1, 0, 0, 0, 12, 0, 9, 0x27, 0x0f, 0x27, 0x0f, 0x27, 0x0f, 0x27, 0x0f,
            ]),
        },
        NumericBinaryTestCase {
            description: "trailing zero groups of a whole number are dropped, and its weight kept",
            text: "100000",
            expected: Some(&[0, 1, 0, 1, 0, 0, 0, 0, 0, 10]),
        },
        NumericBinaryTestCase {
            description: "zero at two places has no digits and a positive sign",
            text: "0.00",
            expected: Some(&[0, 0, 0, 0, 0, 0, 0, 2]),
        },
        NumericBinaryTestCase {
            description: "text that is no number is not written",
            text: "1e5",
            expected: None,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            numeric_binary(test_case.text).as_deref(),
            test_case.expected,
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
    let values: [(Option<&str>, &str, bool); 3] = [
        (Some("1.5000000000000000"), "3/2", false),
        (Some("33333.333333333333"), "100000/3", false),
        (None, "null", true),
    ];
    let written: Vec<Vec<u8>> = values
        .iter()
        .map(|(ratio, label, gap_is_null)| {
            let mut encoder: DataRowEncoder = DataRowEncoder::new(Arc::clone(&fields));
            encoder.encode_field(ratio).expect("the ratio encodes");
            encoder.encode_field(label).expect("the label encodes");
            encoder.encode_field(&"00:00:00").expect("the gap encodes");
            let row: DataRow = encoder.take_row();
            encoded_row(row, &[true, false, false], &[false, false, *gap_is_null])
                .expect("the row is written")
                .data
                .to_vec()
        })
        .collect();
    let cell = |bytes: Option<&[u8]>| match bytes {
        Some(bytes) => {
            let mut cell: Vec<u8> = (i32::try_from(bytes.len()).expect("a short cell"))
                .to_be_bytes()
                .to_vec();
            cell.extend_from_slice(bytes);
            cell
        }
        None => (-1_i32).to_be_bytes().to_vec(),
    };
    let row = |cells: [Option<&[u8]>; 3]| cells.into_iter().flat_map(cell).collect::<Vec<u8>>();
    assert_eq!(
        written,
        vec![
            row([
                Some(&[0, 2, 0, 0, 0, 0, 0, 16, 0, 1, 0x13, 0x88]),
                Some(b"3/2"),
                Some(b"00:00:00"),
            ]),
            row([
                Some(&[
                    0, 5, 0, 1, 0, 0, 0, 12, 0, 3, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05
                ]),
                Some(b"100000/3"),
                Some(b"00:00:00"),
            ]),
            row([None, Some(b"null"), None]),
        ],
        "each row's binary numeric carries its own display scale, 16 and then 12; a NULL numeric stays NULL, and a NULL interval arrow-pg wrote as 00:00:00 is written as NULL"
    );
}
