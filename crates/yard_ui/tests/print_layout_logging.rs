//! Lifecycle trace, diagnostic log, and privacy tests for `yard_ui/print_layout`:
//! verifies that layout and PDF encoding (including refusals) open spans and emit
//! events at `TRACE` only, carry only the exact allowlist of numeric count fields,
//! emit no diagnostic errors, and never leak planted document text, link labels,
//! link URLs, or refused text.
//!
//! Uses a typed `Visit` subscriber (`support/typed_trace.rs`) to distinguish
//! numeric count fields from strings and verify that every span was entered.
//!
//! Assumed API and seams are documented in `support/print_layout.rs`.

#[path = "support/typed_trace.rs"]
mod typed_trace;

use std::cell::Cell;
use tracing::Level;
use typed_trace::{
    Captured, DiagnosticRecord, EventRecord, SpanRecord, capture_scoped, lock_logging,
};
use yard_ui::{
    RichText, Span,
    print_layout::{
        Paper, PrintDocument, PrintOptions, layout, layout_until, layout_with_geometry, write_pdf,
    },
};

const CANARY_BODY: &str = "printcanarybody11a1";
const CANARY_BOLD: &str = "printcanarybold22b2";
const CANARY_ITALIC: &str = "printcanaryital33c3";
const CANARY_CODE: &str = "printcanarycode44d4";
const CANARY_LINK_LABEL: &str = "printcanarylabel55e5";
const CANARY_LINK_HOST: &str = "printcanaryhost66f6.invalid";
const CANARY_LINK_TOKEN: &str = "printcanarytok77g7";
const CANARY_LINK_URL: &str =
    "https://printcanaryhost66f6.invalid/private/doc?token=printcanarytok77g7";
const CANARY_VIETNAMESE: &str = "Tiếng Việt mật mã 88h8";
const CANARY_CJK: &str = "printcanarycjk91x1";
const CANARY_EMOJI: &str = "printcanaryemo92y2";
const CANARY_EMOJI_CROSS: &str = "printcanarycrs96u6";
const CANARY_RTL: &str = "printcanaryrtl93z3";
const CANARY_BIDI: &str = "printcanarybid94w4";
const CANARY_GEOM: &str = "printcanarygeo95v5";

const ALL_CANARIES: &[&str] = &[
    CANARY_BODY,
    CANARY_BOLD,
    CANARY_ITALIC,
    CANARY_CODE,
    CANARY_LINK_LABEL,
    CANARY_LINK_HOST,
    CANARY_LINK_TOKEN,
    CANARY_LINK_URL,
    CANARY_VIETNAMESE,
    CANARY_CJK,
    CANARY_EMOJI,
    CANARY_EMOJI_CROSS,
    CANARY_RTL,
    CANARY_BIDI,
    CANARY_GEOM,
    "漢字",
    "🚀",
    "❌",
    "مرحبا",
    "שלום",
];

/// Exact allowlist of numeric count fields permitted on `print_layout` spans
/// and events.
const ALLOWED_NUMERIC_FIELDS: &[&str] =
    &["span_count", "page_count", "refusal_count", "byte_count"];

fn is_print_layout_target(target: &str) -> bool {
    const PREFIX: &str = "yard_ui::print_layout";
    target == PREFIX
        || target
            .strip_prefix(PREFIX)
            .is_some_and(|rest| rest.starts_with("::"))
}

fn assert_no_canaries_leaked(captured: &Captured, context: &str) {
    let dump = format!("{captured:#?}");
    for &canary in ALL_CANARIES {
        assert!(
            !dump.contains(canary),
            "{context}: log output leaked `{canary}`:\n{dump}"
        );
    }
}

