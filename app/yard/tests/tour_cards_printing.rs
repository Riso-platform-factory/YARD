#![cfg(feature = "dev")]

//! Tour tests for `examples/printing_tour` (`printing` #79 part D). Nothing native is touched:
//! the print seams (PDFKit and Portal), the PDF chooser, and the PDF writer are recording
//! stand-ins, and the tour's temporary folder is created under a test-owned temp root.
//!
//! What is checked, per `~/riso-codex/prompts/pr-tour-README.md` and `printing.md`:
//! - without `PRINTING_TOUR` nothing is drawn, exported, or printed, and nothing is warned;
//! - an unknown case logs a `WARN` and draws nothing;
//! - all three cases follow the shared tour card template (`docs/src/development/ui-design-rules.md`)
//!   with one card titled `"Printing"`;
//! - `export`: one card titled `"Printing"` with the fixed rich-text sample (English and
//!   Vietnamese, long paragraph), **Export A4**, **Export Letter**; nothing exported before a
//!   press; each press writes a new PDF into the tour's own temporary folder (never over an
//!   earlier one) that reopens with `lopdf` with the right MediaBox, page count, page numbers,
//!   and selectable Vietnamese text; the card names the folder and the status line shows the page
//!   count (`Saved, N pages`) and file name;
//! - `print`: the print seam is called only on **Print** (never on its own); the PDF handed to
//!   the seam reopens with `lopdf`; the card shows `"Cancelled"`, `"Handed off"`, or
//!   `"Unavailable"` (on Windows and on Linux without a portal); a second **Print** while one is
//!   open adds nothing;
//! - `refused`: the sample contains an emoji; **Export A4** and **Print** are both refused with
//!   the reason shown on the card, no file is written, no seam is called, and each refusal logs
//!   at `INFO`;
//! - logging: `pdf-export{destination=given}` and `print{backend}` end with a `DEBUG` line
//!   carrying `result` and `pages`; `print_layout` stays at `TRACE` with count fields only;
//!   planted text (the temp root, folder path, file names, sample lines, Vietnamese words,
//!   emoji, refusal reasons) is absent from every log line and diagnostic record.
//!
//! # Assumed seams (what the coder must wire; this file edits no non-test source)
//!
//! Workspace wiring:
//! - Crate `examples/printing_tour` (`#![cfg(feature = "dev")]`) with `README.md` from
//!   `~/riso-codex/prompts/pr-tour-README.md`, exposing only
//!   `pub fn init(cx: &mut gpui::App, extension: &yard_shell::Extension)` (standard
//!   `yard_app::Init` signature) and a hidden test seam for the temporary root.
//! - `app/yard/Cargo.toml`:
//!   - optional dependency `printing_tour = { path = "../../examples/printing_tour", optional = true }`
//!     enabled in the `dev` feature (`"dep:printing_tour"`);
//!   - `[dev-dependencies]`: `lopdf = { version = "0.44", default-features = false }` and
//!     `futures.workspace = true` (both already locked in the workspace).
//! - `app/yard/src/dev/review.rs`: register `("printing_tour", printing_tour::init)` once.
//! - `app/yard/tests/tour_cards_support/mod.rs`: `"PRINTING_TOUR"` in `ALL_TOUR_ENV_VARS` (done).
//!
//! Tour behaviour and IDs assumed:
//! - Env `PRINTING_TOUR` accepts `"export"`, `"print"`, or `"refused"`.
//!   - Unset: returns immediately (nothing drawn, no files, no seams, no `printing_tour` logs,
//!     no warnings).
//!   - Unknown value: logs a `WARN` naming `PRINTING_TOUR` or saying `"unknown"`, draws nothing,
//!     and touches no files or seams.
//! - Temporary folder: created with `tempfile`, used only for the tour's own exports; never writes
//!   outside that folder and never overwrites an earlier PDF. The fixture sets the root on its app.
//! - Export calls `Extension::export_pdf` with `PrintOptions { paper, page_numbers: true }` and
//!   `PdfDestination::Path(<folder>/<unique>.pdf)` (`destination=given`), so the save chooser is
//!   never called.
//! - Print calls `Extension::print` with `PrintOptions { paper: Paper::A4, page_numbers: true }`
//!   only when **Print** is pressed. Pressing **Print** while a print request is already open
//!   does nothing new (card disables or ignores the press: no second `print` group, no second
//!   seam job).
//! - Card template selectors (prefix `printing-tour`):
//!   - `printing-tour-card` (`yard_ui::Card`)
//!   - `printing-tour-title` (`Headline::new("Printing").size(HeadlineSize::Small)`)
//!   - Contiguous `printing-tour-group-<n>` (`CardScroll::reveal_group`), each with
//!     `printing-tour-group-<n>-heading` (`SectionHeader`) and at least one with
//!     `printing-tour-group-<n>-status` (`StatusLine`, 12 px muted)
//!   - `printing-tour-sample` (the fixed `RichText` sample)
//!   - `printing-tour-export-a4` (`Button` labelled `"Export A4"`)
//!   - `printing-tour-export-letter` (`Button` labelled `"Export Letter"`)
//!   - `printing-tour-print` (`Button` labelled `"Print"`)
//!     Cases draw: `export` draws A4 and Letter; `print` draws Print; `refused` draws A4 and Print.
//! - Status wording:
//!   - After export: `"Saved, <N> pages"` (or `"Saved, 1 page"`) and the exported file's name;
//!     the card also names the run's temporary folder.
//!   - After print: `"Cancelled"`, `"Handed off"`, or `"Unavailable"`.
//!   - After refusal: the `Refused` `Display` text.
//! - Sample content:
//!   - `export` and `print`: fixed rich-text sample with English and Vietnamese, bold, italic,
//!     code, a link, and a long paragraph (no emoji).
//!   - `refused`: sample containing an emoji so both export and print are refused.
//! - Logging:
//!   - On refusal, the tour emits a `tracing::info!` line under target `printing_tour...` without
//!     logging sample text, emoji, file name, folder path, or refusal reason text.
//!   - No `printing_tour` / `printing` / `print_layout` group or line uses sensitive fields
//!     (`text`, `path`, `name`, `file`, `folder`, `directory`, `printer`, `title`, `label`,
//!     `reason_text`).
//! - `yard_shell` seams used (`#[doc(hidden)]`, installed after boot and before any press):
//!   `set_pdf_chooser` (`PdfChooser`, `PdfChooserOutcome`), `set_pdf_writer` (`PdfWriter`,
//!   `default_pdf_writer`, `PdfTemporaryFile`, `PdfWriteError`, `PdfExportFailure`),
//!   `set_print_system` (`PrintSystem`), and `set_print_seam` (`PrintBackend::PdfKit` and
//!   `PrintBackend::Portal`, `PrintSeam`, `PrintJob`, `PrintOutcome`).

