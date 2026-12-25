use yard_shell as shell;

#[allow(dead_code)]
#[path = "support/open_trace.rs"]
mod open_trace;

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&open_trace::Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

#[gpui::test]
fn unreadable_file_urls_are_counted_privately_at_both_entry_points(cx: &mut gpui::TestAppContext) {
    use open_trace::Trace;

    let trace = Trace::including_trace_events();
    let remote = "file://otherhost/x.labnote";
    tracing::subscriber::with_default(trace.clone(), || {
        let (urls, paths) =
            shell::split_file_urls(vec![remote.into(), "yardlab://notes/open".into()]);
        assert_eq!(urls, ["yardlab://notes/open"]);
        assert!(paths.is_empty());

        let direct_lines = trace.since(0);
        let mark = trace.mark();
        let (send, receive) = futures::channel::mpsc::unbounded();
        cx.update(|cx| shell::handle_instance_requests(cx, receive, "yardlab"));
        send.unbounded_send(shell::encode_request(&[remote.into()]).unwrap())
            .unwrap();
        cx.run_until_parked();
        let receiver_lines = trace.since(mark);
        trace.assert_private(&[remote, "otherhost", "/x.labnote", "x.labnote"]);
        assert!(
            receiver_lines
                .iter()
                .any(|line| line.contains("received urls=0 paths=0")),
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
                        line.contains(": INFO ")
                            && line.split_whitespace().any(|field| field == "count=1")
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
