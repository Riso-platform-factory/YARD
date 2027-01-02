//! General scaling tests for `#86 markdown`: catches quadratic regressions as
//! a class across repeated small-unit generators by checking `set_text`
//! wall-clock scaling (8x size -> < 16x time), so full background parses stay
//! linear.

use gpui::{
    AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use std::{
    fmt::Write as _,
    io::Read,
    process::Stdio,
    time::{Duration, Instant},
};
use yard_ui::{Markdown, bind_rich_text_keys, v_flex};

type DocGenerator = fn(usize) -> String;

const SCALE_FACTOR: usize = 8;
const MAX_SET_TEXT_RATIO: f64 = 16.0;
const SET_TEXT_TRIALS: usize = 3;
const MAX_SET_TEXT_TRIALS: usize = 15;
const CHILD_DEADLINE: Duration = Duration::from_secs(90);

struct AppInitialized;
impl gpui::Global for AppInitialized {}

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<AppInitialized>() {
            cx.set_global(AppInitialized);
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            yard_ui::register_text_menu_provider(cx);
            bind_rich_text_keys(cx);
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn run_isolated_with_deadline(test_name: &str, deadline: Duration) -> bool {
    const GUARD: &str = "YARD_MD_SCALING_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env(GUARD, test_name)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut child_stdout = child.stdout.take().expect("piped child stdout");
    let mut child_stderr = child.stderr.take().expect("piped child stderr");
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stdout.read_to_end(&mut buf);
        buf
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stderr.read_to_end(&mut buf);
        buf
    });

    let end = Instant::now() + deadline;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let reaped = child.wait();
            let stdout = stdout_reader.join().unwrap_or_default();
            let stderr = stderr_reader.join().unwrap_or_default();
            panic!(
                "isolated scaling test `{test_name}` exceeded deadline of {deadline:?} (killed and reaped: {reaped:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr),
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    .unwrap();

    let stdout_bytes = stdout_reader.join().unwrap_or_default();
    let stderr_bytes = stderr_reader.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);

    assert!(
        status.success(),
        "isolated scaling test `{test_name}` failed or aborted (status={status}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    assert!(
        stdout.contains("1 passed; 0 failed"),
        "isolated scaling test `{test_name}` must run and pass exactly 1 test (`1 passed; 0 failed`), got:\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    true
}

struct ScalingHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for ScalingHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .track_focus(&self.root)
            .child(div().w(self.width).child(self.markdown.clone()))
    }
}

struct ScalingFixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
}

impl ScalingFixture {
    fn open(cx: &mut TestAppContext) -> Self {
        init_app(cx);
        let window = cx.open_window(size(px(640.), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| Markdown::new("", window, cx).label("Scaling doc"));
            ScalingHost {
                root: cx.focus_handle(),
                markdown,
                width: px(600.),
            }
        });
        let markdown = window
            .read_with(cx, |host, _| host.markdown.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        Self { visual, markdown }
    }

    fn time_set_text(&mut self, doc: &str) -> Duration {
        let parses_before = self
            .markdown
            .read_with(&self.visual, |md, _| md.parses_run());
        let start = Instant::now();
        self.visual.update(|_, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_text(doc, cx);
            })
        });
        self.visual.run_until_parked();
        let elapsed = start.elapsed();
        assert!(
            self.markdown
                .read_with(&self.visual, |md, _| md.parses_run())
                > parses_before,
            "expected set_text parse to finish before stopping the timer"
        );
        elapsed
    }
}

struct ScalingGenerator {
    name: &'static str,
    small_n: usize,
    build: DocGenerator,
}

fn gen_reference_definitions(n: usize) -> String {
    let mut out = String::with_capacity(n * 44);
    for i in 0..n {
        let _ = writeln!(out, "[r{i}]: https://example.com/{i} \"title {i}\"");
    }
    out
}

fn gen_multiline_titles_and_destinations(n: usize) -> String {
    let mut out = String::with_capacity(n * 64);
    for i in 0..n {
        let _ = writeln!(
            out,
            "[m{i}]:\nhttps://example.com/{i}\n\"title line 1\ntitle line 2\"\n"
        );
    }
    out
}