fn assert_print_trace_contract(captured: &Captured, context: &str) {
    let print_spans: Vec<&SpanRecord> = captured
        .spans
        .iter()
        .filter(|span| is_print_layout_target(span.target))
        .collect();
    assert!(
        !print_spans.is_empty(),
        "{context}: expected at least one print_layout span"
    );

    let print_span_ids: Vec<u64> = print_spans.iter().map(|span| span.id).collect();
    for span in &print_spans {
        assert_eq!(
            span.level,
            Level::TRACE,
            "{context}: print span `{}` must be TRACE, got {:?}",
            span.name,
            span.level
        );
        assert!(
            span.entered,
            "{context}: print span `{}` was created but never entered",
            span.name
        );
        assert!(
            span.fields.non_numeric.is_empty(),
            "{context}: print span `{}` must carry only numeric fields, found {:?}",
            span.name,
            span.fields.non_numeric
        );
        assert!(
            !span.fields.numeric.is_empty(),
            "{context}: print span `{}` must carry at least one count field",
            span.name
        );
        for key in span.fields.numeric.keys() {
            assert!(
                ALLOWED_NUMERIC_FIELDS.contains(&key.as_str()),
                "{context}: print span `{}` has disallowed field `{key}` (allowed: {ALLOWED_NUMERIC_FIELDS:?})",
                span.name
            );
        }
    }

    let print_events: Vec<&EventRecord> = captured
        .events
        .iter()
        .filter(|event| is_print_layout_target(event.target))
        .collect();
    assert!(
        !print_events.is_empty(),
        "{context}: expected at least one print_layout event"
    );
    for event in &print_events {
        assert_eq!(
            event.level,
            Level::TRACE,
            "{context}: every print event must be TRACE, got {event:?}"
        );
        assert!(
            event
                .group
                .is_some_and(|group| print_span_ids.contains(&group)),
            "{context}: print event must be emitted inside an entered print span: {event:?}"
        );
        for key in event.fields.non_numeric.keys() {
            assert_eq!(
                key, "message",
                "{context}: print event may not carry non-numeric field `{key}`: {event:?}"
            );
        }
        assert!(
            !event.fields.numeric.is_empty(),
            "{context}: print event must carry at least one numeric count field: {event:?}"
        );
        for key in event.fields.numeric.keys() {
            assert!(
                ALLOWED_NUMERIC_FIELDS.contains(&key.as_str()),
                "{context}: print event has disallowed numeric field `{key}` (allowed: {ALLOWED_NUMERIC_FIELDS:?}): {event:?}"
            );
        }
    }

    let print_diagnostics: Vec<&DiagnosticRecord> = captured
        .diagnostics
        .iter()
        .filter(|diag| is_print_layout_target(&diag.target))
        .collect();
    assert!(
        print_diagnostics.is_empty(),
        "{context}: print_layout must emit no diagnostic logs: {print_diagnostics:#?}"
    );
    assert_no_canaries_leaked(captured, context);
}

#[test]
fn layout_and_write_pdf_log_at_trace_with_counts_and_never_leak_text() {
    let guard = lock_logging();

    let mut rich = RichText::new()
        .text(CANARY_BODY)
        .text(" ")
        .bold(CANARY_BOLD)
        .text(" ")
        .italic(CANARY_ITALIC)
        .text(" ")
        .code(CANARY_CODE)
        .text(" ")
        .span(Span::new(CANARY_LINK_LABEL).link(CANARY_LINK_URL))
        .text("\n")
        .text(CANARY_VIETNAMESE)
        .text("\n");
    for i in 1..=120 {
        rich = rich.text(format!("{CANARY_BODY} line {i:03}\n"));
    }

    let doc = PrintDocument::from_rich_text(&rich);

    for options in [
        PrintOptions {
            paper: Paper::A4,
            page_numbers: true,
        },
        PrintOptions {
            paper: Paper::Letter,
            page_numbers: false,
        },
    ] {
        // 1. Scoped capture around `layout`.
        let (pages, layout_logs) = capture_scoped(&guard, || {
            layout(&doc, options).expect("multi-page canary document must lay out")
        });
        assert!(
            pages.page_count() >= 2,
            "logging fixture must span at least 2 pages for count checks"
        );
        assert_print_trace_contract(&layout_logs, "layout");

        let layout_has_span_count = layout_logs
            .spans
            .iter()
            .filter(|span| is_print_layout_target(span.target))
            .any(|span| span.fields.numeric.contains_key("span_count"));
        assert!(
            layout_has_span_count,
            "layout span must record `span_count`: {:#?}",
            layout_logs.spans
        );
        let layout_has_page_count = layout_logs
            .events
            .iter()
            .filter(|event| is_print_layout_target(event.target))
            .any(|event| {
                event.fields.numeric.get("page_count").copied() == Some(pages.page_count() as u128)
            });
        assert!(
            layout_has_page_count,
            "layout event must record `page_count == {}`: {:#?}",
            pages.page_count(),
            layout_logs.events
        );

        // 2. Scoped capture around `write_pdf`.
        let (pdf_bytes, pdf_logs) = capture_scoped(&guard, || write_pdf(&pages));
        assert!(pdf_bytes.starts_with(b"%PDF-"));
        assert_print_trace_contract(&pdf_logs, "write_pdf");

        let pdf_span_has_page_count = pdf_logs
            .spans
            .iter()
            .filter(|span| is_print_layout_target(span.target))
            .any(|span| {
                span.fields.numeric.get("page_count").copied() == Some(pages.page_count() as u128)
            });
        assert!(
            pdf_span_has_page_count,
            "write_pdf span must record `page_count == {}`: {:#?}",
            pages.page_count(),
            pdf_logs.spans
        );
        let pdf_event_has_counts = pdf_logs
            .events
            .iter()
            .filter(|event| is_print_layout_target(event.target))
            .any(|event| {
                event.fields.numeric.get("page_count").copied() == Some(pages.page_count() as u128)
                    && event.fields.numeric.get("byte_count").copied()
                        == Some(pdf_bytes.len() as u128)
            });
        assert!(
            pdf_event_has_counts,
            "write_pdf event must record `page_count == {}` and `byte_count == {}`: {:#?}",
            pages.page_count(),
            pdf_bytes.len(),
            pdf_logs.events
        );
    }
}

