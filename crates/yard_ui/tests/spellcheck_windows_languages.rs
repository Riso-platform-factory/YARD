#![cfg(feature = "dev")]
//! Windows-style unordered bare-language resolution for `yard_ui/spellcheck`
//! (#78 part A): on Windows, installed dictionaries have no preference order, so
//! a bare language uses its only installed region, or the region in the user's
//! preferred languages; with several installed regions and none preferred, it is
//! unavailable (`NoLanguage`).
//!
//! Assumed seam on `SpellcheckBackend`: `set_unordered_languages(&self, unordered: bool)`.

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

use gpui::TestAppContext;
use support::*;
use tempfile::TempDir;
use yard_ui::{SpellcheckBackend, SpellcheckUnavailable};

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

#[gpui::test]
fn windows_bare_language_uses_its_only_installed_region(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "vi-VN"]);
    backend.set_unordered_languages(true);
    backend.set_preferred_languages(&[]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en"));
    let vietnamese = field(cx, language("vi"));

    wait_for_status(cx, &english, available("en-GB"));
    wait_for_status(cx, &vietnamese, available("vi-VN"));
}

#[gpui::test]
fn windows_bare_language_uses_the_preferred_installed_region(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "en-US"]);
    backend.set_unordered_languages(true);
    backend.set_preferred_languages(&["fr-FR", "en-US"]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en"));
    wait_for_status(cx, &english, available("en-US"));

    // Flip preferred to en-GB: the preferred region wins regardless of installed order.
    backend.set_preferred_languages(&["en-GB"]);
    let british = field(cx, language("en"));
    wait_for_status(cx, &british, available("en-GB"));
}

#[gpui::test]
fn windows_bare_language_with_several_unpreferred_regions_is_unavailable(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "en-US"]);
    backend.set_unordered_languages(true);
    backend.set_preferred_languages(&["fr-FR", "de-DE"]);
    backend.misspell("en-GB", "speling", &["spelling"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    let _data = setup(cx, &backend);

    let bare = field(cx, language("en"));
    wait_for_status(cx, &bare, unavailable(SpellcheckUnavailable::NoLanguage));

    // No check runs when the bare language cannot be resolved unambiguously.
    type_and_wait(cx, &bare, "speling");
    settle(cx);
    assert!(checks(&backend).is_empty());
    assert!(misspellings(cx, &bare).is_empty());

    // Also unavailable when preferred languages are empty.
    backend.set_preferred_languages(&[]);
    let bare_empty = field(cx, language("en"));
    wait_for_status(
        cx,
        &bare_empty,
        unavailable(SpellcheckUnavailable::NoLanguage),
    );

    // An exact regional tag still resolves directly.
    let exact = field(cx, language("en-US"));
    wait_for_status(cx, &exact, available("en-US"));
}

#[gpui::test]
fn ordered_backend_bare_language_keeps_system_order_when_none_preferred(cx: &mut TestAppContext) {
    let backend = memory(&["en-GB", "en-US"]);
    backend.set_unordered_languages(false);
    backend.set_preferred_languages(&[]);
    let _data = setup(cx, &backend);

    let english = field(cx, language("en"));
    wait_for_status(cx, &english, available("en-GB"));
}
