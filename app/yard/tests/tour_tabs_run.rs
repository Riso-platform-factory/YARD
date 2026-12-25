#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::{App, TestAppContext};
use std::{cell::RefCell, ffi::OsString, io, rc::Rc};
use tour_tabs_support::*;
use yard::dev::tours::{RunRequest, set_process_starter};
use yard_shell::Extension;
use yard_test::capture_trace;

yard_test::install_before_main!();

type Requests = Rc<RefCell<Vec<RunRequest>>>;
thread_local! { static REQUESTS: Requests=Rc::default(); }
fn install(cx: &mut App, _: &Extension) {
    REQUESTS.with(|requests| {
        requests.borrow_mut().clear();
        let requests = requests.clone();
        set_process_starter(
            cx,
            Rc::new(move |request: &RunRequest| {
                requests.borrow_mut().push(request.clone());
                Ok(4242)
            }),
        );
    });
}
fn fail(cx: &mut App, _: &Extension) {
    set_process_starter(
        cx,
        Rc::new(|_| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "tour starter denied for test",
            ))
        }),
    );
}
#[gpui::test]
fn own_window_run_passes_binary_dev_case_new_home_and_policy_without_changing_parent(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = builder("en")
            .extension("fake_process_starter", install)
            .boot(cx);
        open(&app, cx, "managed_config_tour");
        let parent_files = files(app.paths().config_dir().parent().unwrap());
        for _ in 0..2 {
            click(&app, cx, "tour-run:managed_config_tour:locked");
        }
        REQUESTS.with(|requests| {
            let requests = requests.borrow();
            assert_eq!(requests.len(), 2);
            let home_key = OsString::from(yard::startup::application().product.home_variable());
            for request in requests.iter() {
                assert_eq!(request.program, std::env::current_exe().unwrap());
                assert_eq!(request.args, [OsString::from("dev")]);
                assert_eq!(
                    request.env.get(&OsString::from("MANAGED_CONFIG_TOUR")),
                    Some(&OsString::from("locked"))
                );
                assert_eq!(
                    EXPECTED
                        .iter()
                        .filter(|e| request.env.contains_key(&OsString::from(e.variable)))
                        .count(),
                    1,
                    "only chosen tour variable is set"
                );
                for e in EXPECTED.iter().filter(|e| e.name != "managed_config_tour") {
                    assert!(
                        request.env_remove.contains(&OsString::from(e.variable)),
                        "remove inherited {}",
                        e.variable
                    );
                }
                let home =
                    std::path::Path::new(request.env.get(&home_key).expect("fresh product home"));
                assert!(home.is_dir());
                assert_ne!(home, app.paths().config_dir().parent().unwrap());
                let policy = std::path::Path::new(
                    request
                        .env
                        .get(&OsString::from("YARD_POLICY_FILE"))
                        .expect("README policy companion variable"),
                );
                let value: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(policy).expect("policy must exist"))
                        .unwrap();
                let expected: serde_json::Value = serde_json::from_str(include_str!(
                    "../../../examples/managed_config_tour/policies/locked.json"
                ))
                .unwrap();
                assert_eq!(value, expected);
            }
            assert_ne!(
                requests[0].env[&home_key], requests[1].env[&home_key],
                "new home for each run"
            );
        });
        assert_eq!(
            files(app.paths().config_dir().parent().unwrap()),
            parent_files
        );
        assert_eq!(cx.windows().len(), 1);
        group(
            trace,
            "tour-run",
            tracing::Level::INFO,
            &[
                ("tour", "managed_config_tour"),
                ("case", "locked"),
                ("pid", "4242"),
            ],
        );
    });
}
#[gpui::test]
fn failed_start_displays_reason_in_error_toast_and_logs_error(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let app = builder("en")
            .extension("fake_process_starter", fail)
            .boot(cx);
        open(&app, cx, "layout_tour");
        click(&app, cx, "tour-run:layout_tour:card");
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, n)| n.role() == gpui::Role::Alert
                    && n.label()
                        .is_some_and(|s| s.contains("tour starter denied for test"))),
            "failed start must show an error toast with the reason"
        );
        let groups = trace.groups();
        let run = groups
            .iter()
            .find(|g| {
                g.name == "tour-run"
                    && g.fields.get("tour").map(String::as_str) == Some("layout_tour")
            })
            .expect("tour-run group");
        assert!(
            trace
                .lines_in(run)
                .iter()
                .any(|l| l.level == tracing::Level::ERROR)
        );
    });
}