#[test]
fn refused_layouts_log_at_trace_with_counts_never_error_and_never_leak_text() {
    let guard = lock_logging();

    let refusal_docs = [
        ("cjk", format!("{CANARY_CJK} 漢字")),
        ("emoji", format!("{CANARY_EMOJI} 🚀")),
        ("emoji-cross-mark", format!("{CANARY_EMOJI_CROSS} ❌")),
        ("arabic", format!("{CANARY_RTL} مرحبا")),
        ("hebrew", format!("שלום {CANARY_RTL}")),
        ("bidi", format!("{CANARY_BIDI} \u{202E}abc")),
    ];

    for (label, text) in refusal_docs {
        let doc = PrintDocument::from_rich_text(&RichText::new().text(text));
        let (err, captured) = capture_scoped(&guard, || {
            layout(&doc, PrintOptions::default())
                .expect_err(&format!("{label} refusal case must be refused"))
        });
        let reason = err.to_string();
        assert!(!reason.trim().is_empty());
        for &canary in ALL_CANARIES {
            assert!(
                !reason.contains(canary),
                "{label} Refused::Display leaked `{canary}`: {reason:?}"
            );
        }

        assert_print_trace_contract(&captured, label);
        let has_refusal_count = captured
            .events
            .iter()
            .filter(|event| is_print_layout_target(event.target))
            .any(|event| event.fields.numeric.get("refusal_count").copied() == Some(1));
        assert!(
            has_refusal_count,
            "{label}: refusal event must record `refusal_count == 1`: {:#?}",
            captured.events
        );
    }

    let geom_doc = PrintDocument::from_rich_text(&RichText::new().text(CANARY_GEOM));
    for (label, width, height, margin) in [
        ("geom-zero", 0.0, 0.0, 36.0),
        ("geom-max-width", f32::MAX, 100.0, 0.0),
        ("geom-subnormal-width", f32::from_bits(1), 100.0, 0.0),
    ] {
        let (geom_err, captured) = capture_scoped(&guard, || {
            layout_with_geometry(&geom_doc, PrintOptions::default(), width, height, margin)
                .expect_err(&format!("{label} geometry must be refused"))
        });
        assert!(!geom_err.to_string().contains(CANARY_GEOM));
        assert_print_trace_contract(&captured, label);
        let has_refusal_count = captured
            .events
            .iter()
            .filter(|event| is_print_layout_target(event.target))
            .any(|event| event.fields.numeric.get("refusal_count").copied() == Some(1));
        assert!(
            has_refusal_count,
            "{label}: geometry refusal event must record `refusal_count == 1`: {:#?}",
            captured.events
        );
    }
}