mod tour_cards_support;

use std::{
    collections::VecDeque,
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, TestAppContext, VisualTestContext, px};
use serde_json::json;
use tour_cards_support::{
    BootedTour, TourSpec, approx, lock_tests, no_menus, verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, click, draw, resize},
};
use tracing::Level;
use yard_shell::{
    PdfChooser, PdfChooserOutcome, PdfExportFailure, PdfTemporaryFile, PdfWriteError, PdfWriter,
    PrintBackend, PrintJob, PrintOutcome, PrintSeam, PrintSystem, default_pdf_writer,
    set_pdf_chooser, set_pdf_writer, set_print_seam, set_print_system,
};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads};
use yard_ui::{A11yPreferences, print_layout::Paper, set_system_a11y_preferences_for_test};

const ENV: &str = "PRINTING_TOUR";
const EXT_NAME: &str = "printing_tour";
const PREFIX: &str = "printing-tour";
const TITLE: &str = "Printing";

const SAMPLE: &str = "printing-tour-sample";
const BTN_A4: &str = "printing-tour-export-a4";
const BTN_LETTER: &str = "printing-tour-export-letter";
const BTN_PRINT: &str = "printing-tour-print";

const CASES: [&str; 4] = ["export", "print", "refused", "quit"];
const BTN_LONG: &str = "printing-tour-export-long";

const CANARY_DIR: &str = "CANARY_PRINTING_TOUR_DIR_5e1c";

/// `Refused` `Display` texts of `yard_ui::print_layout` (the reason a refusal shows).
const REASON_FRAGMENTS: [&str; 3] = [
    "writing direction",
    "cannot display some characters",
    "printable area is too small",
];

const FORBIDDEN_FIELDS: [&str; 10] = [
    "text",
    "path",
    "name",
    "file",
    "folder",
    "directory",
    "printer",
    "title",
    "label",
    "reason_text",
];

const ALLOWED_LAYOUT_FIELDS: [&str; 5] = [
    "span_count",
    "page_count",
    "refusal_count",
    "byte_count",
    "message",
];

// ---------------------------------------------------------------------------
// Environment, folder, and recording seams.
// ---------------------------------------------------------------------------

struct Guard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Guard {
    fn acquire() -> Self {
        let lock = lock_tests();
        capture_logs_on_all_threads(|_| {});
        tracing::callsite::rebuild_interest_cache();
        // SAFETY: every test holds `lock_tests()` while it changes env vars.
        unsafe { env::remove_var(ENV) };
        Self { _lock: lock }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: the lock is still held.
        unsafe { env::remove_var(ENV) };
    }
}

struct Environment {
    saved: Vec<(&'static str, Option<OsString>)>,
}

impl Environment {
    fn new() -> Self {
        Self { saved: Vec::new() }
    }

    fn set(&mut self, key: &'static str, value: Option<&std::ffi::OsStr>) {
        self.saved.push((key, env::var_os(key)));
        // SAFETY: every test holds `lock_tests()` while it changes env vars.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: the lock is still held.
        unsafe {
            for (key, value) in self.saved.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }
}

/// Parent of the tour's temporary folder, isolated from the harness's app home.
struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = env::temp_dir().join(format!(
            "{CANARY_DIR}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create test temp root");
        Self(root)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn pdf_files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "pdf") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

struct RecordingChooser(Arc<AtomicUsize>);

impl PdfChooser for RecordingChooser {
    fn choose(
        &self,
        _directory: &Path,
        _suggested_name: &str,
        _window: AnyWindowHandle,
        _cx: &mut App,
    ) -> oneshot::Receiver<PdfChooserOutcome> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        let _ = sender.send(PdfChooserOutcome::Cancelled);
        receiver
    }
}

/// Writes through the real writer and remembers every file it was asked to put in place.
struct RecordingWriter {
    real: Arc<dyn PdfWriter>,
    commits: Arc<Mutex<Vec<PathBuf>>>,
}

impl PdfWriter for RecordingWriter {
    fn write_temp(
        &self,
        temp: &mut PdfTemporaryFile,
        bytes: &[u8],
    ) -> Result<(), PdfExportFailure> {
        self.real.write_temp(temp, bytes)
    }

    fn commit_temp(
        &self,
        temp: &PdfTemporaryFile,
        target: &Path,
        overwrite: bool,
    ) -> Result<(), PdfWriteError> {
        self.commits.lock().unwrap().push(target.to_path_buf());
        assert!(!overwrite, "the tour must never overwrite a PDF");
        self.real.commit_temp(temp, target, overwrite)
    }

