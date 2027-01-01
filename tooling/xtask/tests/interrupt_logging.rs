#![cfg(all(feature = "dev", target_os = "macos"))]
//! An interrupt is logged at `info` inside the `bundle-macos` group when the
//! run sees it, the run stops at its next step and logs that at `info`, and
//! nothing about it is an `ERROR`, even when the running child fails of it.

#[allow(dead_code)]
mod support;

use support::{FakeRunner, base64, signed_config, tempdir};
use tracing::Level;
use xtask::{Interrupt, MacosArgs, bundle_macos};

#[test]
fn a_set_interrupt_flag_is_logged_at_info_and_never_as_an_error() {
    let temp = tempdir();
    let config = signed_config(temp.path(), true, true);
    let options = MacosArgs {
        config: Some(config),
        out: Some(temp.path().join("out")),
        ..MacosArgs::default()
    };
    let secrets = xtask::Secrets {
        certificate: Some(base64(b"certificate")),
        certificate_password: Some("password".into()),
        notarization_key: Some(base64(b"key")),
        notarization_key_id: Some("KEYID".into()),
        notarization_issuer_id: Some("ISSUER".into()),
    };
    let interrupt = Interrupt::default();
    let mut runner = FakeRunner::new(temp.path());
    let during_codesign = interrupt.clone();
    runner.on_verify = Some(Box::new(move |_| during_codesign.set()));

    let (failure, records) = support::capture::capture(|| {
        bundle_macos(&options, &secrets, &interrupt, &mut runner).unwrap_err()
    });
    let lines = support::capture::lines_in_named_group(&records, "bundle-macos");
    assert_eq!(
        (failure.step, failure.reason.as_str()),
        ("notarize", "interrupted")
    );

    let interrupted = lines
        .iter()
        .position(|line| {
            *line
                == (
                    true,
                    Level::INFO,
                    "interrupted; stopping after the current step".to_owned(),
                )
        })
        .unwrap_or_else(|| panic!("an info line for the interrupt: {lines:?}"));
    assert!(
        !lines.iter().any(|(_, level, _)| *level == Level::ERROR),
        "an interrupt is never an ERROR: {lines:?}"
    );
    assert!(
        lines.contains(&(true, Level::INFO, "stopped: interrupted".to_owned())),
        "the run's stop is an info line in the group: {lines:?}"
    );
    let after: Vec<&str> = lines[interrupted + 1..]
        .iter()
        .map(|(_, _, message)| message.as_str())
        .collect();
    assert_eq!(
        after,
        [
            "keychain clean-up",
            "keychain deleted",
            "private folder removed",
            "stopped: interrupted",
        ],
        "no step runs after the interrupt, only the clean-up"
    );

    // Ctrl-C reaches the running `codesign` too, which fails of it: still an
    // interrupt, logged at info with the child's reason.
    let interrupt = Interrupt::default();
    let mut runner = FakeRunner::new(temp.path());
    runner.fail = Some("codesign");
    let signal = interrupt.clone();
    runner.on_fail = Some(Box::new(move || signal.set()));
    let (failure, records) = support::capture::capture(|| {
        bundle_macos(&options, &secrets, &interrupt, &mut runner).unwrap_err()
    });
    let lines = support::capture::lines_in_named_group(&records, "bundle-macos");
    assert_eq!(failure.step, "sign");
    assert!(
        !lines.iter().any(|(_, level, _)| *level == Level::ERROR),
        "a child stopped by the interrupt is never an ERROR: {lines:?}"
    );
    assert_eq!(
        lines.last(),
        Some(&(true, Level::INFO, "stopped: interrupted".to_owned())),
        "{lines:?}"
    );
}
