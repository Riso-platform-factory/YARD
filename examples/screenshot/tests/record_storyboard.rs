//! Acceptance tests for storyboard TOML parsing, defaults, validation, and
//! the 4 to 20 second total-duration range.
#![allow(unexpected_cfgs)]
#![cfg(feature = "record")]

use screenshot::record::{
    Appearance, DEFAULT_HOLD_MS, MAX_DURATION_MS, MIN_DURATION_MS, MouseButton, Step, StepAction,
    Storyboard,
};

#[test]
fn parses_all_step_kinds_and_applies_contract_defaults() {
    let toml = r#"
alt = "The fixture tour: click, hover, type and press a key"
caption = "Try each input step."

[[step]]
hold = 1500

[[step]]
click = "fixture-click-button"

[[step]]
click = "fixture-click-button"
button = "right"
hold = 1200

[[step]]
hover = "fixture-hover-target"

[[step]]
type = "Report"
hold = 800

[[step]]
key = "down"
hold = 600

[[step]]
wait = 350
"#;

    let board = Storyboard::parse(toml).expect("valid storyboard with all step kinds must parse");
    assert_eq!(
        board.alt,
        "The fixture tour: click, hover, type and press a key"
    );
    assert_eq!(board.caption, "Try each input step.");
    assert_eq!(board.case, None);
    assert_eq!(board.appearance, Appearance::Light);
    assert_eq!(DEFAULT_HOLD_MS, 1_000);
    assert_eq!(
        board.steps,
        vec![
            Step {
                action: StepAction::Capture,
                hold_ms: Some(1_500),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Click {
                    selector: "fixture-click-button".to_owned(),
                    button: MouseButton::Left,
                },
                hold_ms: Some(1_000),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Click {
                    selector: "fixture-click-button".to_owned(),
                    button: MouseButton::Right,
                },
                hold_ms: Some(1_200),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Hover {
                    selector: "fixture-hover-target".to_owned(),
                },
                hold_ms: Some(1_000),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Type {
                    text: "Report".to_owned(),
                },
                hold_ms: Some(800),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Key {
                    keystroke: "down".to_owned(),
                },
                hold_ms: Some(600),
                wait_ms: 0,
            },
            Step {
                action: StepAction::Wait { ms: 350 },
                hold_ms: None,
                wait_ms: 0,
            },
        ]
    );
    // Standalone `wait` takes no frame and does not add to total playback ms.
    assert_eq!(board.total_ms(), 6_100);
}

#[test]
fn parses_explicit_case_dark_appearance_middle_button_and_step_wait() {
    let toml = r#"
alt = "Dark appearance check"
caption = "Runs in dark mode."
case = "demo"
appearance = "dark"

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
button = "middle"
wait = 250
hold = 2000
"#;

    let board = Storyboard::parse(toml).expect("valid dark storyboard must parse");
    assert_eq!(board.case.as_deref(), Some("demo"));
    assert_eq!(board.appearance, Appearance::Dark);
    assert_eq!(
        board.steps[1],
        Step {
            action: StepAction::Click {
                selector: "fixture-click-button".to_owned(),
                button: MouseButton::Middle,
            },
            hold_ms: Some(2_000),
            wait_ms: 250,
        }
    );
    assert_eq!(board.total_ms(), 4_000);
}

#[test]
fn refuses_unknown_top_level_key_and_unknown_appearance() {
    let unknown_top = r#"
alt = "Valid alt"
caption = "Valid caption"
unexpected_flag = true

[[step]]
hold = 4000
"#;
    let err = Storyboard::parse(unknown_top).expect_err("unknown top-level key must be refused");
    assert!(
        err.contains("unexpected_flag"),
        "error should name the unknown key, got: {err}"
    );

    let bad_appearance = r#"
alt = "Valid alt"
caption = "Valid caption"
appearance = "sepia"

[[step]]
hold = 4000
"#;
    let err = Storyboard::parse(bad_appearance).expect_err("unknown appearance must be refused");
    assert!(
        err.contains("sepia") || err.contains("appearance"),
        "error should mention the bad appearance, got: {err}"
    );
}

#[test]
fn refuses_missing_or_blank_alt_and_caption() {
    let missing_alt = r#"
caption = "Only caption"

[[step]]
hold = 4000
"#;
    assert!(Storyboard::parse(missing_alt).is_err());

    let blank_caption = r#"
alt = "Valid alt"
caption = "   "

[[step]]
hold = 4000
"#;
    assert!(Storyboard::parse(blank_caption).is_err());
}