    fn remove_temp(&self, temp: &PdfTemporaryFile) -> Result<(), PdfExportFailure> {
        self.real.remove_temp(temp)
    }
}

/// A print seam the test answers by hand. Holds every job's bytes.
#[derive(Default)]
struct RecordingPrint {
    jobs: Mutex<Vec<Vec<u8>>>,
    open: Mutex<VecDeque<oneshot::Sender<PrintOutcome>>>,
}

impl PrintSeam for RecordingPrint {
    fn print(&self, job: PrintJob) -> oneshot::Receiver<PrintOutcome> {
        self.jobs.lock().unwrap().push(job.pdf);
        let (sender, receiver) = oneshot::channel();
        self.open.lock().unwrap().push_back(sender);
        receiver
    }
}

impl RecordingPrint {
    fn calls(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }

    fn answer(&self, outcome: PrintOutcome) {
        let sender = self
            .open
            .lock()
            .unwrap()
            .pop_front()
            .expect("an open print job to answer");
        let _ = sender.send(outcome);
    }
}

struct Seams {
    chooser_calls: Arc<AtomicUsize>,
    commits: Arc<Mutex<Vec<PathBuf>>>,
    print: Arc<RecordingPrint>,
}

// ---------------------------------------------------------------------------
// Booting.
// ---------------------------------------------------------------------------

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT_NAME)
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/printing_tour as \"printing_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

static TEMPLATE_TEMP_ROOT: OnceLock<PathBuf> = OnceLock::new();

fn init_template_tour(cx: &mut App, extension: &yard_shell::Extension) {
    let root = TEMPLATE_TEMP_ROOT.get().expect("template test temp root");
    printing_tour::set_temp_root_for_test(cx, root.clone());
    registered_extensions()[0].1(cx, extension);
}

fn spec(case: &'static str) -> TourSpec {
    let controls: &'static [&'static str] = match case {
        "export" => &[BTN_A4, BTN_LETTER],
        "print" => &[BTN_PRINT],
        "quit" => &[BTN_LONG],
        _ => &[BTN_A4, BTN_PRINT],
    };
    let spec = TourSpec::simple(
        EXT_NAME,
        PREFIX,
        ENV,
        case,
        &[(EXT_NAME, init_template_tour)],
    )
    .with_expected_titles(&[TITLE])
    .with_control_selectors(controls)
    .with_extra_children(&[SAMPLE]);
    if case == "print" || case == "quit" {
        spec.single_control()
    } else {
        spec
    }
}

struct LiveTour {
    cx: TestAppContext,
    app: TestApp,
    text: Arc<TextRecorder>,
    seams: Seams,
    root: TempRoot,
    _env: Environment,
}

impl LiveTour {
    /// Boots the application with the tour; installs the recording seams after boot.
    fn open(case: Option<&str>, system: PrintSystem) -> Self {
        let root = TempRoot::new();
        let mut env = Environment::new();
        for &var in tour_cards_support::ALL_TOUR_ENV_VARS {
            env.set(var, None);
        }
        env.set(ENV, case.map(std::ffi::OsStr::new));

        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.update(|cx| {
            printing_tour::set_temp_root_for_test(cx, root.0.clone());
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });
        let mut builder = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(json!({
                "theme": { "ui_font_size": 16., "ui_density": "default", "mode": "dark" },
                "accessibility": { "scale_text": false }
            }));
        for (name, init) in tour_cards_support::instrument_extensions(registered_extensions()) {
            builder = builder.extension(name, init);
        }
        let app = builder.boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);

        let seams = Seams {
            chooser_calls: Arc::new(AtomicUsize::new(0)),
            commits: Arc::default(),
            print: Arc::default(),
        };
        cx.update(|cx| {
            set_pdf_chooser(cx, Box::new(RecordingChooser(seams.chooser_calls.clone())));
            set_pdf_writer(
                cx,
                Arc::new(RecordingWriter {
                    real: default_pdf_writer(),
                    commits: seams.commits.clone(),
                }),
            );
            set_print_system(cx, system);
            set_print_seam(cx, PrintBackend::PdfKit, seams.print.clone());
            set_print_seam(cx, PrintBackend::Portal, seams.print.clone());
        });

        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, 1400., 1400.);
        let mut tour = Self {
            cx,
            app,
            text,
            seams,
            root,
            _env: env,
        };
        tour.visual().update(|window, _| window.activate_window());
        tour.redraw();
        tour
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn press(&mut self, selector: &'static str) {
        self.visual().update(|window, _| window.activate_window());
        self.redraw();
        click(&mut self.visual(), selector);
        self.cx.run_until_parked();
        self.redraw();
    }

    fn shaped_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text.lines.lock().unwrap().clone()
    }

    fn status_lines(&mut self) -> Vec<String> {
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.text
            .sized
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, size)| approx(*size, px(12.)))
            .map(|(text, _)| text.clone())
            .collect()
    }

    fn status(&mut self) -> String {
        self.status_lines().join(" | ")
    }

    fn assert_nothing_native(&self, context: &str) {
        assert!(
            !self.cx.did_prompt_for_new_path() && !self.cx.did_prompt_for_paths(),
            "{context}: the tour must never open a file dialog"
        );
        assert_eq!(
            self.cx.opened_url(),
            None,
            "{context}: the tour must never open a PDF or external URL"
        );
        assert_eq!(
            self.seams.chooser_calls.load(Ordering::SeqCst),
            0,
            "{context}: the tour exports to a given path, so it never calls the chooser"
        );
    }

    fn quit(self) {
        self.assert_nothing_native("quit");
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------

fn filtered_warnings(trace: &Trace) -> Vec<String> {
    let mut warnings = trace.warnings();
    if let Some(index) = warnings
        .iter()
        .position(|warning| warning == "Using fake HTTP client with 404 response")
    {
        warnings.remove(index);
    }
    warnings
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == name)
        .collect()
}

