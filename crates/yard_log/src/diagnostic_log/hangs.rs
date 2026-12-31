pub use gpui::profiler::hang::HangTrigger as HangKind;
use gpui::profiler::{
    hang::{HangMonitorConfig, HangMonitorPollReason},
    journal::ForegroundEvent,
};
use std::time::Duration;

pub const HANG_THRESHOLDS: HangMonitorConfig = HangMonitorConfig {
    threshold: if cfg!(debug_assertions) {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(100)
    },
    frame_budget: if cfg!(debug_assertions) {
        Duration::from_millis(100)
    } else {
        Duration::from_micros(16_667)
    },
    interval: Duration::from_secs(1),
};
const MAX_CONTRIBUTORS: usize = 3;

/// Strip build-machine paths from task locations, including Cargo registry paths.
pub fn short_source_location(file: &str) -> String {
    let path = file.replace('\\', "/");
    if let Some((prefix, source)) = path.rsplit_once("/src/") {
        let (parent, name) = prefix.rsplit_once('/').unwrap_or(("", prefix));
        // A checkout directly in a home directory would expose the user name.
        if !name.is_empty()
            && !name.ends_with(':')
            && !parent.ends_with("/Users")
            && !parent.ends_with("/home")
        {
            return format!("{name}/src/{source}");
        }
    }
    path.rsplit('/').next().unwrap_or_default().to_owned()
}

fn contributor(event: &ForegroundEvent) -> String {
    match event {
        ForegroundEvent::TaskPoll(task) => format!(
            "{}:{}",
            short_source_location(task.location.file()),
            task.location.line()
        ),
        ForegroundEvent::Action(action) => format!("action={}", action.name),
        ForegroundEvent::Input(input) => format!("input={}", input.kind),
        ForegroundEvent::Draw(_) => "draw".into(),
        ForegroundEvent::View(view) => format!("view={} {}", view.name, view.phase.as_str()),
        ForegroundEvent::Present(_) => "present".into(),
        ForegroundEvent::SmallPolls(_) => "small polls".into(),
    }
}

pub struct HangLog {
    max_warnings: usize,
    threshold: usize,
    late_frame: usize,
    blocking_work: usize,
    finished: bool,
}

impl HangLog {
    pub fn new(max_warnings: usize) -> Self {
        Self {
            max_warnings,
            threshold: 0,
            late_frame: 0,
            blocking_work: 0,
            finished: false,
        }
    }

    pub fn incident(
        &mut self,
        kind: HangKind,
        startup: bool,
        stall: Duration,
        contributors: &[String],
    ) {
        match kind {
            HangKind::LateFrame => self.late_frame += 1,
            HangKind::BlockingWork => self.blocking_work += 1,
            HangKind::Threshold => {
                self.threshold += 1;
                if self.threshold <= self.max_warnings {
                    let phase = if startup { "startup" } else { "steady" };
                    log::warn!(
                        "hang trigger=threshold phase={phase} stall_ms={} contributors=[{}]",
                        stall.as_millis(),
                        contributors[..contributors.len().min(MAX_CONTRIBUTORS)].join(", ")
                    );
                }
            }
        }
    }

    pub fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        log::info!(
            "hang summary threshold={} late_frame={} blocking_work={} suppressed={}",
            self.threshold,
            self.late_frame,
            self.blocking_work,
            self.threshold.saturating_sub(self.max_warnings)
        );
    }
}

/// Start once from the platform event loop. The monitor thread needs a real scheduler.
pub fn start_hang_monitor(cx: &mut gpui::App) {
    let _group = tracing::info_span!("hang-monitor").entered();
    tracing::debug!(
        threshold_ms = HANG_THRESHOLDS.threshold.as_millis(),
        frame_budget_ms = HANG_THRESHOLDS.frame_budget.as_secs_f64() * 1000.0,
        interval_ms = HANG_THRESHOLDS.interval.as_millis(),
        "starting foreground hang monitor"
    );
    let mut log = HangLog::new(10);
    let result = cx.start_hang_monitor(HANG_THRESHOLDS, move |poll| {
        for incident in poll.incidents {
            let startup = poll
                .first_present_at
                .is_none_or(|first| incident.active_window().0 < first);
            let stall = incident
                .contributors
                .first()
                .map_or(Duration::ZERO, ForegroundEvent::duration);
            let contributors =
                if incident.trigger == HangKind::Threshold && log.threshold < log.max_warnings {
                    incident
                        .contributors
                        .iter()
                        .take(MAX_CONTRIBUTORS)
                        .map(contributor)
                        .collect()
                } else {
                    Vec::new()
                };
            log.incident(incident.trigger, startup, stall, &contributors);
        }
        if poll.reason == HangMonitorPollReason::Flush {
            log.finish();
        }
    });
    if result.is_err() {
        log::warn!("foreground hang monitoring unavailable: monitor failed to start");
    }
}
