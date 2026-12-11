#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)]
//! Pure cross-platform tests for Win32 `IEnumSpellingError::Next` collection
//! (`yard_ui::collect_windows_spelling_errors`, #78 part A): stops at `S_FALSE`
//! before reading any payload and caps examined records independently of valid
//! ranges emitted, so it runs on macOS and Linux as well as Windows.
//!
//! Assumed pure seam re-exported from `yard_ui`:
//! `collect_windows_spelling_errors<T>(next: impl FnMut() -> (i32, Option<T>), read: impl FnMut(T) -> Result<(u32, u32), SpellcheckUnavailable>) -> Result<Vec<Range<usize>>, SpellcheckUnavailable>`

use yard_ui::{SpellcheckUnavailable, collect_windows_spelling_errors};

const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const E_FAIL: i32 = -2_147_467_259; // 0x80004005

#[test]
fn stops_at_s_false_end_marker_and_returns_valid_ranges() {
    let mut items = vec![
        (S_OK, Some((0_u32, 7_u32))),
        (S_OK, Some((8, 3))),
        (S_FALSE, None),
    ]
    .into_iter();
    let mut polled = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            items
                .next()
                .expect("enumerator must not be polled after S_FALSE")
        },
        Ok,
    );

    assert_eq!(ranges, Ok(vec![0..7, 8..11]));
    assert_eq!(polled, 3);
}

#[test]
fn stops_at_s_false_before_consuming_a_non_null_record() {
    let mut items = vec![
        (S_OK, Some((0_u32, 7_u32))),
        // Per Microsoft's contract, S_FALSE has no valid spelling error even if
        // a buggy provider leaves a non-null out value behind.
        (S_FALSE, Some((99, 5))),
        (S_OK, Some((10, 4))),
    ]
    .into_iter();
    let mut polled = 0_usize;
    let mut read_count = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            items
                .next()
                .expect("enumerator must not be polled past S_FALSE")
        },
        |record| {
            assert_ne!(
                record,
                (99, 5),
                "a record returned alongside S_FALSE must never be read"
            );
            read_count += 1;
            Ok(record)
        },
    );

    assert_eq!(ranges, Ok(vec![0..7]));
    assert_eq!(polled, 2);
    assert_eq!(read_count, 1);
}

#[test]
fn stops_when_s_ok_returns_a_null_record() {
    let mut items = vec![(S_OK, Some((2_u32, 5_u32))), (S_OK, None)].into_iter();
    let mut polled = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            items
                .next()
                .expect("enumerator must not be polled after a null record")
        },
        Ok,
    );

    assert_eq!(ranges, Ok(vec![2..7]));
    assert_eq!(polled, 2);
}

#[test]
fn failing_hresult_returns_failed_without_reading_record() {
    let mut items = vec![(S_OK, Some((0_u32, 4_u32))), (E_FAIL, Some((5, 3)))].into_iter();
    let mut polled = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            items
                .next()
                .expect("enumerator must not be polled after failure")
        },
        |record| {
            assert_ne!(record, (5, 3), "failed HRESULT record must not be read");
            Ok(record)
        },
    );

    assert_eq!(ranges, Err(SpellcheckUnavailable::Failed));
    assert_eq!(polled, 2);
}

#[test]
fn read_error_propagates_as_failed() {
    let mut items = vec![(S_OK, Some(true)), (S_OK, Some(false))].into_iter();

    let ranges = collect_windows_spelling_errors(
        || items.next().unwrap(),
        |ok| {
            if ok {
                Ok((0, 3))
            } else {
                Err(SpellcheckUnavailable::Failed)
            }
        },
    );

    assert_eq!(ranges, Err(SpellcheckUnavailable::Failed));
}

#[test]
fn endless_overflowing_and_empty_records_stop_at_the_record_cap() {
    const HARD_SAFETY_LIMIT: usize = 10_000;
    let mut polled = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            assert!(
                polled <= HARD_SAFETY_LIMIT,
                "invalid record stream must terminate at a bounded record cap"
            );
            if polled.is_multiple_of(2) {
                (S_OK, Some((u32::MAX, 1_u32)))
            } else {
                (S_OK, Some((4_u32, 0_u32)))
            }
        },
        Ok,
    );

    assert_eq!(ranges, Ok(Vec::new()));
    assert!(
        (1..=4096).contains(&polled),
        "expected bounded record examination, got {polled} polls"
    );
}

#[test]
fn valid_records_beyond_the_record_cap_are_not_examined() {
    let mut polled = 0_usize;

    let ranges = collect_windows_spelling_errors(
        || {
            polled += 1;
            match polled {
                1 => (S_OK, Some((0_u32, 4_u32))),
                2..=5000 => (S_OK, Some((u32::MAX, 10_u32))),
                5001 => (S_OK, Some((10_u32, 5_u32))),
                _ => (S_FALSE, None),
            }
        },
        Ok,
    );

    assert_eq!(ranges, Ok(vec![0..4]));
    assert!(
        polled <= 4096,
        "enumeration must stop at the record cap before reaching record 5001, got {polled}"
    );
}

#[test]
fn endless_valid_record_stream_is_bounded() {
    const HARD_SAFETY_LIMIT: usize = 10_000;
    let mut polled = 0_u32;

    let ranges = collect_windows_spelling_errors(
        || {
            let index = polled;
            polled += 1;
            assert!(
                (polled as usize) <= HARD_SAFETY_LIMIT,
                "valid record stream must be bounded"
            );
            (S_OK, Some((index * 10, 5)))
        },
        Ok,
    )
    .expect("valid stream succeeds up to cap");

    assert!(!ranges.is_empty());
    assert!(ranges.len() <= 256);
    assert!((polled as usize) <= 4096);
}