fn gen_bracket_lines_in_def_titles(n: usize) -> String {
    let mut out = String::with_capacity(n * 72);
    for i in 0..n {
        let _ = writeln!(
            out,
            "[b{i}]: https://example.com/{i} \"title\n[ordinary line\n[second bracket\nend\"\n"
        );
    }
    out
}

fn gen_bracket_lines_in_one_multiline_title(n: usize) -> String {
    let mut out = String::with_capacity(n * 22 + 32);
    out.push_str("[r]: https://example.com \"title\n");
    for _ in 0..n {
        out.push_str("[ordinary title line\n");
    }
    out.push_str("end\"");
    out
}

fn gen_backslashes_in_def_titles(n: usize) -> String {
    let mut out = String::with_capacity(n * 48);
    for i in 0..n {
        let _ = writeln!(out, "[bs{i}]: https://example.com/{i}\n\"title\\\\\\x\"\n");
    }
    out
}

fn gen_backslashes_in_paragraphs(n: usize) -> String {
    let mut out = String::with_capacity(n * 32);
    for _ in 0..n {
        out.push_str("\\*a\\\\b\\&amp;\\[\\]\\\\\n\n");
    }
    out
}

fn gen_blank_and_whitespace_lines(n: usize) -> String {
    let mut out = String::with_capacity(n * 10 + 48);
    out.push_str("[r]: https://example.com\n");
    for _ in 0..n {
        out.push_str("   \t  \n\n");
    }
    out.push_str("Tail.\n");
    out
}

fn gen_nested_quotes_and_lists_with_definitions(n: usize) -> String {
    let mut out = String::with_capacity(n * 52 + 48);
    out.push_str("[r]: https://x.com\n\"not a title\n\n");
    for _ in 0..n {
        out.push_str("> - > [d]: https://y.com \"t\"\n>   - nested item\n\n");
    }
    out
}

fn gen_link_brackets(n: usize) -> String {
    let mut out = String::with_capacity(n * 44);
    for _ in 0..n {
        out.push_str("[a](https://example.com) [[[[b]]]] [c]\n\n");
    }
    out
}

fn gen_emphasis_runs(n: usize) -> String {
    let mut out = String::with_capacity(n * 44);
    for _ in 0..n {
        out.push_str("***a*** __b__ ~~c~~ *d* _e_ **f** *_*_\n\n");
    }
    out
}

fn gen_table_rows_per_table(n: usize) -> String {
    let mut out = String::with_capacity(n * 52);
    for _ in 0..n {
        out.push_str("| h1 | h2 |\n| -- | -- |\n| a | b |\n| c | d |\n\n");
    }
    out
}

fn gen_single_table_many_rows(n: usize) -> String {
    let mut out = String::with_capacity(n * 12 + 24);
    out.push_str("| h1 | h2 |\n| -- | -- |\n");
    for _ in 0..n {
        out.push_str("| a | b |\n");
    }
    out
}

fn gen_flags(n: usize) -> String {
    let mut out = String::with_capacity(n * 44);
    for _ in 0..n {
        out.push_str("🇦🇧🇨🇩🇪🇫🇬🇭 flag\n\n");
    }
    out
}

/// `n` quotes nested in each other, then one word (#206).
fn gen_deep_quote_nesting(n: usize) -> String {
    format!("{}a", ">".repeat(n))
}

/// `n` lists nested in each other, then one word, which keeps the line from
/// being a thematic break (#206).
fn gen_deep_list_nesting(n: usize) -> String {
    format!("{}a", "- ".repeat(n))
}

