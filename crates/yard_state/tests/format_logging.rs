use yard_state::{decode, encode};
yard_log_capture::install_before_main!();

#[test]
fn format_operations_log_within_their_groups() {
    yard_log_capture::capture_trace(|trace| {
        assert_eq!(decode(&encode(&[])).unwrap().len(), 0);
        let groups = trace.groups();
        let lines: Vec<_> = trace
            .lines()
            .iter()
            .filter_map(|line| {
                groups
                    .iter()
                    .find(|group| Some(group.id) == line.group)
                    .map(|group| (group.name.as_str(), line.level))
            })
            .collect();
        assert_eq!(
            lines,
            [
                ("state-encode", tracing::Level::DEBUG),
                ("state-decode", tracing::Level::DEBUG)
            ]
        );
    });
}
