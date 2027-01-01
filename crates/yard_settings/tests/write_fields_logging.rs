use gpui::{Task, TestAppContext};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_settings::{
    PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal, init, load, load_policies,
    register, write_fields,
};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-write-fields-logging-{}-{}-{nanos:x}",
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
        // Best-effort cleanup of the test temporary directory.
        fs::remove_dir_all(&self.0).ok();
    }
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Debug)]
#[serde(default)]
struct Theme {
    mode: String,
    dark: String,
    light: String,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            dark: "One Dark".into(),
            light: "One Light".into(),
        }
    }
}

impl Settings for Theme {
    const KEY: &'static str = "theme";

    fn validate(&self) -> Result<(), &'static str> {
        if !matches!(self.mode.as_str(), "system" | "dark" | "light") {
            return Err("invalid mode");
        }
        Ok(())
    }
}

struct ModePolicy;

impl PolicySource for ModePolicy {
    fn name(&self) -> &'static str {
        "test-mode-policy"
    }

    fn read(&self) -> PolicyRead {
        PolicyRead::Loaded(BTreeMap::from([("ThemeMode".to_owned(), json!("dark"))]))
    }
}

fn settle<T: 'static>(cx: &TestAppContext, task: Task<T>) -> T {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}

fn settings_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.target.starts_with("yard_settings"))
        .collect()
}

fn settings_events(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|e| e.target.starts_with("yard_settings") && e.level != tracing::Level::TRACE)
        .collect()
}

fn settings_diagnostics(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|d| d.target.starts_with("yard_settings"))
        .collect()
}

fn file_write_parents(trace: &Trace) -> Vec<Option<u64>> {
    trace
        .groups()
        .into_iter()
        .filter(|g| g.name == "file-write")
        .map(|g| g.parent)
        .collect()
}

fn assert_write_fields_group(group: &TraceGroup, section: &str, field: &str) {
    assert!(group.entered, "group {} was never entered", group.name);
    assert_eq!(group.level, tracing::Level::INFO);
    assert_eq!(group.name, "settings-write");
    assert_eq!(
        group.fields,
        BTreeMap::from([
            ("section".to_owned(), section.to_owned()),
            ("field".to_owned(), field.to_owned()),
        ])
    );
}