const GENERATORS: &[ScalingGenerator] = &[
    ScalingGenerator {
        name: "reference_definitions",
        small_n: 200,
        build: gen_reference_definitions,
    },
    ScalingGenerator {
        name: "multiline_titles_and_destinations",
        small_n: 150,
        build: gen_multiline_titles_and_destinations,
    },
    ScalingGenerator {
        name: "bracket_lines_in_def_titles",
        small_n: 150,
        build: gen_bracket_lines_in_def_titles,
    },
    ScalingGenerator {
        name: "bracket_lines_in_one_multiline_title",
        small_n: 250,
        build: gen_bracket_lines_in_one_multiline_title,
    },
    ScalingGenerator {
        name: "backslashes_in_def_titles",
        small_n: 150,
        build: gen_backslashes_in_def_titles,
    },
    ScalingGenerator {
        name: "backslashes_in_paragraphs",
        small_n: 200,
        build: gen_backslashes_in_paragraphs,
    },
    ScalingGenerator {
        name: "blank_and_whitespace_lines",
        small_n: 400,
        build: gen_blank_and_whitespace_lines,
    },
    ScalingGenerator {
        name: "nested_quotes_and_lists_with_definitions",
        small_n: 120,
        build: gen_nested_quotes_and_lists_with_definitions,
    },
    ScalingGenerator {
        name: "link_brackets",
        small_n: 200,
        build: gen_link_brackets,
    },
    ScalingGenerator {
        name: "emphasis_runs",
        small_n: 200,
        build: gen_emphasis_runs,
    },
    ScalingGenerator {
        name: "table_rows_per_table",
        small_n: 120,
        build: gen_table_rows_per_table,
    },
    ScalingGenerator {
        name: "single_table_many_rows",
        small_n: 200,
        build: gen_single_table_many_rows,
    },
    ScalingGenerator {
        name: "flags",
        small_n: 200,
        build: gen_flags,
    },
    ScalingGenerator {
        name: "deep_quote_nesting",
        small_n: 2_000,
        build: gen_deep_quote_nesting,
    },
    ScalingGenerator {
        name: "deep_list_nesting",
        small_n: 1_000,
        build: gen_deep_list_nesting,
    },
];

#[gpui::test]
fn markdown_scaling_set_text_stays_near_linear(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "markdown_scaling_set_text_stays_near_linear",
        CHILD_DEADLINE,
    ) {
        return;
    }

    let mut fixture = ScalingFixture::open(cx);
    let mut failures = Vec::new();
    let mut report = Vec::new();

    for generator in GENERATORS {
        let small_n = generator.small_n;
        let large_n = small_n * SCALE_FACTOR;
        let warmup = (generator.build)(8);
        let small_doc = (generator.build)(small_n);
        let large_doc = (generator.build)(large_n);

        eprintln!(
            "starting generator `{}` (N={small_n} -> {large_n})",
            generator.name
        );

        fixture.time_set_text(&warmup);

        let mut min_small = Duration::MAX;
        let mut min_large = Duration::MAX;
        let mut trials = 0;
        let mut set_text_ratio = 0.0;
        while trials < MAX_SET_TEXT_TRIALS {
            let (d_small, d_large) = if trials % 2 == 0 {
                (
                    fixture.time_set_text(&small_doc),
                    fixture.time_set_text(&large_doc),
                )
            } else {
                let d_large = fixture.time_set_text(&large_doc);
                let d_small = fixture.time_set_text(&small_doc);
                (d_small, d_large)
            };
            trials += 1;
            min_small = min_small.min(d_small);
            min_large = min_large.min(d_large);

            let baseline = min_small.max(Duration::from_micros(500));
            set_text_ratio = min_large.as_secs_f64() / baseline.as_secs_f64();
            if trials >= SET_TEXT_TRIALS && set_text_ratio < MAX_SET_TEXT_RATIO {
                break;
            }
            if (SET_TEXT_TRIALS..MAX_SET_TEXT_TRIALS).contains(&trials) {
                eprintln!(
                    "retrying generator `{}` after trial {trials}/{MAX_SET_TEXT_TRIALS}: \
                     {min_large:?} vs {min_small:?} (ratio {set_text_ratio:.2}x >= {MAX_SET_TEXT_RATIO:.1}x)",
                    generator.name
                );
            }
        }

        if set_text_ratio >= MAX_SET_TEXT_RATIO {
            failures.push(format!(
                "generator `{}`: set_text at 8x size (N={small_n} -> {large_n}, bytes={} -> {}) \
                 took {min_large:?} vs {min_small:?} after {trials} trials \
                 (ratio {set_text_ratio:.2}x >= {MAX_SET_TEXT_RATIO:.1}x)",
                generator.name,
                small_doc.len(),
                large_doc.len(),
            ));
        }

        report.push(format!(
            "  {}: set_text {min_small:?} -> {min_large:?} ({set_text_ratio:.2}x, {trials} trials)",
            generator.name
        ));
    }

    assert!(
        failures.is_empty(),
        "Markdown scaling regression detected:\n{}\n\nAll generators:\n{}",
        failures.join("\n"),
        report.join("\n")
    );
}
