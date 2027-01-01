use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{TraceGroup, TraceLine};
use yard_settings::Settings;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-extension-sections-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn settings_file(home: &TempDir, content: &str) -> PathBuf {
    let config = home.path().join("config");
    fs::create_dir_all(&config).unwrap();
    let path = config.join("settings.json");
    fs::write(&path, content).unwrap();
    path
}

fn group_label(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn stack_label(groups: &[TraceGroup], group_id: Option<u64>) -> String {
    let mut parts = Vec::new();
    let mut cur = group_id;
    while let Some(id) = cur {
        let Some(g) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        parts.push(group_label(g));
        cur = g.parent;
    }
    if parts.is_empty() {
        return String::from("none");
    }
    parts.reverse();
    parts.join(" > ")
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let mut s = format!(
        "{}: {} message={}",
        stack_label(groups, line.group),
        line.level,
        line.message
    );
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn combined_lines(trace: &yard_log_capture::Trace) -> (Vec<TraceGroup>, Vec<String>) {
    let groups = trace.groups();
    let mut items = Vec::new();
    for l in trace.lines() {
        if (l.target.starts_with("yard_settings") || l.target.starts_with("yard_shell"))
            && l.level != tracing::Level::TRACE
        {
            items.push((l.order, line_label(&groups, &l)));
        }
    }
    for r in trace.records() {
        if r.target.starts_with("yard_shell") || r.target.starts_with("yard_settings") {
            let level = match r.level {
                log::Level::Error => "ERROR",
                log::Level::Warn => "WARN",
                _ => "INFO",
            };
            items.push((
                r.order,
                format!(
                    "{}: {level} message={}",
                    stack_label(&groups, r.group),
                    r.message
                )
                .replace('"', ""),
            ));
        }
    }
    items.sort_by_key(|(order, _)| *order);
    (groups, items.into_iter().map(|(_, s)| s).collect())
}

#[derive(serde::Deserialize)]
#[serde(default)]
struct Tour {
    greeting: String,
    size: u32,
    enabled: bool,
}

impl Default for Tour {
    fn default() -> Self {
        Self {
            greeting: "hello".into(),
            size: 14,
            enabled: true,
        }
    }
}

impl Settings for Tour {
    const KEY: &'static str = "tour";
}

#[derive(serde::Deserialize)]
#[serde(default)]
struct Theme {
    scheme: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            scheme: "light".into(),
        }
    }
}

impl Settings for Theme {
    const KEY: &'static str = "theme";
}

#[derive(serde::Deserialize, Default)]
struct OtherTheme {}

impl Settings for OtherTheme {
    const KEY: &'static str = Theme::KEY;
}

/// Every group enclosing `line`, outermost first, joined by " > ".
fn stack_of(line: &str) -> &str {
    line.split_once(": ").map(|(stack, _)| stack).unwrap_or("")
}

/// The level and fields of `line`, without the enclosing groups.
fn event_of(line: &str) -> &str {
    line.split_once(": ")
        .map(|(_, event)| event)
        .unwrap_or(line)
}

