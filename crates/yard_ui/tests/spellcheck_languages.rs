#![cfg(feature = "dev")]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Languages for `yard_ui/spellcheck` (#78 part A): the installed list, tag
//! resolution, no English fallback for Vietnamese, each status that is not
//! `Available`, and `Spellcheck::AppLanguage` following the application's language.
//!
//! The assumed API and seams are listed in `support/spellcheck.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::TestAppContext;
use serde_json::json;
use support::*;
use tempfile::TempDir;
use yard_settings::WriteOutcome;
use yard_ui::{Spellcheck, SpellcheckBackend, SpellcheckStatus, SpellcheckUnavailable};

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

#[gpui::test]
fn installed_languages_are_listed_as_bcp47_tags_in_the_systems_order(cx: &mut TestAppContext) {
    let backend = memory(&["en", "en_GB", "vi_VN", "fr-CA"]);
    let _data = setup(cx, &backend);

    assert_eq!(languages(cx), Ok(tags(&["en", "en-GB", "vi-VN", "fr-CA"])));
}

#[gpui::test]
fn an_exact_match_wins_over_the_preferred_region(cx: &mut TestAppContext) {
    let backend = memory(&["en", "en-GB", "en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-GB"]);
    let _data = setup(cx, &backend);

    let us = field(cx, language("en-US"));
    let bare = field(cx, language("en"));
    let underscored = field(cx, language("vi_VN"));

    wait_for_status(cx, &us, available("en-US"));
    wait_for_status(cx, &bare, available("en"));
    wait_for_status(cx, &underscored, available("vi-VN"));
}

#[gpui::test]
fn a_bare_language_uses_the_region_the_system_prefers(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "en-US", "vi-VN"]);
    backend.set_preferred_languages(&["fr-FR", "en-US", "vi-VN"]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en"));
    let vietnamese = field(cx, language("vi"));

    wait_for_status(cx, &english, available("en-US"));
    wait_for_status(cx, &vietnamese, available("vi-VN"));
}

#[gpui::test]
fn a_bare_language_follows_another_preferred_region(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "en-US"]);
    backend.set_preferred_languages(&["en-GB"]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en"));

    wait_for_status(cx, &english, available("en-GB"));
}

#[gpui::test]
fn a_regional_language_never_takes_another_region(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB"]);
    backend.set_preferred_languages(&["en-GB"]);
    let _data = setup(cx, &backend);

    let us = field(cx, language("en-US"));

    wait_for_status(cx, &us, unavailable(SpellcheckUnavailable::NoLanguage));
}