fn field(value: Option<&String>) -> &str {
    value.map(|value| value.trim_matches('"')).unwrap_or("")
}

/// The group opens at INFO with one field and ends with a single DEBUG `result` + `pages` line.
fn assert_terminal(
    trace: &Trace,
    group: &TraceGroup,
    expected_field: (&str, &str),
    result: &str,
    pages: usize,
) {
    assert_eq!(group.level, Level::INFO, "{group:#?}");
    assert_eq!(
        group.fields.len(),
        1,
        "{} must carry only {:?}: {group:#?}",
        group.name,
        expected_field.0
    );
    assert_eq!(
        field(group.fields.get(expected_field.0)),
        expected_field.1,
        "{group:#?}"
    );
    let lines = trace.lines_in(group);
    let result_lines: Vec<_> = lines
        .iter()
        .filter(|line| line.fields.contains_key("result"))
        .collect();
    assert_eq!(
        result_lines.len(),
        1,
        "{} must emit exactly one result line: {lines:#?}",
        group.name
    );
    let last = lines
        .last()
        .unwrap_or_else(|| panic!("{} must end with a DEBUG result line", group.name));
    assert_eq!(last.level, Level::DEBUG, "{}: {lines:#?}", group.name);
    assert_eq!(field(last.fields.get("result")), result, "{lines:#?}");
    assert_eq!(
        field(last.fields.get("pages")),
        pages.to_string(),
        "{}: {lines:#?}",
        group.name
    );
}

fn is_vietnamese_char(ch: char) -> bool {
    matches!(
        ch,
        'đ' | 'Đ' | 'ă' | 'Ă' | 'ơ' | 'Ơ' | 'ư' | 'Ư' | '\u{1EA0}'..='\u{1EF9}'
    )
}

fn is_emoji_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{2300}'..='\u{23FF}'
            | '\u{2600}'..='\u{27BF}'
            | '\u{2B00}'..='\u{2BFF}'
            | '\u{1F300}'..='\u{1FAFF}'
    )
}

/// Distinct text needles from the rendered sample that must never appear in any log line:
/// long shaped lines, Vietnamese words, and emoji characters.
fn sample_needles(lines: &[String]) -> Vec<String> {
    let mut needles = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.chars().count() >= 24 {
            needles.push(trimmed.to_lowercase());
        }
        for word in trimmed.split(|ch: char| !ch.is_alphabetic()) {
            if word.chars().any(is_vietnamese_char) && word.chars().count() >= 2 {
                needles.push(word.to_lowercase());
            }
        }
        for ch in trimmed.chars() {
            if is_emoji_char(ch) {
                needles.push(ch.to_string());
            }
        }
    }
    needles.sort();
    needles.dedup();
    needles
}

fn is_printing_target(target: &str) -> bool {
    target.starts_with(EXT_NAME) || target.contains("printing") || target.contains("print_layout")
}

/// No planted text in any log line: the temp root, folder, files, sample, emoji, and reasons.
fn assert_privacy_clean(trace: &Trace, planted: &[String], context: &str) {
    let mut dump = String::new();
    for group in trace.groups() {
        dump.push_str(&format!(
            "group({} {} {:?}) ",
            group.target, group.name, group.fields
        ));
        if is_printing_target(&group.target) || group.name == "pdf-export" || group.name == "print"
        {
            for key in group.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELDS.contains(&key.to_ascii_lowercase().as_str()),
                    "{context}: group {} logs sensitive field {key:?}",
                    group.name
                );
            }
        }
        if group.target.contains("print_layout") {
            assert_eq!(
                group.level,
                Level::TRACE,
                "{context}: print_layout group must be TRACE only: {group:#?}"
            );
            for key in group.fields.keys() {
                assert!(
                    ALLOWED_LAYOUT_FIELDS.contains(&key.as_str()),
                    "{context}: print_layout group logged unexpected field {key:?}: {group:#?}"
                );
            }
        }
    }
    for line in trace.lines() {
        dump.push_str(&format!(
            "line({} {:?} {:?}) ",
            line.target, line.message, line.fields
        ));
        if is_printing_target(&line.target) {
            for key in line.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELDS.contains(&key.to_ascii_lowercase().as_str()),
                    "{context}: line logs sensitive field {key:?}: {line:#?}"
                );
            }
        }
        if line.target.contains("print_layout") {
            assert_eq!(
                line.level,
                Level::TRACE,
                "{context}: print_layout line must be TRACE only: {line:#?}"
            );
            for key in line.fields.keys() {
                assert!(
                    ALLOWED_LAYOUT_FIELDS.contains(&key.as_str()),
                    "{context}: print_layout line logged unexpected field {key:?}: {line:#?}"
                );
            }
        }
    }
    for record in trace.records() {
        dump.push_str(&format!("record({} {:?}) ", record.target, record.message));
    }
    let lower = dump.to_lowercase();
    let canary = CANARY_DIR.to_lowercase();
    for needle in std::iter::once(canary.as_str())
        .chain(planted.iter().map(String::as_str))
        .chain(REASON_FRAGMENTS)
    {
        assert!(
            !lower.contains(needle),
            "{context}: planted text {needle:?} leaked into the logs:\n{dump}"
        );
    }
}

