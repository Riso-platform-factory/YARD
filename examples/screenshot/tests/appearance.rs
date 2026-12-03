//! Pins `screenshot --appearance dark|light` (default `light`) argument parsing
//! and verifies that the chosen appearance reaches `yard_ui`'s active theme
//! without requiring a GPU (via `--dry-run`).

use std::process::{Command, Output};

fn run_screenshot(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_screenshot"))
        .args(args)
        .env(
            yard::startup::application().product.lifecycle_variable(),
            "info,yard_ui=debug,screenshot=debug",
        )
        .output()
        .expect("screenshot binary runs")
}

#[test]
fn help_documents_appearance_option_with_light_and_dark() {
    let output = run_screenshot(&["--help"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "expected `--help` to succeed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("--appearance"),
        "expected `--help` to document `--appearance`:\n{stdout}"
    );
    assert!(
        stdout.contains("light") && stdout.contains("dark"),
        "expected `--help` to list `light` and `dark` appearances:\n{stdout}"
    );
}

#[test]
fn invalid_appearance_is_rejected() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("invalid.png");
    let output = run_screenshot(&["--out", out.to_str().unwrap(), "--appearance", "sepia"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected invalid `--appearance sepia` to fail"
    );
    assert!(
        stderr.contains("sepia") && !stderr.contains("unexpected argument"),
        "expected clap to recognize `--appearance` and reject invalid value `sepia`, got:\n{stderr}"
    );
    assert!(
        !out.exists(),
        "invalid arguments must not write the output file"
    );
}

#[test]
fn default_appearance_reaches_one_light_theme_without_gpu() {
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("default.png");
    let output = run_screenshot(&["--out", out.to_str().unwrap(), "--dry-run"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected `--dry-run` with default appearance to succeed without a GPU:\n{stderr}"
    );
    assert!(
        !out.exists(),
        "`--dry-run` must not write the output PNG file"
    );
    assert!(
        stderr.contains("theme-apply{mode=light, theme=One Light}"),
        "expected default appearance to apply One Light (`mode=light`), got:\n{stderr}"
    );
    assert!(
        stderr.contains("] applied"),
        "expected theme application debug step in trace, got:\n{stderr}"
    );
}

#[test]
fn explicit_light_and_dark_appearances_reach_the_theme_without_gpu() {
    for (appearance, expected_theme, other_theme) in [
        ("light", "One Light", "One Dark"),
        ("dark", "One Dark", "One Light"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let out = folder.path().join(format!("{appearance}.png"));
        let output = run_screenshot(&[
            "--out",
            out.to_str().unwrap(),
            "--appearance",
            appearance,
            "--dry-run",
        ]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "expected `--appearance {appearance} --dry-run` to succeed without a GPU:\n{stderr}"
        );
        assert!(
            !out.exists(),
            "`--appearance {appearance} --dry-run` must not write the output PNG file"
        );
        let expected_span = format!("theme-apply{{mode={appearance}, theme={expected_theme}}}");
        assert!(
            stderr.contains(&expected_span),
            "expected `{expected_span}` in lifecycle trace for `--appearance {appearance}`, got:\n{stderr}"
        );
        let unexpected_span = format!("theme-apply{{mode={appearance}, theme={other_theme}}}");
        assert!(
            !stderr.contains(&unexpected_span),
            "unexpected `{unexpected_span}` in lifecycle trace for `--appearance {appearance}`:\n{stderr}"
        );
        assert!(
            stderr.contains("] applied"),
            "expected theme application debug step for `--appearance {appearance}`, got:\n{stderr}"
        );
    }
}
