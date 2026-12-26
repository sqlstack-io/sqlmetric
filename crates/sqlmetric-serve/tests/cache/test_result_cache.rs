//! The result cache: what it keeps, for how long, and how often it computes.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use duckdb::arrow::array::RecordBatch;
use duckdb::arrow::datatypes::SchemaRef;
use sqlmetric_serve::cache::main::cache_key::cache_key;
use sqlmetric_serve::cache::main::cached_answer::cached_answer;
use sqlmetric_serve::cache::models::ResultCache;

use crate::helpers::{answer, answer_path, answer_size, cache_in, kept, keys_of};
use crate::test_types::{
    ComputeTestCase, DamagedAnswerTestCase, EvictionTestCase, FlightTestCase, ForeignFileTestCase,
    KeyTestCase,
};

#[test]
fn given_an_answer_when_asked_twice_then_it_is_computed_as_its_ttl_and_keep_allow() {
    let test_cases = [
        ComputeTestCase {
            description: "a kept answer without a ttl is read back",
            ttl: None,
            keep: true,
            expected_computes: 1,
        },
        ComputeTestCase {
            description: "a kept answer within its ttl is read back",
            ttl: Some(Duration::from_secs(3600)),
            keep: true,
            expected_computes: 1,
        },
        ComputeTestCase {
            description: "an answer past its ttl is computed again",
            ttl: Some(Duration::ZERO),
            keep: true,
            expected_computes: 2,
        },
        ComputeTestCase {
            description: "an answer read while the data changed is not kept",
            ttl: None,
            keep: false,
            expected_computes: 2,
        },
    ];
    for test_case in test_cases {
        let dir = tempfile::tempdir().expect("cache directory");
        let cache: ResultCache = cache_in(dir.path(), u64::MAX, test_case.ttl);
        let expected: RecordBatch = answer(7);
        let schema: SchemaRef = expected.schema();
        let computes = AtomicUsize::new(0);
        let answers: Vec<RecordBatch> = (0..2)
            .map(|_| {
                cached_answer(&cache, &cache_key(&["key"]), &schema, || {
                    computes.fetch_add(1, Ordering::SeqCst);
                    Ok::<_, String>((answer(7), test_case.keep))
                })
                .expect("answered")
                .0
            })
            .collect();
        assert_eq!(
            (computes.load(Ordering::SeqCst), answers),
            (
                test_case.expected_computes,
                vec![expected.clone(), expected]
            ),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_callers_asking_one_key_at_once_when_answering_then_it_is_computed_once() {
    let test_cases = [
        FlightTestCase {
            description: "one caller computes",
            callers: 1,
            expected_computes: 1,
        },
        FlightTestCase {
            description: "eight callers at once wait for the first",
            callers: 8,
            expected_computes: 1,
        },
    ];
    for test_case in test_cases {
        let dir = tempfile::tempdir().expect("cache directory");
        let cache: Arc<ResultCache> = Arc::new(cache_in(dir.path(), u64::MAX, None));
        let computes: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let schema: SchemaRef = answer(1).schema();
        let callers: Vec<std::thread::JoinHandle<RecordBatch>> = (0..test_case.callers)
            .map(|_| {
                let (cache, computes, schema) = (
                    Arc::clone(&cache),
                    Arc::clone(&computes),
                    Arc::clone(&schema),
                );
                std::thread::spawn(move || {
                    cached_answer(&cache, &cache_key(&["shared"]), &schema, || {
                        computes.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(200));
                        Ok::<_, String>((answer(1), true))
                    })
                    .expect("answered")
                    .0
                })
            })
            .collect();
        let answers: Vec<RecordBatch> = callers
            .into_iter()
            .map(|caller| caller.join().expect("caller finishes"))
            .collect();
        assert_eq!(
            (computes.load(Ordering::SeqCst), answers),
            (
                test_case.expected_computes,
                vec![answer(1); test_case.callers]
            ),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_full_cache_when_keeping_another_answer_then_the_least_recently_read_goes() {
    let test_cases = [
        EvictionTestCase {
            description: "the oldest answer goes when none is read again",
            asks: &[("a", 1), ("b", 2), ("c", 3)],
            room_halves: 5,
            expected_kept: &["b", "c"],
        },
        EvictionTestCase {
            description: "reading the oldest answer again keeps it, and the next goes",
            asks: &[("a", 1), ("b", 2), ("a", 1), ("c", 3)],
            room_halves: 5,
            expected_kept: &["a", "c"],
        },
    ];
    let size: u64 = answer_size();
    for test_case in test_cases {
        let dir = tempfile::tempdir().expect("cache directory");
        let cache: ResultCache = cache_in(dir.path(), size * test_case.room_halves / 2, None);
        let schema: SchemaRef = answer(1).schema();
        for (key, seed) in test_case.asks {
            std::thread::sleep(Duration::from_millis(20));
            cached_answer(&cache, &cache_key(&[key]), &schema, || {
                Ok::<_, String>((answer(*seed), true))
            })
            .expect("answered");
        }
        assert_eq!(
            kept(dir.path()),
            keys_of(test_case.expected_kept),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_parts_when_keying_then_only_the_same_parts_in_order_share_a_key() {
    let test_cases = [
        KeyTestCase {
            description: "the same parts share a key",
            left: &["ab", "c"],
            right: &["ab", "c"],
            expected_same: true,
        },
        KeyTestCase {
            description: "the same text split differently does not",
            left: &["ab", "c"],
            right: &["a", "bc"],
            expected_same: false,
        },
        KeyTestCase {
            description: "the same parts in another order do not",
            left: &["ab", "c"],
            right: &["c", "ab"],
            expected_same: false,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            cache_key(test_case.left) == cache_key(test_case.right),
            test_case.expected_same,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_other_files_in_the_cache_directory_when_evicting_then_they_stay() {
    let test_cases = [ForeignFileTestCase {
        description: "a Parquet export, a key-like Parquet file and a text file",
        names: &[
            "orders_export.parquet",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.parquet",
            "notes.txt",
        ],
        expected_present: true,
    }];
    for test_case in test_cases {
        let dir = tempfile::tempdir().expect("cache directory");
        for name in test_case.names {
            std::fs::write(dir.path().join(name), vec![0_u8; 4096]).expect("write a file");
        }
        let cache: ResultCache = cache_in(dir.path(), 1, None);
        let schema: SchemaRef = answer(1).schema();
        cached_answer(&cache, &cache_key(&["kept"]), &schema, || {
            Ok::<_, String>((answer(1), true))
        })
        .expect("answered");
        let present: Vec<bool> = test_case
            .names
            .iter()
            .map(|name| dir.path().join(name).exists())
            .collect();
        assert_eq!(
            (present, kept(dir.path())),
            (
                vec![test_case.expected_present; test_case.names.len()],
                Vec::<String>::new()
            ),
            "{}: other files stay and the cache's own answer, over the limit, goes",
            test_case.description
        );
    }
}

#[test]
fn given_a_damaged_answer_file_when_asked_then_the_answer_is_computed_once_and_replaced() {
    let test_cases = [
        DamagedAnswerTestCase {
            description: "an empty file, as a crash can leave",
            contents: b"",
            expected_computes: 1,
            expected_problem: true,
        },
        DamagedAnswerTestCase {
            description: "a file that is not Parquet",
            contents: b"not parquet at all",
            expected_computes: 1,
            expected_problem: true,
        },
    ];
    for test_case in test_cases {
        let dir = tempfile::tempdir().expect("cache directory");
        let cache: ResultCache = cache_in(dir.path(), u64::MAX, None);
        std::fs::write(answer_path(dir.path(), "damaged"), test_case.contents)
            .expect("write the damaged file");
        let schema: SchemaRef = answer(3).schema();
        let computes = AtomicUsize::new(0);
        let mut problems: Vec<bool> = Vec::new();
        let mut answers: Vec<RecordBatch> = Vec::new();
        for _ in 0..2 {
            let (batch, problem) = cached_answer(&cache, &cache_key(&["damaged"]), &schema, || {
                computes.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>((answer(3), true))
            })
            .expect("answered");
            problems.push(problem.is_some());
            answers.push(batch);
        }
        assert_eq!(
            (computes.load(Ordering::SeqCst), problems, answers),
            (
                test_case.expected_computes,
                vec![test_case.expected_problem, false],
                vec![answer(3), answer(3)]
            ),
            "{}",
            test_case.description
        );
    }
}