#[test]
fn refuses_unknown_step_key_and_unknown_step_kind_naming_the_step() {
    let unknown_step_key = r#"
alt = "Unknown step key"
caption = "Should fail on step 1."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
drag_speed = 42
hold = 2000
"#;
    let err = Storyboard::parse(unknown_step_key).expect_err("unknown step key must be refused");
    assert!(
        err.contains('1') && err.contains("drag_speed"),
        "error must name step index 1 and unknown key `drag_speed`, got: {err}"
    );

    let unknown_step_kind = r#"
alt = "Unknown step kind"
caption = "Should fail on step 2."

[[step]]
hold = 2000

[[step]]
hover = "fixture-hover-target"
hold = 1000

[[step]]
scroll = "down"
hold = 1500
"#;
    let err = Storyboard::parse(unknown_step_kind).expect_err("unknown step kind must be refused");
    assert!(
        err.contains('2') && err.contains("scroll"),
        "error must name step index 2 and unknown step kind `scroll`, got: {err}"
    );
}

#[test]
fn refuses_conflicting_step_actions_invalid_button_and_zero_hold_naming_the_step() {
    let two_actions = r#"
alt = "Two actions in one step"
caption = "Invalid."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
hover = "fixture-hover-target"
hold = 2000
"#;
    let err = Storyboard::parse(two_actions).expect_err("two actions in one step must be refused");
    assert!(
        err.contains('1'),
        "error must name step index 1, got: {err}"
    );

    let bad_button = r#"
alt = "Bad button"
caption = "Invalid."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
button = "thumb"
hold = 2000
"#;
    let err = Storyboard::parse(bad_button).expect_err("unknown mouse button must be refused");
    assert!(
        err.contains('1') && err.contains("thumb"),
        "error must name step index 1 and `thumb`, got: {err}"
    );

    let button_on_hover = r#"
alt = "Button on hover"
caption = "Invalid."

[[step]]
hold = 2000

[[step]]
hover = "fixture-hover-target"
button = "right"
hold = 2000
"#;
    let err = Storyboard::parse(button_on_hover).expect_err("button on hover must be refused");
    assert!(
        err.contains('1'),
        "error must name step index 1, got: {err}"
    );

    let zero_hold = r#"
alt = "Zero hold"
caption = "Invalid."

[[step]]
hold = 4000

[[step]]
key = "down"
hold = 0
"#;
    let err = Storyboard::parse(zero_hold).expect_err("zero hold must be refused");
    assert!(
        err.contains('1'),
        "error must name step index 1, got: {err}"
    );

    let wait_with_hold_only = r#"
alt = "Wait with hold and no action"
caption = "Invalid."

[[step]]
hold = 4000

[[step]]
wait = 500
hold = 1000
"#;
    let err = Storyboard::parse(wait_with_hold_only)
        .expect_err("wait-only step must not also take a frame hold");
    assert!(
        err.contains('1'),
        "error must name step index 1, got: {err}"
    );
}

#[test]
fn enforces_4_to_20_second_total_duration_range() {
    assert_eq!(MIN_DURATION_MS, 4_000);
    assert_eq!(MAX_DURATION_MS, 20_000);

    let too_short = r#"
alt = "Too short"
caption = "Under 4 seconds."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
hold = 1990
"#;
    let err = Storyboard::parse(too_short).expect_err("3990 ms must be refused");
    assert!(
        err.contains("3990") || err.contains("4000") || err.contains("4"),
        "refusal should explain the duration range, got: {err}"
    );

    let wait_does_not_pad_duration = r#"
alt = "Wait does not count toward GIF length"
caption = "Only 3000 ms of frames."

[[step]]
hold = 3000

[[step]]
wait = 2000
"#;
    assert!(
        Storyboard::parse(wait_does_not_pad_duration).is_err(),
        "wait without a frame must not count toward the 4 second minimum"
    );

    let exact_min = r#"
alt = "Exact minimum"
caption = "Exactly 4 seconds."

[[step]]
hold = 2000

[[step]]
click = "fixture-click-button"
hold = 2000
"#;
    let board = Storyboard::parse(exact_min).expect("exactly 4000 ms must be accepted");
    assert_eq!(board.total_ms(), 4_000);

    let exact_max = r#"
alt = "Exact maximum"
caption = "Exactly 20 seconds."

[[step]]
hold = 10000

[[step]]
click = "fixture-click-button"
hold = 10000
"#;
    let board = Storyboard::parse(exact_max).expect("exactly 20000 ms must be accepted");
    assert_eq!(board.total_ms(), 20_000);

    let too_long = r#"
alt = "Too long"
caption = "Over 20 seconds."

[[step]]
hold = 10000

[[step]]
click = "fixture-click-button"
hold = 10010
"#;
    let err = Storyboard::parse(too_long).expect_err("20010 ms must be refused");
    assert!(
        err.contains("20010") || err.contains("20000") || err.contains("20"),
        "refusal should explain the duration range, got: {err}"
    );
}