fn pdf_number(object: &lopdf::Object) -> Option<f32> {
    match object {
        lopdf::Object::Real(value) => Some(*value),
        lopdf::Object::Integer(value) => Some(*value as f32),
        _ => None,
    }
}

fn page_media_box(document: &lopdf::Document, page_id: lopdf::ObjectId) -> [f32; 4] {
    let mut current = document.get_dictionary(page_id).expect("page dictionary");
    loop {
        if let Ok(media) = current.get(b"MediaBox") {
            let array = document
                .dereference(media)
                .expect("MediaBox reference resolves")
                .1
                .as_array()
                .expect("MediaBox is an array");
            assert_eq!(array.len(), 4, "MediaBox must have 4 coordinates");
            return [
                pdf_number(&array[0]).expect("MediaBox x0"),
                pdf_number(&array[1]).expect("MediaBox y0"),
                pdf_number(&array[2]).expect("MediaBox x1"),
                pdf_number(&array[3]).expect("MediaBox y1"),
            ];
        }
        let parent = current
            .get(b"Parent")
            .expect("page without MediaBox must have a Parent node");
        current = document
            .dereference(parent)
            .expect("Parent reference resolves")
            .1
            .as_dict()
            .expect("Parent is a dictionary");
    }
}

fn assert_pdf_document(document: &lopdf::Document, paper: Paper) -> usize {
    let pages = document.get_pages();
    assert!(!pages.is_empty(), "PDF must have at least one page");
    let (width, height) = paper.size_pt();
    let mut extracted = String::new();
    for (&page_num, &page_id) in &pages {
        let [x0, y0, x1, y1] = page_media_box(document, page_id);
        assert!(
            x0.abs() < 0.01
                && y0.abs() < 0.01
                && (x1 - width).abs() < 0.5
                && (y1 - height).abs() < 0.5,
            "{paper:?} page {page_num}: MediaBox [{x0} {y0} {x1} {y1}] must be {width} x {height}"
        );
        let text = document.extract_text(&[page_num]).unwrap_or_else(|err| {
            panic!("{paper:?} page {page_num} text extraction failed: {err}")
        });
        assert!(
            !text.contains('\u{FFFD}'),
            "{paper:?} page {page_num} extracted replacement char: {text:?}"
        );
        assert!(
            text.contains(&page_num.to_string()),
            "{paper:?} page {page_num} must include its page number: {text:?}"
        );
        extracted.push_str(&text);
    }
    assert!(
        extracted.chars().any(is_vietnamese_char),
        "{paper:?} extracted PDF text must preserve Vietnamese sample text: {extracted:?}"
    );
    pages.len()
}

fn assert_exported_pdf(path: &Path, paper: Paper) -> usize {
    let document = lopdf::Document::load(path).expect("the exported PDF reopens");
    assert_pdf_document(&document, paper)
}

/// The page count right after `"Saved"` in the status line.
fn saved_pages(status: &str) -> Option<usize> {
    let line = status.split(" | ").find(|line| line.contains("Saved"))?;
    let (_, after_saved) = line.split_once("Saved")?;
    after_saved
        .split(|ch: char| !ch.is_ascii_digit())
        .find_map(|token| token.parse().ok())
}

fn tour_info_count(trace: &Trace) -> usize {
    trace
        .lines()
        .into_iter()
        .filter(|line| line.level == Level::INFO && line.target.starts_with(EXT_NAME))
        .count()
}

// ---------------------------------------------------------------------------
// Unset and unknown.
// ---------------------------------------------------------------------------

#[test]
fn unset_printing_tour_does_nothing_and_logs_no_warning() {
    let _guard = Guard::acquire();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1400.).shaped_lines();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(None, PrintSystem::MacOs);
        let spec = spec("export");
        {
            let mut visual = tour.visual();
            for selector in [
                spec.card_selector(),
                spec.title_selector(),
                spec.group_selector(0),
                SAMPLE,
                BTN_A4,
                BTN_LETTER,
                BTN_PRINT,
            ] {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "unset {ENV} must not draw {selector:?}"
                );
            }
        }
        assert_eq!(tour.shaped_lines(), baseline, "unset {ENV} draws nothing");
        assert!(
            pdf_files(&tour.root.0).is_empty(),
            "unset {ENV} exports nothing"
        );
        assert!(tour.seams.commits.lock().unwrap().is_empty());
        assert_eq!(tour.seams.print.calls(), 0, "unset {ENV} prints nothing");
        tour.assert_nothing_native("unset");
        assert!(groups_named(trace, "pdf-export").is_empty());
        assert!(groups_named(trace, "print").is_empty());
        let tour_lines: Vec<_> = trace
            .lines()
            .into_iter()
            .filter(|line| line.target.starts_with(EXT_NAME))
            .collect();
        assert!(
            tour_lines.is_empty(),
            "unset {ENV} must emit no {EXT_NAME} trace lines: {tour_lines:#?}"
        );
        assert!(
            filtered_warnings(trace).is_empty(),
            "unset {ENV} must log no warning: {:?}",
            filtered_warnings(trace)
        );
        trace.assert_no_errors();
        tour.quit();
    });
}

