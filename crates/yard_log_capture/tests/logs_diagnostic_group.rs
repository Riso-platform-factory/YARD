use yard_log_capture::capture_logs;

#[test]
fn diagnostic_records_capture_open_group_and_share_order_with_trace_lines() {
    capture_logs(|trace| {
        log::info!(target: "diag_group::top", "before any group");

        let outer = tracing::info_span!(target: "diag_group::outer", "outer");
        {
            let _outer = outer.enter();
            tracing::debug!(target: "diag_group::outer", "outer line 1");
            log::warn!(target: "diag_group::outer", "outer warning");
            {
                let _inner = tracing::info_span!(target: "diag_group::inner", "inner").entered();
                log::warn!(target: "diag_group::inner", "inner warning");
                tracing::info!(target: "diag_group::inner", "inner line");
            }
            tracing::info!(target: "diag_group::outer", "outer line 2");
        }

        log::warn!(target: "diag_group::top", "after groups");

        let outer_group = trace.group("outer").expect("outer group");
        let inner_group = trace.group("inner").expect("inner group");

        let all_records = trace.records();
        assert_eq!(all_records.len(), 4, "{all_records:#?}");

        let before = all_records
            .iter()
            .find(|r| r.message == "before any group")
            .expect("before record");
        assert_eq!(before.group, None);

        let after = all_records
            .iter()
            .find(|r| r.message == "after groups")
            .expect("after record");
        assert_eq!(after.group, None);

        let outer_records = trace.records_in(&outer_group);
        assert_eq!(outer_records.len(), 1, "{outer_records:#?}");
        assert_eq!(outer_records[0].group, Some(outer_group.id));
        assert_eq!(outer_records[0].message, "outer warning");

        let inner_records = trace.records_in(&inner_group);
        assert_eq!(inner_records.len(), 1, "{inner_records:#?}");
        assert_eq!(inner_records[0].group, Some(inner_group.id));
        assert_eq!(inner_records[0].message, "inner warning");

        let outer_lines = trace.lines_in(&outer_group);
        assert_eq!(outer_lines.len(), 2, "{outer_lines:#?}");
        assert!(before.order < outer_group.order);
        assert!(outer_group.order < outer_lines[0].order);
        assert!(outer_lines[0].order < outer_records[0].order);
        assert!(outer_records[0].order < inner_group.order);
        assert!(inner_group.order < inner_records[0].order);

        let inner_lines = trace.lines_in(&inner_group);
        assert_eq!(inner_lines.len(), 1, "{inner_lines:#?}");
        assert!(inner_records[0].order < inner_lines[0].order);
        assert!(inner_lines[0].order < outer_lines[1].order);
        assert!(outer_lines[1].order < after.order);
    });
}