#[gpui::test]
fn vietnamese_never_falls_back_to_english(cx: &mut TestAppContext) {
    let backend = memory(&["en", "en-US"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell("en", "vuonn", &["vuon"]);
    backend.misspell("en-US", "vuonn", &["vuon"]);
    let _data = setup(cx, &backend);

    let bare = field(cx, language("vi"));
    let regional = field(cx, language("vi-VN"));
    wait_for_status(cx, &bare, unavailable(SpellcheckUnavailable::NoLanguage));
    wait_for_status(
        cx,
        &regional,
        unavailable(SpellcheckUnavailable::NoLanguage),
    );

    type_and_wait(cx, &bare, "vuonn");
    type_and_wait(cx, &regional, "vuonn");
    settle(cx);

    assert!(
        checks(&backend).is_empty(),
        "an unavailable Vietnamese field must never be checked in English: {:?}",
        checks(&backend)
    );
    assert!(misspellings(cx, &bare).is_empty());
    assert!(misspellings(cx, &regional).is_empty());
    assert_eq!(
        status(cx, &regional),
        unavailable(SpellcheckUnavailable::NoLanguage)
    );
}

#[gpui::test]
fn status_is_checking_before_discovery_finishes(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en-US"));
    assert_eq!(status(cx, &english), SpellcheckStatus::Checking);

    wait_for_status(cx, &english, available("en-US"));
}

#[gpui::test]
fn off_is_the_default_and_checks_nothing(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    let _data = setup(cx, &backend);

    assert_eq!(Spellcheck::default(), Spellcheck::Off);
    let off = field(cx, Spellcheck::Off);
    assert_eq!(status(cx, &off), SpellcheckStatus::Off);

    type_and_wait(cx, &off, "speling");
    settle(cx);

    assert_eq!(status(cx, &off), SpellcheckStatus::Off);
    assert!(misspellings(cx, &off).is_empty());
    assert!(
        checks(&backend).is_empty(),
        "a field with spelling off must never reach the system's checker"
    );
}

#[gpui::test]
fn an_unsupported_system_is_reported(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.set_unavailable(Some(SpellcheckUnavailable::UnsupportedSystem));
    let _data = setup(cx, &backend);

    let english = field(cx, language("en-US"));
    let app = field(cx, Spellcheck::AppLanguage);

    wait_for_status(
        cx,
        &english,
        unavailable(SpellcheckUnavailable::UnsupportedSystem),
    );
    wait_for_status(
        cx,
        &app,
        unavailable(SpellcheckUnavailable::UnsupportedSystem),
    );
    assert_eq!(languages(cx), Err(SpellcheckUnavailable::UnsupportedSystem));
}

/// Linux has no system checker until the licence decision (`TODO(spellcheck-linux)`).
#[cfg(target_os = "linux")]
#[gpui::test]
fn linux_reports_an_unsupported_system_today(cx: &mut TestAppContext) {
    let _data = setup(cx, &SpellcheckBackend::system());

    let english = field(cx, language("en-US"));

    wait_for_status(
        cx,
        &english,
        unavailable(SpellcheckUnavailable::UnsupportedSystem),
    );
    assert_eq!(languages(cx), Err(SpellcheckUnavailable::UnsupportedSystem));
}

#[gpui::test]
fn a_failing_backend_is_reported_when_listing(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.set_unavailable(Some(SpellcheckUnavailable::Failed));
    let _data = setup(cx, &backend);

    let english = field(cx, language("en-US"));

    wait_for_status(cx, &english, unavailable(SpellcheckUnavailable::Failed));
    assert_eq!(languages(cx), Err(SpellcheckUnavailable::Failed));
}

#[gpui::test]
fn a_failing_check_is_reported_without_marks(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    let _data = setup(cx, &backend);
    let english = ready_field(cx, "en-US");

    backend.fail_next_check();
    type_and_wait(cx, &english, "a speling");
    wait_for_checks(cx, &backend, 1);
    settle(cx);

    assert_eq!(
        status(cx, &english),
        available("en-US"),
        "a later check failure must keep the resolved Available status"
    );
    assert!(misspellings(cx, &english).is_empty());
}

#[gpui::test]
fn a_failed_check_keeps_available_status_and_leaves_no_marks(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    let _data = setup(cx, &backend);
    let english = ready_field(cx, "en-US");

    // First check establishes marks.
    type_and_wait(cx, &english, "a speling");
    wait_for_checks(cx, &backend, 1);
    wait_for_misspellings(cx, &english, &[2..9]);
    assert_eq!(status(cx, &english), available("en-US"));

    // A later check fails: status remains Available and no marks remain for the failed text.
    backend.fail_next_check();
    type_and_wait(cx, &english, "a teh");
    wait_for_checks(cx, &backend, 2);
    settle(cx);

    assert_eq!(
        status(cx, &english),
        available("en-US"),
        "checks that fail after resolution must not change status away from Available"
    );
    assert!(
        misspellings(cx, &english).is_empty(),
        "a failed check must leave no marks for that text"
    );

    // Subsequent text still checks normally without re-resolving.
    type_and_wait(cx, &english, "teh again");
    wait_for_checks(cx, &backend, 3);
    wait_for_misspellings(cx, &english, &[0..3]);
    assert_eq!(status(cx, &english), available("en-US"));
}

fn setup_with_app_language(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = setup(cx, backend);
    let settings = data.path().join("settings.json");
    std::fs::write(&settings, "{}\n").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        for locale in ["en", "vi"] {
            yard_i18n::register(cx, "spellcheck_test", locale, r#"{"word": "word"}"#).unwrap();
        }
    });
    set_app_language(cx, "en");
    data
}

fn set_app_language(cx: &mut TestAppContext, tag: &str) {
    let outcome = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    assert_eq!(outcome, WriteOutcome::Written);
    cx.run_until_parked();
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

#[gpui::test]
fn app_language_follows_the_applications_language(cx: &mut TestAppContext) {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("vi-VN", "speling", &["spelling"]);
    let _data = setup_with_app_language(cx, &backend);

    let app = field(cx, Spellcheck::AppLanguage);
    wait_for_status(cx, &app, available("en-US"));
    type_and_wait(cx, &app, "speling");
    wait_for_checks(cx, &backend, 1);
    wait_for_misspellings(cx, &app, &[0..7]);

    set_app_language(cx, "vi");
    wait_for_status(cx, &app, available("vi-VN"));
    // The current text is checked again in the new language.
    cx.executor().advance_clock(yard_ui::SPELLCHECK_DELAY);
    wait_for_checks(cx, &backend, 2);
    assert_eq!(
        checks(&backend),
        vec![
            ("en-US".to_owned(), "speling".to_owned()),
            ("vi-VN".to_owned(), "speling".to_owned()),
        ]
    );

    set_app_language(cx, "en");
    wait_for_status(cx, &app, available("en-US"));
}

#[gpui::test]
fn app_language_in_vietnamese_without_a_dictionary_is_unavailable(cx: &mut TestAppContext) {
    let backend = memory(&["en", "en-US"]);
    backend.set_preferred_languages(&["en-US"]);
    let _data = setup_with_app_language(cx, &backend);

    let app = field(cx, Spellcheck::AppLanguage);
    wait_for_status(cx, &app, available("en"));

    set_app_language(cx, "vi");
    wait_for_status(cx, &app, unavailable(SpellcheckUnavailable::NoLanguage));

    type_and_wait(cx, &app, "vuonn");
    settle(cx);
    assert!(
        checks(&backend).is_empty(),
        "an application in Vietnamese must not check its fields in English"
    );

    set_app_language(cx, "en");
    wait_for_status(cx, &app, available("en"));
}

#[gpui::test]
fn a_field_explicitly_in_a_language_ignores_the_applications_language(cx: &mut TestAppContext) {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    let _data = setup_with_app_language(cx, &backend);

    let vietnamese = field(cx, language("vi-VN"));
    wait_for_status(cx, &vietnamese, available("vi-VN"));

    set_app_language(cx, "vi");
    set_app_language(cx, "en");
    settle(cx);

    assert_eq!(status(cx, &vietnamese), available("vi-VN"));
}
