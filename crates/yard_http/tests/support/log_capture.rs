//! Private-value extraction for desktop proxy logging tests.
#![allow(dead_code)]

/// What is private in settings dumps: every line, every proxy host (the
/// fixtures' hosts end in `.example`), and every port (a number of two or
/// more digits).
pub fn private_values(dumps: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    for line in dumps.iter().flat_map(|dump| dump.lines()) {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        values.push(line.to_owned());
        for word in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')) {
            let word = word.trim_start_matches("*.");
            let port = word.len() >= 2 && word.bytes().all(|byte| byte.is_ascii_digit());
            if port || (word.ends_with(".example") && word.len() > ".example".len()) {
                values.push(word.to_owned());
            }
        }
    }
    values.sort();
    values.dedup();
    values
}

/// Checks `trace` at any level for any entry containing one of `private` or
/// a path separator.
pub fn assert_no_private_leaks(trace: &yard_log_capture::Trace, private: &[String], context: &str) {
    let mut leaks = Vec::new();
    let mut check = |kind: &str, level: &str, target: &str, text: &str| {
        let lower = text.to_lowercase();
        let found = private
            .iter()
            .map(String::as_str)
            .chain(["/", "\\"])
            .find(|value| lower.contains(&value.to_lowercase()));
        if let Some(value) = found {
            leaks.push(format!(
                "a {kind} at {level} from {target:?} holds {value:?}: {text:?}"
            ));
        }
    };
    for group in trace.groups() {
        check(
            "Span",
            &group.level.to_string(),
            &group.target,
            &format!("{} {:?}", group.name, group.fields),
        );
    }
    for line in trace.lines() {
        check(
            "Event",
            &line.level.to_string(),
            &line.target,
            &format!("{} {:?}", line.message, line.fields),
        );
    }
    for record in trace.records() {
        check(
            "Record",
            &record.level.to_string(),
            &record.target,
            &record.message,
        );
    }
    assert!(
        leaks.is_empty(),
        "{context}: no host, port, settings line, or path is logged at any level:\n{}",
        leaks.join("\n")
    );
}
