//! Changing pixels in an inert target are not evidence of a handled click.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

#[path = "record_support/mod.rs"]
mod support;

use support::{run_record_fixture, write_storyboard};

#[test]
fn inert_target_that_changes_every_frame_refuses_click_without_writing_gif() {
    let folder = tempfile::tempdir().expect("fixture folder");
    let storyboard = write_storyboard(
        folder.path(),
        "animated-inert.toml",
        r#"
alt = "Inert animated target"
caption = "A redraw cannot accept a click with no handler."
case = "animated-inert"

[[step]]
hold = 2000

[[step]]
click = "fixture-animated-inert"
wait = 50
hold = 2500
"#,
    );
    let out = folder.path().join("refused.gif");
    let output = run_record_fixture(&storyboard, &out);
    let trace = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "inert click succeeded:\n{trace}");
    assert!(!out.exists(), "refused click wrote a GIF");
    assert!(
        trace.lines().any(|line| {
            line.contains("click baseline")
                && line.contains("fixture-animated-inert")
                && line.contains("stable=false")
        }),
        "probe must actually change before the click:\n{trace}"
    );
    let errors: Vec<_> = trace
        .lines()
        .filter(|line| line.contains("ERROR ["))
        .collect();
    assert_eq!(errors.len(), 1, "exactly one refusal ERROR:\n{trace}");
    assert!(
        errors[0].contains("step=1")
            && errors[0].contains("click refused by fixture-animated-inert"),
        "refusal names the click step:\n{trace}"
    );
}
