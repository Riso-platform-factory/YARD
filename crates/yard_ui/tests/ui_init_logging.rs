yard_log_capture::install_before_main!();

fn watched(target: &str) -> bool {
    target.starts_with("yard_ui")
        && target != "yard_ui::colors"
        && !target.starts_with("yard_ui::colors::")
}

#[gpui::test]
fn init_logs_fonts_and_themes_inside_ui_init(cx: &mut gpui::TestAppContext) {
    let (groups, lines) = yard_log_capture::capture_trace(|trace| {
        cx.update(yard_ui::init);
        (trace.groups(), trace.lines())
    });
    cx.update(|cx| {
        let rgba = gpui::Rgba::from(yard_ui::palette(cx).background);
        assert_eq!(
            (
                (rgba.r * 255.).round() as u8,
                (rgba.g * 255.).round() as u8,
                (rgba.b * 255.).round() as u8
            ),
            (0x3b, 0x41, 0x4d)
        );
    });

    let ui_init = groups
        .iter()
        .find(|group| group.name == "ui-init" && watched(&group.target))
        .expect("ui-init group");
    assert_eq!(ui_init.level, tracing::Level::INFO);
    let theme_load = groups
        .iter()
        .find(|group| group.name == "theme-load" && watched(&group.target))
        .expect("theme-load group");
    assert_eq!(theme_load.level, tracing::Level::INFO);
    assert_eq!(theme_load.parent, Some(ui_init.id));

    let watched_groups: Vec<_> = groups.iter().filter(|g| watched(&g.target)).collect();
    assert_eq!(watched_groups.len(), 2, "{watched_groups:?}");

    let watched_lines: Vec<_> = lines.iter().filter(|l| watched(&l.target)).collect();
    for line in &watched_lines {
        assert!(
            line.group == Some(ui_init.id) || line.group == Some(theme_load.id),
            "event outside ui-init: {line:?}"
        );
    }

    let bundled_events: Vec<_> = watched_lines
        .iter()
        .filter(|line| line.group == Some(theme_load.id))
        .collect();
    assert!(
        bundled_events.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.fields.get("count").map(String::as_str) == Some("2")
        }),
        "expected a DEBUG count=2 inside the bundled theme-load group, got {bundled_events:?}"
    );

    let init_lines: Vec<_> = watched_lines
        .iter()
        .filter(|line| {
            line.group == Some(ui_init.id) && !line.message.contains("bundled themes loaded")
        })
        .collect();
    assert_eq!(init_lines.len(), 3, "{init_lines:?}");
    // The test text system knows no font names, so whether the font was found is seen in the running application, not here.
    assert!(
        init_lines.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.message == "bundled fonts loaded"
                && line.fields.contains_key("ibm_plex_sans")
        }),
        "{init_lines:?}"
    );
    assert!(
        init_lines.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.message == "theme active"
                && line.fields.get("theme").map(String::as_str) == Some("One Dark")
        }),
        "{init_lines:?}"
    );
    assert!(
        init_lines.iter().any(|line| {
            line.level == tracing::Level::DEBUG
                && line.message == "theme settings provider installed"
        }),
        "{init_lines:?}"
    );
}