#[test]
fn unknown_printing_tour_case_warns_and_draws_nothing() {
    let _guard = Guard::acquire();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1400.).shaped_lines();

    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("unknown-printing-case"), PrintSystem::MacOs);
        let spec = spec("export");
        {
            let mut visual = tour.visual();
            for selector in [
                spec.card_selector(),
                spec.title_selector(),
                spec.group_selector(0),
                SAMPLE,
                BTN_A4,
                BTN_LETTER,
                BTN_PRINT,
            ] {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "unknown {ENV} case must not draw {selector:?}"
                );
            }
        }
        tour_cards_support::assert_refused_text(
            tour.shaped_lines(),
            &baseline,
            "printing_tour",
            true,
        );
        assert!(pdf_files(&tour.root.0).is_empty());
        assert!(tour.seams.commits.lock().unwrap().is_empty());
        assert_eq!(tour.seams.print.calls(), 0);
        assert!(groups_named(trace, "pdf-export").is_empty());
        assert!(groups_named(trace, "print").is_empty());
        tour.assert_nothing_native("unknown");

        let warnings = filtered_warnings(trace);
        assert!(
            warnings.iter().any(|message| {
                message.contains(ENV) || message.to_ascii_lowercase().contains("unknown")
            }),
            "unknown {ENV} case must log a WARN naming {ENV} or saying unknown: {warnings:?}"
        );
        trace.assert_no_errors();
        assert_privacy_clean(trace, &[], "unknown-case");
        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// The card.
// ---------------------------------------------------------------------------

#[test]
fn printing_tour_follows_the_shared_card_template_in_all_cases() {
    let _guard = Guard::acquire();
    let root = TempRoot::new();
    TEMPLATE_TEMP_ROOT.set(root.0.clone()).unwrap();
    for case in CASES {
        verify_tour_card_template_with_env(spec(case), case);
        // SAFETY: the guard holds `lock_tests()`.
        unsafe { env::remove_var(ENV) };
    }
    assert!(
        pdf_files(&root.0).is_empty(),
        "rendering the card template must not export any PDF"
    );
}

// ---------------------------------------------------------------------------
// export
// ---------------------------------------------------------------------------

#[test]
fn export_case_draws_the_sample_and_exports_nothing_before_a_press() {
    let _guard = Guard::acquire();
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("export"), PrintSystem::MacOs);
        {
            let mut visual = tour.visual();
            for selector in [SAMPLE, BTN_A4, BTN_LETTER] {
                assert!(
                    visual.debug_bounds(selector).is_some(),
                    "{selector} is drawn"
                );
            }
            assert!(
                visual.debug_bounds(BTN_PRINT).is_none(),
                "export case must not draw Print"
            );
        }
        let lines = tour.shaped_lines();
        assert!(
            lines.iter().any(|line| line.trim() == TITLE),
            "the card is titled {TITLE:?}: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("Export A4")),
            "Export A4 is labelled: {lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("Export Letter")),
            "Export Letter is labelled: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.chars().any(is_vietnamese_char)),
            "the fixed sample includes Vietnamese: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.chars().any(is_emoji_char)),
            "the export sample contains no emoji: {lines:?}"
        );
        assert!(
            pdf_files(&tour.root.0).is_empty(),
            "nothing is exported by itself"
        );
        assert_eq!(
            fs::read_dir(&tour.root.0).unwrap().count(),
            0,
            "the export folder itself waits for the first export"
        );
        assert!(tour.seams.commits.lock().unwrap().is_empty());
        assert_eq!(tour.seams.print.calls(), 0);
        assert!(groups_named(trace, "pdf-export").is_empty());
        tour.assert_nothing_native("export-idle");
        tour.quit();
    });
}

#[test]
fn each_export_writes_a_new_pdf_that_reopens_with_the_right_paper_and_page_count() {
    let _guard = Guard::acquire();
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("export"), PrintSystem::MacOs);
        let mut planted = sample_needles(&tour.shaped_lines());
        assert!(
            !planted.is_empty(),
            "the sample has a long paragraph and Vietnamese text"
        );

        tour.press(BTN_A4);
        let first = pdf_files(&tour.root.0);
        assert_eq!(first.len(), 1, "Export A4 writes one PDF: {first:?}");
        let a4_pages = assert_exported_pdf(&first[0], Paper::A4);
        let status = tour.status();
        assert_eq!(
            saved_pages(&status),
            Some(a4_pages),
            "the status line shows the A4 page count {a4_pages}: {status}"
        );
        let a4_name = first[0].file_name().unwrap().to_str().unwrap().to_owned();
        let card_text = tour.shaped_lines().join(" ");
        assert!(
            card_text.contains(&a4_name),
            "the card names the exported A4 file {a4_name:?}: {card_text:?}"
        );
        let folder = first[0].parent().unwrap().to_path_buf();
        assert_ne!(folder, tour.root.0, "the tour writes into its own folder");
        let folder_name = folder.file_name().unwrap().to_str().unwrap().to_owned();
        let compact_card: String = card_text.chars().filter(|ch| !ch.is_whitespace()).collect();
        assert!(
            compact_card.contains(&folder_name),
            "the card names the run's temporary folder {folder_name:?}: {card_text:?}"
        );
        let first_bytes = fs::read(&first[0]).unwrap();

        tour.press(BTN_LETTER);
        let second = pdf_files(&tour.root.0);
        assert_eq!(
            second.len(),
            2,
            "Export Letter adds a second PDF: {second:?}"
        );
        let letter = second
            .iter()
            .find(|path| **path != first[0])
            .expect("a new file")
            .clone();
        let letter_pages = assert_exported_pdf(&letter, Paper::Letter);
        let letter_status = tour.status();
        assert_eq!(
            saved_pages(&letter_status),
            Some(letter_pages),
            "the status line shows the Letter page count {letter_pages}: {letter_status}"
        );
        let letter_name = letter.file_name().unwrap().to_str().unwrap().to_owned();
        let letter_card_text = tour.shaped_lines().join(" ");
        assert!(
            letter_card_text.contains(&letter_name),
            "the card names the exported Letter file {letter_name:?}: {letter_card_text:?}"
        );
        assert_eq!(
            fs::read(&first[0]).unwrap(),
            first_bytes,
            "the A4 file is untouched"
        );

        tour.press(BTN_A4);
        let third = pdf_files(&tour.root.0);
        assert_eq!(
            third.len(),
            3,
            "exporting A4 again does not replace the earlier file"
        );
        assert_eq!(fs::read(&first[0]).unwrap(), first_bytes, "still untouched");
        let again = third
            .iter()
            .find(|path| !second.contains(path))
            .expect("a new file")
            .clone();
        assert_eq!(assert_exported_pdf(&again, Paper::A4), a4_pages);
        assert!(
            third
                .iter()
                .all(|path| path.parent() == Some(folder.as_path())),
            "every PDF is in the tour's folder: {third:?}"
        );

        let commits = tour.seams.commits.lock().unwrap().clone();
        assert_eq!(commits.len(), 3, "each export commits once: {commits:?}");
        assert!(
            commits
                .iter()
                .all(|path| path.parent() == Some(folder.as_path()))
        );
        tour.assert_nothing_native("export");
        assert_eq!(tour.seams.print.calls(), 0, "export never prints");

        let groups = groups_named(trace, "pdf-export");
        assert_eq!(
            groups.len(),
            3,
            "one pdf-export group per press: {groups:#?}"
        );
        let expected = [a4_pages, letter_pages, a4_pages];
        for (group, pages) in groups.iter().zip(expected) {
            assert_terminal(trace, group, ("destination", "given"), "saved", pages);
        }
        trace.assert_no_errors();
        assert!(
            filtered_warnings(trace).is_empty(),
            "{:?}",
            filtered_warnings(trace)
        );

        planted.extend(
            third
                .iter()
                .map(|path| path.file_name().unwrap().to_str().unwrap().to_lowercase()),
        );
        planted.push(folder.to_string_lossy().to_lowercase());
        planted.push(folder_name.to_lowercase());
        assert_privacy_clean(trace, &planted, "export");
        tour.quit();
    });
}