#[gpui::test]
fn section_declarations_log_their_groups_lines_and_refusals(cx: &mut TestAppContext) {
    let home = TempDir::new();
    let path = settings_file(
        &home,
        r#"{"tour": {"greeting": "hi", "size": 20, "enabled": false}, "theme": {"scheme": "dark"}}"#,
    );
    let (groups, lines) = yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path);
            // An engine registers its own section, as it always does.
            yard_settings::register::<Theme>(cx);
            // The startup wraps each extension's setup in `extension-init`.
            {
                let _init = tracing::info_span!("extension-init", extension = "tour").entered();
                let tour = yard_shell::Extension::new(cx, "tour").unwrap();
                tour.register_settings::<Tour>(cx);
                // The engine refuses the same section a second time.
                tour.register_settings::<Tour>(cx);
            }
            {
                let _init = tracing::info_span!("extension-init", extension = "guest").entered();
                let guest = yard_shell::Extension::new(cx, "guest").unwrap();
                guest.register_settings::<Tour>(cx);
            }
            {
                let _init = tracing::info_span!("extension-init", extension = "other").entered();
                let other = yard_shell::Extension::new(cx, "other").unwrap();
                other.register_settings::<OtherTheme>(cx);
            }
        });
        cx.read(|cx| {
            assert_eq!(yard_settings::get::<Tour>(cx).greeting, "hi");
            assert_eq!(yard_settings::get::<Tour>(cx).size, 20);
            assert!(!yard_settings::get::<Tour>(cx).enabled);
            assert_eq!(yard_settings::get::<Theme>(cx).scheme, "dark");
        });
        combined_lines(trace)
    });
    for g in groups
        .iter()
        .filter(|g| matches!(g.name.as_str(), "settings-register" | "extension-init"))
    {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    let labels: BTreeMap<u64, String> = groups.iter().map(|g| (g.id, group_label(g))).collect();
    let init_group = |extension: &str| -> u64 {
        let label = format!("INFO extension-init extension={extension}");
        labels
            .iter()
            .find(|(_, found)| **found == label)
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("no `{label}` group in {labels:#?}"))
    };
    let tour_init = init_group("tour");
    // Only accepted declarations open a `settings-register` group: the engine's
    // own, the system extensions toggle, then `tour`'s two tries. Each refusal by the
    // handle opens none.
    let registers: Vec<(Option<u64>, String)> = groups
        .iter()
        .filter(|g| g.level == tracing::Level::INFO && g.name == "settings-register")
        .map(|g| (g.parent, group_label(g)))
        .collect();
    assert_eq!(
        registers,
        [
            (None, "INFO settings-register section=theme".to_string()),
            (
                Some(tour_init),
                "INFO settings-register section=extensions".to_string()
            ),
            (
                Some(tour_init),
                "INFO settings-register section=tour".to_string()
            ),
            (
                Some(tour_init),
                "INFO settings-register section=tour".to_string()
            ),
        ],
        "one `settings-register` group per accepted registration in {labels:#?}"
    );
    let tour_stack = "INFO extension-init extension=tour > INFO settings-register section=tour";
    // The accepted declaration logs `registered` inside its `settings-register`
    // group; the second is refused by the engine inside a group of its own.
    let registered_at = {
        let indices: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                stack_of(line) == tour_stack
                    && event_of(line).starts_with("DEBUG")
                    && event_of(line).contains("message=registered")
            })
            .map(|(index, _)| index)
            .collect();
        let [index] = indices[..] else {
            panic!("exactly one `registered` inside `{tour_stack}` in {lines:#?}")
        };
        index
    };
    let refused_at = {
        let indices: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                stack_of(line) == tour_stack
                    && event_of(line).starts_with("ERROR")
                    && event_of(line).contains("message=section tour is already registered")
            })
            .map(|(index, _)| index)
            .collect();
        let [index] = indices[..] else {
            panic!(
                "exactly one `section tour is already registered` inside `{tour_stack}` in {lines:#?}"
            )
        };
        index
    };
    assert!(
        registered_at < refused_at,
        "the engine's refusal follows `registered` in {lines:#?}"
    );
    // A key that is not the extension's name is refused by the handle inside the
    // extension's own `extension-init`, exactly once each.
    for (extension, key) in [("guest", "tour"), ("other", "theme")] {
        let event = format!("ERROR message=extension {extension} cannot declare the section {key}");
        let found: Vec<&String> = lines
            .iter()
            .filter(|line| event_of(line) == event)
            .collect();
        assert_eq!(found.len(), 1, "exactly one `{event}` in {lines:#?}");
        assert_eq!(
            stack_of(found[0]),
            format!("INFO extension-init extension={extension}"),
            "`{event}` sits inside `extension-init` with no `settings-register` in {lines:#?}"
        );
    }
    assert_eq!(
        lines
            .iter()
            .filter(|line| event_of(line).starts_with("ERROR"))
            .count(),
        3,
        "exactly the three refusals log an `ERROR` in {lines:#?}"
    );
}