#[test]
fn layout_until_logs_at_trace_only_and_never_leaks_text() {
    let guard = lock_logging();

    let mut rich = RichText::new()
        .text(CANARY_BODY)
        .text(" ")
        .bold(CANARY_BOLD)
        .text("\n");
    for i in 1..=80 {
        rich = rich.text(format!("{CANARY_BODY} paragraph {i:03}\n"));
    }
    let doc = PrintDocument::from_rich_text(&rich);
    let options = PrintOptions::default();

    // 1. Completing layout_until follows the same trace contract as layout.
    let (completed, completed_logs) = capture_scoped(&guard, || {
        layout_until(&doc, options, &|| false)
            .expect("canary document must lay out")
            .expect("never-stopping layout_until must return Some(Pages)")
    });
    assert!(completed.page_count() >= 2);
    assert_print_trace_contract(&completed_logs, "layout_until_complete");

    // 2. Stopping early emits TRACE-only spans/events, no diagnostic logs, and no canaries.
    let calls = Cell::new(0usize);
    let (stopped, stopped_logs) = capture_scoped(&guard, || {
        layout_until(&doc, options, &|| {
            let n = calls.get() + 1;
            calls.set(n);
            n > 5
        })
        .expect("stopped layout_until must return Ok(None)")
    });
    assert!(stopped.is_none());
    assert_eq!(calls.get(), 6);

    for span in stopped_logs
        .spans
        .iter()
        .filter(|span| is_print_layout_target(span.target))
    {
        assert_eq!(
            span.level,
            Level::TRACE,
            "print span must be TRACE: {span:#?}"
        );
    }
    for event in stopped_logs
        .events
        .iter()
        .filter(|event| is_print_layout_target(event.target))
    {
        assert_eq!(
            event.level,
            Level::TRACE,
            "print event must be TRACE: {event:#?}"
        );
    }
    let print_diagnostics: Vec<&DiagnosticRecord> = stopped_logs
        .diagnostics
        .iter()
        .filter(|diag| is_print_layout_target(&diag.target))
        .collect();
    assert!(
        print_diagnostics.is_empty(),
        "stopped layout_until must emit no diagnostic logs: {print_diagnostics:#?}"
    );
    assert_no_canaries_leaked(&stopped_logs, "layout_until_stopped");

    // 3. Pre-layout refusal with an immediate-stop predicate still records refusal_count == 1
    //    at TRACE and leaks no canaries.
    let pre_refused_doc = PrintDocument::from_rich_text(
        &RichText::new().text(format!("{CANARY_BODY}\n{CANARY_EMOJI} 🚀")),
    );
    let (pre_err, pre_logs) = capture_scoped(&guard, || {
        layout_until(&pre_refused_doc, options, &|| true)
            .expect_err("pre-layout emoji refusal must precede stopping")
    });
    assert!(!pre_err.to_string().contains(CANARY_EMOJI));
    assert_print_trace_contract(&pre_logs, "layout_until_pre_refused");
    assert!(
        pre_logs
            .events
            .iter()
            .filter(|event| is_print_layout_target(event.target))
            .any(|event| event.fields.numeric.get("refusal_count").copied() == Some(1)),
        "pre-layout refusal must record refusal_count == 1: {:#?}",
        pre_logs.events
    );

    // 4. Stopping before a later-paragraph missing glyph logs `layout stopped` at TRACE,
    //    not a refusal, with no diagnostic logs and no canaries.
    let late_missing_doc = PrintDocument::from_rich_text(&RichText::new().text(format!(
        "{CANARY_BODY} paragraph 1\n{CANARY_BODY} paragraph 2\n{CANARY_CJK} 漢字"
    )));
    let late_calls = Cell::new(0usize);
    let (late_stopped, late_logs) = capture_scoped(&guard, || {
        layout_until(&late_missing_doc, options, &|| {
            let n = late_calls.get() + 1;
            late_calls.set(n);
            n >= 3
        })
        .expect("stopping before paragraph 3 missing glyph must return Ok(None)")
    });
    assert!(late_stopped.is_none());
    assert_eq!(late_calls.get(), 3);
    let late_print_events: Vec<&EventRecord> = late_logs
        .events
        .iter()
        .filter(|event| is_print_layout_target(event.target))
        .collect();
    assert!(
        late_print_events.iter().any(|event| event
            .fields
            .non_numeric
            .get("message")
            .map(String::as_str)
            == Some("layout stopped")),
        "stopping before missing glyph must emit `layout stopped`: {late_print_events:#?}"
    );
    assert!(
        late_print_events
            .iter()
            .all(|event| !event.fields.numeric.contains_key("refusal_count")
                && !event.fields.numeric.contains_key("page_count")),
        "stopping before missing glyph must not emit refusal_count or page_count: {late_print_events:#?}"
    );
    assert!(
        late_logs
            .diagnostics
            .iter()
            .all(|diag| !is_print_layout_target(&diag.target)),
        "stopping before missing glyph must emit no diagnostic logs"
    );
    assert_no_canaries_leaked(&late_logs, "layout_until_stopped_before_missing_glyph");
}
