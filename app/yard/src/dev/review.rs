use yard_app::{Arrangement, BarSpan, Span};

/// Names the parts under review, as `<crate>/<part>`.
pub(crate) const UNDER_REVIEW: &[&str] = &[
    "yard_app/startup",
    "yard_shell/shell",
    "yard_test/harness",
    "yard_ui/axis",
    "yard_ui/client_decorations",
    "yard_ui/status_bar",
    "yard_ui/title_bar",
    "yard_ui/window_controls",
];

pub fn run() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("dev")) {
        return false;
    }
    let mut app = crate::startup::application();
    let arrangement = Arrangement::default();
    let requested = match std::env::var("ARRANGEMENT_TOUR").as_deref() {
        Ok("default") => Some(arrangement),
        Ok("status-inset") => Some(arrangement.status_bar(BarSpan::both(Span::Inset))),
        Ok("panel-justify") => Some(arrangement.panel(BarSpan::both(Span::Full))),
        Ok("panel-left") => Some(arrangement.panel(BarSpan::new(Span::Full, Span::Inset))),
        Ok("orca") => Some(
            arrangement
                .title_bar(BarSpan::both(Span::Inset))
                .status_bar(BarSpan::both(Span::Full)),
        ),
        Ok("refused") => Some(
            arrangement
                .status_bar(BarSpan::new(Span::Inset, Span::Full))
                .panel(BarSpan::both(Span::Full)),
        ),
        _ => None,
    };
    if let Some(requested) = requested {
        app = app.workbench_with(requested);
    }
    let variable = app.product.lifecycle_variable();
    if std::env::var_os(&variable).is_none() {
        let crates: std::collections::BTreeSet<_> = UNDER_REVIEW
            .iter()
            .filter_map(|part| part.split('/').next())
            .collect();
        let mut filter = String::from("info");
        for name in crates {
            filter.push_str(&format!(",{name}=debug"));
        }
        // SAFETY: the logger and GPUI have not started any threads yet.
        unsafe { std::env::set_var(variable, filter) };
    }
    let mut extensions: Vec<(&'static str, yard_app::Init)> = vec![
        ("review", announce),
        ("toggle_host", toggle_tour::host),
        ("toggle_tour", toggle_tour::init),
        ("arrangement_tour", arrangement_tour::init),
    ];
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    yard_app::run_with_catalogs(
        app,
        &extensions,
        crate::menus::menus,
        crate::menus::CATALOGS,
    );
    true
}

fn announce(_: &mut gpui::App, _: &yard_shell::Extension) {
    let under_review = if UNDER_REVIEW.is_empty() {
        String::from("nothing")
    } else {
        UNDER_REVIEW.join(", ")
    };
    tracing::info!(under_review, "dev build");
}
