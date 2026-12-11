use super::super::{SpellcheckUnavailable, ranges::MAX_RESULTS};
use std::ops::Range;

/// Collects ranges from Win32 `IEnumSpellingError::Next`, independently of COM.
#[doc(hidden)]
pub fn collect_windows_spelling_errors<T>(
    mut next: impl FnMut() -> (i32, Option<T>),
    mut read: impl FnMut(T) -> Result<(u32, u32), SpellcheckUnavailable>,
) -> Result<Vec<Range<usize>>, SpellcheckUnavailable> {
    const S_FALSE: i32 = 1;
    let mut ranges = Vec::new();
    for _ in 0..MAX_RESULTS {
        let (status, record) = next();
        if status == S_FALSE {
            break;
        }
        if status < 0 {
            return Err(SpellcheckUnavailable::Failed);
        }
        let Some(record) = record else { break };
        let (start, length) = read(record)?;
        if length != 0
            && let Some(end) = start.checked_add(length)
        {
            ranges.push(start as usize..end as usize);
        }
    }
    Ok(ranges)
}
