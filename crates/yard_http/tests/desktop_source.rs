//! YARD#140. Which source the Linux desktop's proxy settings come from, and
//! when there is none: the production decision, on injected inputs (the
//! desktop's name, whether this is a Flatpak sandbox, what reading
//! `kioslaverc` gave, what running `gsettings` gave). The seam is described
//! in `support/desktop_source.rs`. It is compiled on every system.
#![cfg(feature = "test-support")]
#[path = "support/proxy_discovery.rs"]
mod discovery;
#[path = "support/desktop_source.rs"]
mod sources;

use sources::{Cause, Expected, SourceCase};
use std::collections::BTreeMap;

/// The cases expecting `expected`, each with what the seam returned.
fn results(expected: Expected) -> Vec<(SourceCase, sources::SourceResult)> {
    let cases: Vec<_> = sources::source_cases()
        .into_iter()
        .filter(|case| case.expected == expected)
        .map(|case| (case, sources::source(&case)))
        .collect();
    assert!(!cases.is_empty(), "cases expecting {expected:?}");
    cases
}

#[test]
fn a_session_without_a_settings_source_has_no_proxy_configured() {
    for (case, result) in results(Expected::NoSource) {
        assert_eq!(
            result,
            Ok(None),
            "{}: no settings source is no proxy configured, not a failure",
            case.name
        );
    }
    // No desktop settings and no OS answer: the request goes direct.
    assert_eq!(
        discovery::resolve(None, &[], None, None).unwrap(),
        ["DIRECT"]
    );
}

#[test]
fn a_readable_source_is_used_inside_and_outside_a_flatpak() {
    for (expected, kind, text) in [
        (Expected::KdeSettings, "kde", sources::KDE_TEXT),
        (Expected::GnomeSettings, "gnome", sources::GNOME_TEXT),
    ] {
        for (case, result) in results(expected) {
            assert_eq!(
                result,
                Ok(Some((kind, text.to_owned()))),
                "{}: the {kind} settings, as read",
                case.name
            );
        }
    }
    // What the source returns is what the routes are resolved from.
    for case in sources::accepted_cases() {
        let Ok(Some((kind, text))) = sources::source(&case) else {
            continue;
        };
        let host = if kind == "kde" {
            "secret-kde-host.example"
        } else {
            "secret-gnome-host.example"
        };
        assert_eq!(
            discovery::resolve(None, &[], Some((kind, &text)), None).unwrap(),
            [format!("http://{host}:8443")],
            "{}",
            case.name
        );
    }
}

#[test]
fn settings_that_cannot_be_read_fail_closed_each_cause_with_its_own_text() {
    let mut texts: BTreeMap<Cause, String> = BTreeMap::new();
    for (case, cause) in sources::refused_cases() {
        let result = sources::source(&case);
        let error = result
            .as_ref()
            .expect_err(&format!("{} must fail closed", case.name));
        assert_eq!(
            sources::cause_text_problem(error, cause),
            None,
            "{}",
            case.name
        );
        // One cause, one text, whichever desktop it happens on.
        let text = texts.entry(cause).or_insert_with(|| error.clone());
        assert_eq!(
            text, error,
            "{}: {cause:?} has one text on every desktop",
            case.name
        );
    }
    assert_eq!(texts.len(), 4, "four causes: {texts:#?}");
    let distinct: std::collections::BTreeSet<&String> = texts.values().collect();
    assert_eq!(
        distinct.len(),
        texts.len(),
        "each cause has its own text: {texts:#?}"
    );
    // A failed `gsettings` is not reported as a timeout.
    let failed = texts[&Cause::GsettingsFailed].to_ascii_lowercase();
    assert!(
        !Cause::GsettingsTimedOut
            .words()
            .iter()
            .any(|word| failed.contains(word)),
        "a failed `gsettings` is not a timeout: {failed:?}"
    );
}

#[test]
fn inside_a_flatpak_no_settings_source_fails_closed() {
    for (case, result) in results(Expected::Refused(Cause::FlatpakWithoutSource)) {
        assert!(case.flatpak, "{}", case.name);
        let error = result.expect_err(&format!(
            "{}: in a Flatpak the host's settings cannot be seen, so no source must fail closed",
            case.name
        ));
        assert_eq!(
            sources::cause_text_problem(&error, Cause::FlatpakWithoutSource),
            None,
            "{}",
            case.name
        );
        // The same inputs outside a Flatpak are no proxy configured.
        let outside = SourceCase {
            flatpak: false,
            ..case
        };
        assert_eq!(sources::source(&outside), Ok(None), "{}", case.name);
    }
}

// Guard: passes before the fix. GNOME reads `gsettings` first and KDE reads
// `kioslaverc` first; the other source is read only when the first is absent.
#[test]
fn a_first_source_that_cannot_be_read_does_not_fall_back_to_the_other() {
    let case = |name: &str| {
        sources::source_cases()
            .into_iter()
            .find(|case| case.name == name)
            .unwrap_or_else(|| panic!("case {name}"))
    };
    // The first source exists and cannot be read, the other is readable: the
    // request fails closed with the first source's cause.
    for (name, cause) in [
        (
            "gnome-gsettings-failed-with-kde-file",
            Cause::GsettingsFailed,
        ),
        (
            "gnome-gsettings-timed-out-with-kde-file",
            Cause::GsettingsTimedOut,
        ),
        (
            "kde-file-unreadable-with-gsettings",
            Cause::KdeFileUnreadable,
        ),
    ] {
        let case = case(name);
        assert_eq!(case.expected, Expected::Refused(cause), "{name}");
        let error = sources::source(&case).expect_err(&format!(
            "{name}: a first source that cannot be read fails closed, the other source is no fallback"
        ));
        assert_eq!(sources::cause_text_problem(&error, cause), None, "{name}");
        // With the first source absent, the same other source is used.
        let absent = match cause {
            Cause::KdeFileUnreadable => SourceCase {
                kde: sources::Kde::Missing,
                ..case
            },
            _ => SourceCase {
                gsettings: sources::Gsettings::ProgramMissing,
                ..case
            },
        };
        assert!(
            matches!(sources::source(&absent), Ok(Some(_))),
            "{name}: with the first source absent, the other is read"
        );
    }
    // On GNOME without a `gsettings` program or schema, `kioslaverc` is read.
    for name in [
        "gnome-no-gsettings-reads-kde-file",
        "gnome-no-schema-reads-kde-file",
    ] {
        assert_eq!(
            sources::source(&case(name)),
            Ok(Some(("kde", sources::KDE_TEXT.to_owned()))),
            "{name}"
        );
    }
}
