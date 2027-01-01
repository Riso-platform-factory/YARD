use yard_shell as shell;

yard_log_capture::install_before_main!();

#[gpui::test]
fn unreadable_file_urls_are_counted_privately_at_both_entry_points(cx: &mut gpui::TestAppContext) {
    let remote = "file://otherhost/x.labnote";
    yard_log_capture::capture_logs(|trace| {
        let (urls, paths) =
            shell::split_file_urls(vec![remote.into(), "yardlab://notes/open".into()]);
        assert_eq!(urls, ["yardlab://notes/open"]);
        assert!(paths.is_empty());

        let direct_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell"))
            .collect();
        let mark = trace.lines().len();
        let (send, receive) = futures::channel::mpsc::unbounded();
        cx.update(|cx| shell::handle_instance_requests(cx, receive, "yardlab"));
        send.unbounded_send(shell::encode_request(&[remote.into()]).unwrap())
            .unwrap();
        cx.run_until_parked();
        let receiver_lines: Vec<_> = trace.lines()[mark..]
            .iter()
            .filter(|l| l.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        trace.assert_absent(
            &[remote, "otherhost", "/x.labnote", "x.labnote"],
            "unreadable file URL leaked",
        );
        assert!(
            receiver_lines.iter().any(|line| {
                line.message.contains("received")
                    && line.fields.get("urls").is_some_and(|v| v == "0")
                    && line.fields.get("paths").is_some_and(|v| v == "0")
            }),
            "{receiver_lines:#?}"
        );
        let observations = [
            ("split_file_urls", &direct_lines),
            ("instance receiver", &receiver_lines),
        ];
        let missing: Vec<_> = observations
            .into_iter()
            .filter(|(_, lines)| {
                lines
                    .iter()
                    .filter(|line| {
                        line.level == tracing::Level::INFO
                            && line.fields.get("count").is_some_and(|v| v == "1")
                    })
                    .count()
                    != 1
            })
            .collect();
        assert!(
            missing.is_empty(),
            "expected one INFO with count=1 at both entry points: {missing:#?}"
        );
    });
}