#[gpui::test]
fn write_fields_opens_one_group_with_comma_joined_fields_and_reports_refusals_once(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let path = temp.path().join("settings.json");
        fs::write(&path, r#"{"theme": {"mode": "dark", "dark": "One Dark"}}"#).unwrap();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Theme>(cx);
        });

        let mut g_cur = settings_groups(trace).len();
        let mut e_cur = settings_events(trace).len();
        let mut d_cur = settings_diagnostics(trace).len();
        let mut fw_cur = file_write_parents(trace).len();

        // 1. Successful dual edit: one settings-write, one file-write, one settings-reload.
        let task = cx.update(|cx| {
            write_fields::<Theme>(
                cx,
                &[("light", json!("One Light")), ("mode", json!("light"))],
            )
        });
        assert_eq!(settle(cx, task), WriteOutcome::Written);
        {
            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            let new_groups = &groups[g_cur..];
            assert_eq!(new_groups.len(), 2, "{new_groups:#?}");
            assert_write_fields_group(&new_groups[0], "theme", "light,mode");
            assert_eq!(new_groups[1].name, "settings-reload");
            assert_eq!(new_groups[1].parent, Some(new_groups[0].id));
            assert_eq!(&file_writes[fw_cur..], &[Some(new_groups[0].id)]);
            assert!(
                events[e_cur..]
                    .iter()
                    .any(|e| e.group == Some(new_groups[0].id)
                        && e.level == tracing::Level::DEBUG
                        && e.message == "written")
            );
            assert!(diags[d_cur..].is_empty(), "{:#?}", &diags[d_cur..]);
            g_cur = groups.len();
            e_cur = events.len();
            d_cur = diags.len();
            fw_cur = file_writes.len();
        }

        // 2. Empty slice opens no group and emits no events or diagnostics.
        let task = cx.update(|cx| write_fields::<Theme>(cx, &[]));
        assert_eq!(settle(cx, task), WriteOutcome::Unchanged);
        {
            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert!(groups[g_cur..].is_empty(), "{:#?}", &groups[g_cur..]);
            assert!(events[e_cur..].is_empty(), "{:#?}", &events[e_cur..]);
            assert!(diags[d_cur..].is_empty(), "{:#?}", &diags[d_cur..]);
            assert!(file_writes[fw_cur..].is_empty());
        }

        // 3. Unchanged values open one group and log `unchanged`.
        let task = cx.update(|cx| {
            write_fields::<Theme>(
                cx,
                &[("light", json!("One Light")), ("mode", json!("light"))],
            )
        });
        assert_eq!(settle(cx, task), WriteOutcome::Unchanged);
        {
            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert_eq!(groups[g_cur..].len(), 1, "{:#?}", &groups[g_cur..]);
            assert_write_fields_group(&groups[g_cur], "theme", "light,mode");
            assert!(file_writes[fw_cur..].is_empty());
            assert_eq!(events[e_cur..].len(), 1);
            assert_eq!(events[e_cur].message, "unchanged");
            assert!(diags[d_cur..].is_empty());
            g_cur = groups.len();
            d_cur = diags.len();
            fw_cur = file_writes.len();
        }

        // 4. Malformed file warns once inside one group.
        fs::write(&path, b"{ not json").unwrap();
        let task = cx.update(|cx| {
            write_fields::<Theme>(
                cx,
                &[("dark", json!("One Evening")), ("mode", json!("dark"))],
            )
        });
        assert_eq!(
            settle(cx, task),
            WriteOutcome::Refused(WriteRefusal::UnreadableFile)
        );
        {
            let groups = settings_groups(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert_eq!(groups[g_cur..].len(), 1);
            assert_write_fields_group(&groups[g_cur], "theme", "dark,mode");
            assert!(file_writes[fw_cur..].is_empty());
            assert_eq!(diags[d_cur..].len(), 1);
            assert_eq!(diags[d_cur].level, log::Level::Warn);
            assert_eq!(diags[d_cur].group, Some(groups[g_cur].id));
            g_cur = groups.len();
            d_cur = diags.len();
            fw_cur = file_writes.len();
        }

        // 5. Invalid value logs ERROR once inside one group.
        fs::write(&path, r#"{"theme": {"mode": "light"}}"#).unwrap();
        let task = cx.update(|cx| {
            write_fields::<Theme>(cx, &[("light", json!(123)), ("mode", json!("dark"))])
        });
        assert_eq!(
            settle(cx, task),
            WriteOutcome::Refused(WriteRefusal::InvalidValue)
        );
        {
            let groups = settings_groups(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert_eq!(groups[g_cur..].len(), 1);
            assert_write_fields_group(&groups[g_cur], "theme", "light,mode");
            assert!(file_writes[fw_cur..].is_empty());
            assert_eq!(diags[d_cur..].len(), 1);
            assert_eq!(diags[d_cur].level, log::Level::Error);
            assert_eq!(diags[d_cur].group, Some(groups[g_cur].id));
        }

        // 6. Managed field refuses once at INFO inside one group, no warnings or errors.
        let managed_app = cx.new_app();
        let managed_path = temp.path().join("managed.json");
        fs::write(&managed_path, r#"{"theme": {"mode": "dark"}}"#).unwrap();
        managed_app.update(|cx| {
            init(cx);
            load(cx, managed_path.clone());
            load_policies(cx, &ModePolicy);
            register::<Theme>(cx);
        });
        g_cur = settings_groups(trace).len();
        e_cur = settings_events(trace).len();
        d_cur = settings_diagnostics(trace).len();
        fw_cur = file_write_parents(trace).len();
        let task = managed_app.update(|cx| {
            write_fields::<Theme>(
                cx,
                &[("light", json!("One Light")), ("mode", json!("light"))],
            )
        });
        assert_eq!(
            settle(&managed_app, task),
            WriteOutcome::Refused(WriteRefusal::Managed)
        );
        {
            let groups = settings_groups(trace);
            let events = settings_events(trace);
            let diags = settings_diagnostics(trace);
            let file_writes = file_write_parents(trace);
            assert_eq!(groups[g_cur..].len(), 1);
            assert_write_fields_group(&groups[g_cur], "theme", "light,mode");
            assert!(file_writes[fw_cur..].is_empty());
            assert_eq!(events[e_cur..].len(), 1);
            assert_eq!(events[e_cur].level, tracing::Level::INFO);
            assert_eq!(events[e_cur].group, Some(groups[g_cur].id));
            assert_eq!(events[e_cur].message, "refused");
            assert!(diags[d_cur..].is_empty());
        }
    });
}
