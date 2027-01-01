use std::time::Duration;
use yard_log_capture::{Trace, TraceGroup};
use yard_paths::{Paths, ProfileLockError, take_profile_lock, take_profile_lock_waiting};

#[test]
fn profile_lock_logs_taken_held_and_unavailable_in_its_group_without_the_data_path() {
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path().join("private-profile-s10"));

    let first = yard_log_capture::capture_logs(|trace| {
        let first = take_profile_lock(&paths).unwrap();
        assert!(matches!(
            take_profile_lock(&paths),
            Err(ProfileLockError::Held)
        ));
        let groups = trace.groups();
        assert_eq!(groups.len(), 2, "{groups:#?}");
        assert!(groups.iter().all(|g| g.name == "profile-lock"));
        assert!(
            trace
                .lines_in(&groups[0])
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "taken"),
            "{:#?}",
            trace.lines_in(&groups[0])
        );
        assert!(
            trace
                .lines_in(&groups[1])
                .iter()
                .any(|line| line.level == tracing::Level::INFO && line.message == "held"),
            "{:#?}",
            trace.lines_in(&groups[1])
        );
        trace.assert_absent(
            &["private-profile-s10", &home.path().display().to_string()],
            "profile lock take and held",
        );
        first
    });

    let mut attempts = 0;
    yard_log_capture::capture_logs(|trace| {
        assert!(matches!(
            take_profile_lock_waiting(&paths, Duration::from_millis(200), || {
                attempts += 1;
                false
            }),
            Err(ProfileLockError::Held)
        ));
        let group = single_group(trace);
        assert_retries(trace, &group, attempts, tracing::Level::INFO, "held");
        trace.assert_absent(
            &["private-profile-s10", &home.path().display().to_string()],
            "profile lock waiting held",
        );
    });

    let mut owner = Some(first);
    let next = yard_log_capture::capture_logs(|trace| {
        let next = take_profile_lock_waiting(&paths, Duration::from_secs(2), || {
            drop(owner.take());
            false
        })
        .unwrap();
        let group = single_group(trace);
        assert_retries(trace, &group, 1, tracing::Level::DEBUG, "taken");
        trace.assert_absent(
            &["private-profile-s10", &home.path().display().to_string()],
            "profile lock waiting taken",
        );
        next
    });
    drop(next);

    std::fs::remove_file(paths.data_dir().join("profile.lock")).unwrap();
    std::fs::create_dir(paths.data_dir().join("profile.lock")).unwrap();
    yard_log_capture::capture_logs(|trace| {
        assert!(matches!(
            take_profile_lock_waiting(&paths, Duration::from_secs(2), || panic!(
                "unexpected retry"
            )),
            Err(ProfileLockError::Unavailable(_))
        ));
        let group = single_group(trace);
        let lines = trace.lines_in(&group);
        let records = trace.records_in(&group);
        assert_eq!(lines.len(), 0, "{lines:#?}");
        assert_eq!(records.len(), 1, "{records:#?}");
        assert_eq!(records[0].level, log::Level::Warn);
        trace.assert_absent(
            &["private-profile-s10", &home.path().display().to_string()],
            "profile lock unavailable",
        );
    });
}

fn single_group(trace: &Trace) -> TraceGroup {
    let groups = trace.groups();
    assert_eq!(groups.len(), 1, "{groups:#?}");
    assert_eq!(groups[0].name, "profile-lock");
    groups.into_iter().next().unwrap()
}

fn assert_retries(
    trace: &Trace,
    group: &TraceGroup,
    attempts: usize,
    last_level: tracing::Level,
    last_message: &str,
) {
    let lines = trace.lines_in(group);
    assert!(attempts > 0);
    assert_eq!(lines.len(), attempts + 1, "{lines:#?}");
    for (index, line) in lines.iter().take(attempts).enumerate() {
        let attempt = index + 1;
        assert_eq!(line.level, tracing::Level::DEBUG, "{line:#?}");
        assert_eq!(line.message, "retry", "{line:#?}");
        assert_eq!(
            line.fields.get("attempt").map(String::as_str),
            Some(attempt.to_string()).as_deref(),
            "{line:#?}"
        );
    }
    let last = &lines[attempts];
    assert_eq!(last.level, last_level, "{last:#?}");
    assert_eq!(last.message, last_message, "{last:#?}");
}