// ---------------------------------------------------------------------------
// print
// ---------------------------------------------------------------------------

#[test]
fn print_case_calls_the_seam_only_on_print_and_shows_each_outcome() {
    let _guard = Guard::acquire();
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("print"), PrintSystem::MacOs);
        {
            let mut visual = tour.visual();
            assert!(visual.debug_bounds(SAMPLE).is_some());
            assert!(visual.debug_bounds(BTN_PRINT).is_some());
            assert!(
                visual.debug_bounds(BTN_A4).is_none(),
                "print case must not draw Export A4"
            );
            assert!(
                visual.debug_bounds(BTN_LETTER).is_none(),
                "print case must not draw Export Letter"
            );
        }
        let planted = sample_needles(&tour.shaped_lines());
        assert!(
            !planted.is_empty(),
            "the print sample has a long paragraph and Vietnamese text"
        );
        assert_eq!(tour.seams.print.calls(), 0, "nothing prints by itself");
        assert!(groups_named(trace, "print").is_empty());

        tour.press(BTN_PRINT);
        assert_eq!(tour.seams.print.calls(), 1, "Print opens one job");
        let pdf = tour.seams.print.jobs.lock().unwrap()[0].clone();
        let document = lopdf::Document::load_mem(&pdf).expect("the printed bytes are a PDF");
        let pages = assert_pdf_document(&document, Paper::A4);

        tour.press(BTN_PRINT);
        assert_eq!(
            tour.seams.print.calls(),
            1,
            "a second Print while one is open adds no job"
        );
        assert_eq!(
            groups_named(trace, "print").len(),
            1,
            "a second Print while one is open adds no group"
        );

        tour.seams.print.answer(PrintOutcome::Cancelled);
        tour.cx.run_until_parked();
        assert!(tour.status().contains("Cancelled"), "{}", tour.status());

        tour.press(BTN_PRINT);
        assert_eq!(tour.seams.print.calls(), 2, "Print works again once closed");
        tour.seams.print.answer(PrintOutcome::HandedOff);
        tour.cx.run_until_parked();
        let status = tour.status();
        assert!(status.contains("Handed off"), "{status}");
        assert!(!status.contains("Cancelled"), "{status}");

        assert!(
            pdf_files(&tour.root.0).is_empty(),
            "printing writes no file"
        );
        assert!(tour.seams.commits.lock().unwrap().is_empty());
        tour.assert_nothing_native("print");

        let groups = groups_named(trace, "print");
        assert_eq!(groups.len(), 2, "one print group per job: {groups:#?}");
        for (group, result) in groups.iter().zip(["cancelled", "handed-off"]) {
            assert_terminal(trace, group, ("backend", "pdfkit"), result, pages);
        }
        trace.assert_no_errors();
        assert!(
            filtered_warnings(trace).is_empty(),
            "{:?}",
            filtered_warnings(trace)
        );
        assert_privacy_clean(trace, &planted, "print");
        tour.quit();
    });
}

