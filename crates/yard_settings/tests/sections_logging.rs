use gpui::TestAppContext;
use yard_settings::{Settings, get, init, register};

yard_log_capture::install_before_main!();

#[derive(serde::Deserialize, PartialEq, Debug)]
struct First {
    greeting: String,
    size: u32,
}

impl Default for First {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
        }
    }
}

impl Settings for First {
    const KEY: &'static str = "first";
}

#[derive(serde::Deserialize, PartialEq, Debug)]
struct Second {
    enabled: bool,
}

impl Default for Second {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Settings for Second {
    const KEY: &'static str = "second";
}

#[derive(serde::Deserialize, Default, PartialEq, Debug)]
struct FirstDuplicate {}

impl Settings for FirstDuplicate {
    const KEY: &'static str = First::KEY;
}

#[gpui::test]
fn sections_operations_open_groups_and_log_every_contract_line(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            init(cx);
            register::<First>(cx);
            register::<Second>(cx);
            register::<First>(cx);
            register::<FirstDuplicate>(cx);
        });

        cx.read(|cx| {
            let first = get::<First>(cx);
            assert_eq!(first.greeting, "hello");
            assert_eq!(first.size, 14);
            let second = get::<Second>(cx);
            assert!(second.enabled);
        });

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.target.starts_with("yard_settings"))
            .collect();
        let [init_g, first_g, second_g, dup_same_g, dup_other_g] = groups.as_slice() else {
            panic!("expected 5 groups, got {groups:#?}");
        };
        assert_eq!(init_g.level, tracing::Level::INFO);
        assert_eq!(init_g.name, "settings-init");
        assert!(init_g.fields.is_empty());

        for (g, section) in [
            (first_g, "first"),
            (second_g, "second"),
            (dup_same_g, "first"),
            (dup_other_g, "first"),
        ] {
            assert_eq!(g.level, tracing::Level::INFO);
            assert_eq!(g.name, "settings-register");
            assert_eq!(
                g.fields.get("section").map(String::as_str),
                Some(section),
                "unexpected fields: {:#?}",
                g.fields
            );
        }

        for g in [init_g, first_g, second_g, dup_same_g, dup_other_g] {
            assert!(g.entered, "group {} was opened but never entered", g.name);
        }

        let events: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|e| e.target.starts_with("yard_settings"))
            .collect();
        assert_eq!(events.len(), 3, "{events:#?}");
        assert_eq!(events[0].group, Some(init_g.id));
        assert_eq!(events[0].level, tracing::Level::DEBUG);
        assert_eq!(events[0].message, "store created");
        assert!(events[0].fields.is_empty());

        for (event, g) in [(&events[1], first_g), (&events[2], second_g)] {
            assert_eq!(event.group, Some(g.id));
            assert_eq!(event.level, tracing::Level::DEBUG);
            assert_eq!(event.message, "registered");
            assert_eq!(
                event.fields.get("from").map(String::as_str),
                Some("defaults")
            );
        }

        let diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|d| d.target.starts_with("yard_settings"))
            .map(|d| (d.level, d.group, d.message))
            .collect();
        assert_eq!(
            diagnostics,
            [
                (
                    log::Level::Error,
                    Some(dup_same_g.id),
                    "section first is already registered".to_string(),
                ),
                (
                    log::Level::Error,
                    Some(dup_other_g.id),
                    "section first is already registered".to_string(),
                ),
            ],
            "{diagnostics:#?}"
        );
    });
}
