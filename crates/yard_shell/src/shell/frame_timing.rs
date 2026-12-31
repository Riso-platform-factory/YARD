use super::Extension;
use gpui::{App, ClipboardItem, Window};
use yard_ui::{Toast, ToastKind};

pub(super) fn copy(window: &mut Window, cx: &mut App) {
    let _group =
        tracing::info_span!("copy-frame-timing", gpu = window.gpu_specs().is_some()).entered();
    let frames = window.frame_duration_snapshot();
    let input = window.input_latency_snapshot();
    let mut report = String::from("Frame timing");
    // GPUI draws while opening the window, before it presents the first frame.
    let draw = if !frames.draw_duration_histogram.is_empty()
        && frames.by_refresh_interval.iter().all(|bucket| {
            bucket.frames_on_time == 0 && bucket.frames_late == 0 && bucket.frames_unmeasured == 0
        }) {
        "Draw (no frames measured yet through presentation)"
    } else {
        "Draw"
    };
    let ms: fn(u64) -> String = |ns| format!("{:.3} ms", ns as f64 / 1_000_000.0);
    for (label, histogram, format_value) in [
        (draw, &frames.draw_duration_histogram, ms),
        ("Dirty to present", &frames.dirty_to_present_histogram, ms),
        ("Input latency", &input.latency_histogram, ms),
        ("Events per frame", &input.events_per_frame_histogram, |n| {
            n.to_string()
        }),
    ] {
        report.push_str(&format!("\n{label}: "));
        if histogram.is_empty() {
            report.push_str("no frames measured yet");
        } else {
            report.push_str(&format!(
                "p50 {}, p90 {}, p99 {}, max {}",
                format_value(histogram.value_at_quantile(0.50)),
                format_value(histogram.value_at_quantile(0.90)),
                format_value(histogram.value_at_quantile(0.99)),
                format_value(histogram.max())
            ));
        }
    }
    report.push_str(&format!(
        "\nMid-draw events dropped: {}",
        input.mid_draw_events_dropped
    ));
    for bucket in frames.by_refresh_interval {
        let interval = match bucket.refresh_interval {
            Some(duration) => format!("{:.3} ms", duration.as_secs_f64() * 1000.0),
            None => "unknown".to_owned(),
        };
        report.push_str(&format!(
            "\nRefresh interval {interval}: {} on time, {} late, {} unmeasured",
            bucket.frames_on_time, bucket.frames_late, bucket.frames_unmeasured
        ));
    }
    cx.write_to_clipboard(ClipboardItem::new_string(report));
    tracing::debug!("copied frame timing");
    let toast = Toast::localized(ToastKind::Info, |cx| {
        yard_i18n::t(cx, "yard_shell.frame_timing.copied")
    });
    Extension::shell().show_toast(toast, window, cx);
}