#[test]
fn print_case_shows_unavailable_when_the_system_has_no_print_backend() {
    let _guard = Guard::acquire();
    for (label, system) in [
        ("other", PrintSystem::Other),
        ("linux-no-portal", PrintSystem::Linux { portal: false }),
    ] {
        capture_logs_on_all_threads(|trace| {
            let mut tour = LiveTour::open(Some("print"), system);
            let planted = sample_needles(&tour.shaped_lines());
            tour.press(BTN_PRINT);
            let status = tour.status();
            assert!(
                status.contains("Unavailable"),
                "{label}: expected Unavailable, got {status}"
            );
            assert_eq!(
                tour.seams.print.calls(),
                0,
                "{label}: no backend, no seam call"
            );
            assert!(pdf_files(&tour.root.0).is_empty());
            tour.assert_nothing_native(label);

            let groups = groups_named(trace, "print");
            assert_eq!(groups.len(), 1, "{label}: {groups:#?}");
            assert_terminal(trace, &groups[0], ("backend", "none"), "unavailable", 0);
            trace.assert_no_errors();
            assert!(
                filtered_warnings(trace).is_empty(),
                "{label}: {:?}",
                filtered_warnings(trace)
            );
            assert_privacy_clean(trace, &planted, label);
            tour.quit();
        });
    }
}

// ---------------------------------------------------------------------------
// refused
// ---------------------------------------------------------------------------

#[test]
fn refused_case_refuses_export_and_print_with_a_reason_and_writes_nothing() {
    let _guard = Guard::acquire();
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("refused"), PrintSystem::MacOs);
        {
            let mut visual = tour.visual();
            for selector in [SAMPLE, BTN_A4, BTN_PRINT] {
                assert!(
                    visual.debug_bounds(selector).is_some(),
                    "refused case draws {selector}"
                );
            }
            assert!(
                visual.debug_bounds(BTN_LETTER).is_none(),
                "refused case must not draw Export Letter"
            );
        }
        let lines = tour.shaped_lines();
        assert!(
            lines.iter().any(|line| line.chars().any(is_emoji_char)),
            "the refused sample contains an emoji: {lines:?}"
        );
        let planted = sample_needles(&lines);
        assert!(pdf_files(&tour.root.0).is_empty());
        assert_eq!(tour.seams.print.calls(), 0);
        assert!(groups_named(trace, "pdf-export").is_empty());
        assert!(groups_named(trace, "print").is_empty());
        let infos_before = tour_info_count(trace);

        tour.press(BTN_A4);
        let status = tour.status().to_lowercase();
        assert!(
            REASON_FRAGMENTS
                .iter()
                .any(|reason| status.contains(reason)),
            "Export A4 shows the reason: {status}"
        );
        assert!(
            !status.contains("saved"),
            "a refused export is not saved: {status}"
        );
        let infos_after_export = tour_info_count(trace);
        assert!(
            infos_after_export > infos_before,
            "export refusal must log an INFO line under {EXT_NAME}: {:#?}",
            trace.lines()
        );

        tour.press(BTN_PRINT);
        let status = tour.status().to_lowercase();
        assert!(
            REASON_FRAGMENTS
                .iter()
                .any(|reason| status.contains(reason)),
            "Print shows the reason: {status}"
        );
        assert!(
            !status.contains("handed off") && !status.contains("cancelled"),
            "a refused print must not read Handed off or Cancelled: {status}"
        );
        let infos_after_print = tour_info_count(trace);
        assert!(
            infos_after_print > infos_after_export,
            "print refusal must log an INFO line under {EXT_NAME}: {:#?}",
            trace.lines()
        );

        assert!(
            pdf_files(&tour.root.0).is_empty(),
            "a refusal writes no file"
        );
        assert!(
            tour.seams.commits.lock().unwrap().is_empty(),
            "the writer is never reached"
        );
        assert_eq!(
            tour.seams.print.calls(),
            0,
            "the print seam is never called"
        );
        tour.assert_nothing_native("refused");

        let exports = groups_named(trace, "pdf-export");
        assert_eq!(exports.len(), 1, "{exports:#?}");
        assert_terminal(trace, &exports[0], ("destination", "given"), "refused", 0);
        let prints = groups_named(trace, "print");
        assert_eq!(prints.len(), 1, "{prints:#?}");
        assert_terminal(trace, &prints[0], ("backend", "pdfkit"), "refused", 0);

        trace.assert_no_errors();
        assert!(
            filtered_warnings(trace).is_empty(),
            "{:?}",
            filtered_warnings(trace)
        );
        assert_privacy_clean(trace, &planted, "refused");
        tour.quit();
    });
}

#[test]
fn quit_case_draws_its_card_and_starts_a_private_export_job() {
    let _guard = Guard::acquire();
    capture_logs_on_all_threads(|trace| {
        let mut tour = LiveTour::open(Some("quit"), PrintSystem::MacOs);
        assert!(tour.visual().debug_bounds(BTN_LONG).is_some());
        let lines = tour.shaped_lines();
        assert!(lines.iter().any(|line| line == TITLE));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Export a long document"))
        );
        assert!(pdf_files(&tour.root.0).is_empty());
        // Dispatch without draining background work so the real long layout has
        // not started when we inspect the export's registered job.
        let mut visual = tour.visual();
        let position = visual.debug_bounds(BTN_LONG).unwrap().center();
        visual.update(|window, cx| {
            window.dispatch_event(
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    modifiers: Default::default(),
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position,
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    modifiers: Default::default(),
                }),
                cx,
            );
        });
        let jobs = tour.cx.read(yard_shell::background_jobs_snapshot);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].title, "Export PDF");
        assert!(matches!(
            jobs[0].state,
            yard_shell::JobState::Queued | yard_shell::JobState::Running
        ));
        tour.assert_nothing_native("quit");
        // Closing the owner cancels before layout; this test exercises the tour's
        // button and job registration, not the platform's quit protocol.
        visual.update(|window, _| window.remove_window());
        tour.cx.run_until_parked();
        assert!(pdf_files(&tour.root.0).is_empty());
        assert_privacy_clean(
            trace,
            &[tour.root.0.to_string_lossy().to_lowercase()],
            "quit",
        );
        trace.assert_no_errors();
        tour.quit();
    });
}
