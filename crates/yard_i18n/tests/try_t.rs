//! The quiet lookup `yard_i18n::try_t`: active language, parent fallback, English fallback,
//! and a total miss that logs nothing and records nothing as missing.
//!
//! Alone in this binary: it installs the process-wide `log` logger, and every test takes one
//! shared lock because it captures `tracing` output.

use gpui::TestAppContext;
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_i18n::{register, set_system_locale_for_tests, t, try_t};

static LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        if record.level() <= log::Level::Warn {
            DIAGNOSTICS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

/// Collects every `tracing` event at WARN or above.
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

impl Subscriber for Warnings {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() <= Level::WARN {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(event.metadata().name().to_owned());
        }
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// Runs `body`, returning the `tracing` warnings and the diagnostic warnings it caused.
fn warnings_during<R>(body: impl FnOnce() -> R) -> (R, usize, usize) {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let trace = Warnings::default();
    let result = tracing::subscriber::with_default(trace.clone(), body);
    let traced = trace.0.lock().unwrap_or_else(|e| e.into_inner()).len();
    let logged = DIAGNOSTICS.lock().unwrap_or_else(|e| e.into_inner()).len();
    (result, traced, logged)
}

fn temp_settings() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yard-i18n-try-t-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    fs::write(&path, "{}").unwrap();
    path
}

const EN: &str = r#"{
  "everywhere": "english everywhere",
  "parent_and_en": "english parent_and_en",
  "only_en": "english only"
}"#;

const VI: &str = r#"{
  "everywhere": "vi everywhere",
  "parent_and_en": "vi parent_and_en"
}"#;

const VI_VN: &str = r#"{
  "everywhere": "vi-VN everywhere"
}"#;

fn boot(cx: &mut TestAppContext) -> PathBuf {
    let path = temp_settings();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_i18n::init(cx);
        set_system_locale_for_tests(cx, None);
        register(cx, "app", "en", EN).unwrap();
        register(cx, "app", "vi", VI).unwrap();
        register(cx, "app", "vi-VN", VI_VN).unwrap();
    });
    path
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let _ = slot.borrow_mut().take().expect("task did not complete");
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

#[gpui::test]
fn try_t_reads_the_active_language_then_each_parent_then_english(cx: &mut TestAppContext) {
    let _lock = lock();
    let path = boot(cx);

    // English active: only English applies.
    let lookups = cx.read(|cx| {
        [
            try_t(cx, "app.everywhere"),
            try_t(cx, "app.parent_and_en"),
            try_t(cx, "app.only_en"),
        ]
    });
    assert_eq!(
        lookups.map(|text| text.map(|text| text.to_string())),
        [
            Some("english everywhere".to_owned()),
            Some("english parent_and_en".to_owned()),
            Some("english only".to_owned())
        ]
    );

    // vi-VN active: hit, then vi (its parent), then en.
    set_locale(cx, "vi-VN");
    let ((hit, parent, english), traced, logged) = warnings_during(|| {
        cx.read(|cx| {
            (
                try_t(cx, "app.everywhere"),
                try_t(cx, "app.parent_and_en"),
                try_t(cx, "app.only_en"),
            )
        })
    });
    assert_eq!(hit.as_deref(), Some("vi-VN everywhere"), "active hit");
    assert_eq!(parent.as_deref(), Some("vi parent_and_en"), "vi-VN -> vi");
    assert_eq!(
        english.as_deref(),
        Some("english only"),
        "vi-VN -> vi -> en"
    );
    assert_eq!((traced, logged), (0, 0), "fallbacks warn about nothing");

    // vi active (no regional catalog): vi hit and English fallback.
    set_locale(cx, "vi");
    cx.read(|cx| {
        assert_eq!(
            try_t(cx, "app.everywhere").as_deref(),
            Some("vi everywhere")
        );
        assert_eq!(try_t(cx, "app.only_en").as_deref(), Some("english only"));
    });
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn a_total_miss_gives_none_with_no_warning_and_records_nothing_as_missing(cx: &mut TestAppContext) {
    let _lock = lock();
    let path = boot(cx);
    set_locale(cx, "vi-VN");

    let (misses, traced, logged) = warnings_during(|| {
        cx.read(|cx| {
            [
                try_t(cx, "app.nowhere"),
                try_t(cx, "unknown.key"),
                try_t(cx, "no_namespace_dot"),
                try_t(cx, ""),
            ]
        })
    });
    assert!(misses.iter().all(Option::is_none), "{misses:?}");
    assert_eq!(
        (traced, logged),
        (0, 0),
        "a quiet lookup warns neither in the lifecycle trace nor in the diagnostic log"
    );

    // The first `t` of a missing key writes the diagnostic log line, and later ones only the
    // lifecycle trace. Had `try_t` recorded the key as missing, this first `t` would already
    // be a repeat: a trace line and no diagnostic line.
    let (text, traced, logged) = warnings_during(|| cx.read(|cx| t(cx, "app.nowhere")));
    assert_eq!(text.as_str(), "app.nowhere");
    assert_eq!(
        (traced, logged),
        (0, 1),
        "the first loud lookup of a key `try_t` already missed is still a first miss"
    );
    let (_, traced, logged) = warnings_during(|| cx.read(|cx| t(cx, "app.nowhere")));
    assert_eq!((traced, logged), (1, 0), "the second one is a repeat");
    let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn without_a_catalog_try_t_gives_none_and_stays_quiet(cx: &mut TestAppContext) {
    let _lock = lock();
    let (result, traced, logged) =
        warnings_during(|| cx.read(|cx| [try_t(cx, "app.anything"), try_t(cx, "plain")]));
    assert!(result.iter().all(Option::is_none));
    assert_eq!((traced, logged), (0, 0));
}
