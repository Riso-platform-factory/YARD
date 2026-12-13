#![cfg(any(target_os = "linux", feature = "test-support"))]
#![allow(clippy::single_range_in_vec_init)] // A single misspelling is a one-element range list.
//! Acceptance tests for the Linux Hunspell/Spellbook reader (`yard_ui/spellcheck`,
//! #78 part E): dictionary search paths, filename filtering and sorting, preferred
//! locales from POSIX environment variables, unordered bare-language resolution,
//! lazy loading without reading contents during discovery, encodings and failure
//! isolation, Unicode/Vietnamese checking and ranges, suggestions, and Learn/Ignore.
//!
//! Seam under test (`#[cfg(any(target_os = "linux", feature = "test-support"))]`):
//! - `yard_ui::SpellcheckBackend::hunspell(folders: Vec<PathBuf>, preferred: &[&str])`
//! - `yard_ui::hunspell_search_folders(env: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf>`
//! - `yard_ui::hunspell_preferred_languages(env: impl Fn(&str) -> Option<OsString>) -> Vec<String>`

#[allow(dead_code)]
#[path = "support/spellcheck.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/spellcheck_linux.rs"]
mod fixtures;

use fixtures::*;
use gpui::{TestAppContext, TestDispatcher};
use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};
use support::*;
use tempfile::TempDir;
use yard_ui::{
    SPELLCHECK_DELAY, SpellcheckBackend, SpellcheckStatus, SpellcheckUnavailable,
    hunspell_preferred_languages, hunspell_search_folders,
};

fn env_lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |key| {
        pairs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| OsString::from(*value))
    }
}

fn env_os<'a>(pairs: &'a [(&'a str, OsString)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |key| {
        pairs
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value.clone())
    }
}

fn setup(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().unwrap();
    install(cx, backend, data.path());
    data
}

fn new_app(seed: u64, backend: &SpellcheckBackend, data_dir: &Path) -> TestAppContext {
    let mut cx = TestAppContext::build(TestDispatcher::new(seed), None);
    install(&mut cx, backend, data_dir);
    cx
}

fn canonicalize_preferred(values: Vec<String>) -> Vec<String> {
    values
        .into_iter()
        .map(|entry| {
            assert!(
                !entry.contains('.') && !entry.contains('@'),
                "charset and modifier must be stripped from preferred language {entry:?}"
            );
            entry.replace('_', "-")
        })
        .collect()
}

fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            let path = entry.path();
            let file_type = entry.file_type().unwrap();
            if file_type.is_dir() {
                walk(base, &path, out);
            } else if file_type.is_file() {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn search_folders_follow_dicpath_xdg_home_and_xdg_data_dirs_order() {
    let root = TempDir::new().unwrap();
    let snap_dicts = root.path().join("snap-dicts");
    let opt_dicts = root.path().join("opt-custom-dicts");
    let data_home = root.path().join("tester-data");
    let home = root.path().join("tester-home");
    let app_share = root.path().join("app-share");
    let opt_share = root.path().join("opt-share");

    let dicpath = std::env::join_paths([&snap_dicts, &opt_dicts]).unwrap();
    let xdg_data_dirs = std::env::join_paths([&app_share, &opt_share]).unwrap();

    let folders = hunspell_search_folders(env_os(&[
        ("DICPATH", dicpath),
        ("XDG_DATA_HOME", data_home.clone().into_os_string()),
        ("HOME", home.into_os_string()),
        ("XDG_DATA_DIRS", xdg_data_dirs),
    ]));

    let expected = vec![
        snap_dicts,
        opt_dicts,
        data_home.join("hunspell"),
        app_share.join("hunspell"),
        app_share.join("myspell"),
        app_share.join("myspell").join("dicts"),
        opt_share.join("hunspell"),
        opt_share.join("myspell"),
        opt_share.join("myspell").join("dicts"),
    ];
    assert_eq!(folders, expected);
}

#[test]
fn search_folders_default_xdg_home_and_xdg_data_dirs_when_unset_or_empty() {
    let root = TempDir::new().unwrap();
    let home = root.path().join("tester-home");
    let home_hunspell = home.join(".local").join("share").join("hunspell");

    let unset = hunspell_search_folders(env_os(&[("HOME", home.clone().into_os_string())]));
    let empty = hunspell_search_folders(env_os(&[
        ("DICPATH", OsString::new()),
        ("XDG_DATA_HOME", OsString::new()),
        ("HOME", home.into_os_string()),
        ("XDG_DATA_DIRS", OsString::new()),
    ]));

    assert_eq!(unset.first(), Some(&home_hunspell));
    assert_eq!(empty.first(), Some(&home_hunspell));
    assert_eq!(unset, empty);

    #[cfg(unix)]
    {
        let expected = vec![
            home_hunspell,
            PathBuf::from("/usr/local/share").join("hunspell"),
            PathBuf::from("/usr/local/share").join("myspell"),
            PathBuf::from("/usr/local/share")
                .join("myspell")
                .join("dicts"),
            PathBuf::from("/usr/share").join("hunspell"),
            PathBuf::from("/usr/share").join("myspell"),
            PathBuf::from("/usr/share").join("myspell").join("dicts"),
        ];
        assert_eq!(unset, expected);
        assert_eq!(empty, expected);
    }
}

#[test]
fn search_folders_ignore_relative_paths() {
    let root = TempDir::new().unwrap();
    let abs_dicts = root.path().join("abs-dicts");
    let home = root.path().join("tester-home");
    let app_share = root.path().join("app-share");
    let sys_share = root.path().join("sys-share");

    let dicpath = std::env::join_paths([
        Path::new("relative/dicts"),
        Path::new(""),
        Path::new("./local"),
        abs_dicts.as_path(),
    ])
    .unwrap();
    let xdg_data_dirs = std::env::join_paths([
        Path::new("rel/share"),
        app_share.as_path(),
        Path::new("./other"),
    ])
    .unwrap();

    let folders = hunspell_search_folders(env_os(&[
        ("DICPATH", dicpath),
        ("XDG_DATA_HOME", OsString::from("relative/data")),
        ("HOME", home.clone().into_os_string()),
        ("XDG_DATA_DIRS", xdg_data_dirs),
    ]));

    let expected = vec![
        abs_dicts,
        home.join(".local").join("share").join("hunspell"),
        app_share.join("hunspell"),
        app_share.join("myspell"),
        app_share.join("myspell").join("dicts"),
    ];
    assert_eq!(folders, expected);

    let relative_home = hunspell_search_folders(env_os(&[
        ("HOME", OsString::from("relative/home")),
        ("XDG_DATA_DIRS", sys_share.clone().into_os_string()),
    ]));
    assert_eq!(
        relative_home,
        vec![
            sys_share.join("hunspell"),
            sys_share.join("myspell"),
            sys_share.join("myspell").join("dicts"),
        ]
    );
}

#[test]
fn preferred_languages_read_env_in_order_strip_charset_and_modifier_and_skip_c_and_posix() {
    let from_language = canonicalize_preferred(hunspell_preferred_languages(env_lookup(&[(
        "LANGUAGE",
        "fr_FR.UTF-8:en_GB@euro:C:C.UTF-8:POSIX:posix.utf8:vi_VN.UTF-8@latin",
    )])));
    assert_eq!(from_language, vec!["fr-FR", "en-GB", "vi-VN"]);

    let language_over_lc_all = canonicalize_preferred(hunspell_preferred_languages(env_lookup(&[
        ("LANGUAGE", "en_GB.UTF-8:de_DE"),
        ("LC_ALL", "fr_FR.UTF-8"),
        ("LC_MESSAGES", "es_ES.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ])));
    assert_eq!(
        &language_over_lc_all[..2],
        &["en-GB".to_owned(), "de-DE".to_owned()],
        "LANGUAGE must take precedence over LC_ALL, LC_MESSAGES, and LANG: {language_over_lc_all:?}"
    );

    let lc_all_first = canonicalize_preferred(hunspell_preferred_languages(env_lookup(&[
        ("LC_ALL", "de_DE.UTF-8@euro"),
        ("LC_MESSAGES", "fr_FR.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ])));
    assert_eq!(
        lc_all_first.first().map(String::as_str),
        Some("de-DE"),
        "LC_ALL must take precedence over LC_MESSAGES and LANG: {lc_all_first:?}"
    );

    let lc_messages_first = canonicalize_preferred(hunspell_preferred_languages(env_lookup(&[
        ("LC_MESSAGES", "en_GB.ISO8859-1"),
        ("LANG", "en_US.UTF-8"),
    ])));
    assert_eq!(
        lc_messages_first.first().map(String::as_str),
        Some("en-GB"),
        "LC_MESSAGES must take precedence over LANG: {lc_messages_first:?}"
    );

    let lang_only = canonicalize_preferred(hunspell_preferred_languages(env_lookup(&[(
        "LANG",
        "vi_VN.UTF-8",
    )])));
    assert_eq!(lang_only, vec!["vi-VN"]);

    let c_and_posix = hunspell_preferred_languages(env_lookup(&[
        ("LANGUAGE", "C:POSIX:c.utf8:POSIX.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("LC_MESSAGES", "POSIX"),
        ("LANG", "C"),
    ]));
    assert!(
        c_and_posix.is_empty(),
        "C and POSIX must never appear in preferred languages: {c_and_posix:?}"
    );

    let unset = hunspell_preferred_languages(env_lookup(&[]));
    assert!(unset.is_empty());
}

#[gpui::test]
fn first_pair_of_a_name_wins_across_folders_and_orphan_does_not_shadow(cx: &mut TestAppContext) {
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();

    write_word_list(first.path(), "en_US", &["firstfolder"]);
    write_word_list(second.path(), "en_US", &["secondfolder"]);

    // An orphan .aff in the earlier folder is not a pair, so the complete pair
    // in the second folder must still be found.
    fs::write(first.path().join("fr_FR.aff"), b"SET UTF-8\n").unwrap();
    write_word_list(second.path(), "fr_FR", &["bonjour"]);

    let backend = SpellcheckBackend::hunspell(
        vec![first.path().to_path_buf(), second.path().to_path_buf()],
        &[],
    );
    let _data = setup(cx, &backend);

    assert_eq!(languages(cx), Ok(tags(&["en-US", "fr-FR"])));

    let english = ready_field(cx, "en-US");
    type_and_wait(cx, &english, "firstfolder secondfolder");
    wait_for_misspellings(cx, &english, &[12..24]);

    let french = ready_field(cx, "fr-FR");
    type_and_wait(cx, &french, "bonjour bonjourx");
    wait_for_misspellings(cx, &french, &[8..16]);
}

#[gpui::test]
fn failed_first_pair_does_not_fall_back_to_a_later_folder(cx: &mut TestAppContext) {
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();

    write_unknown_encoding(first.path(), "en_US", "hello");
    write_english(second.path(), "en_US");
    write_vietnamese(second.path(), "vi_VN");

    let backend = SpellcheckBackend::hunspell(
        vec![first.path().to_path_buf(), second.path().to_path_buf()],
        &[],
    );
    let _data = setup(cx, &backend);

    let english = field(cx, language("en-US"));
    wait_for_status(cx, &english, unavailable(SpellcheckUnavailable::Failed));

    // Other languages are not affected.
    let vietnamese = ready_field(cx, "vi-VN");
    let text = format!("{TOI_NFC} {VUONN_NFC}");
    let start = TOI_NFC.len() + 1;
    type_and_wait(cx, &vietnamese, &text);
    wait_for_misspellings(cx, &vietnamese, &[start..text.len()]);
}

#[gpui::test]
fn discovery_filters_names_requires_same_folder_pairs_accepts_script_and_sorts(
    cx: &mut TestAppContext,
) {
    let first = TempDir::new().unwrap();
    let second = TempDir::new().unwrap();

    // Valid plain language tags across two folders in unsorted order.
    write_vietnamese(first.path(), "vi_VN");
    write_english(first.path(), "en_US");
    write_word_list(second.path(), "sr_Latn_RS", &["zdravo"]);
    write_word_list(second.path(), "de_DE", &["hallo"]);
    write_word_list(second.path(), "es_419", &["hola"]);
    write_word_list(first.path(), "ast_ES", &["hola"]);

    // Variant and non-language names must be skipped even when both files exist.
    write_english(first.path(), "en_US-large");
    write_word_list(first.path(), "de_DE_frami", &["hallo"]);
    write_word_list(first.path(), "hyph_en_US", &["hello"]);
    write_word_list(second.path(), "th_en_US_v2", &["hello"]);
    write_word_list(second.path(), "123_US", &["hello"]);

    // Missing partner file, or .aff and .dic split across different folders.
    fs::write(first.path().join("fr_FR.aff"), b"SET UTF-8\n").unwrap();
    fs::write(first.path().join("it_IT.dic"), b"1\nciao\n").unwrap();
    fs::write(first.path().join("pt_BR.aff"), b"SET UTF-8\n").unwrap();
    fs::write(second.path().join("pt_BR.dic"), b"1\nola\n").unwrap();

    let missing_folder = first.path().join("does-not-exist");
    let backend = SpellcheckBackend::hunspell(
        vec![
            missing_folder,
            first.path().to_path_buf(),
            second.path().to_path_buf(),
        ],
        &[],
    );
    let _data = setup(cx, &backend);

    assert_eq!(
        languages(cx),
        Ok(tags(&[
            "ast-ES",
            "de-DE",
            "en-US",
            "es-419",
            "sr-Latn-RS",
            "vi-VN",
        ]))
    );

    // sr_Latn_RS loads and checks words.
    let serbian = ready_field(cx, "sr-Latn-RS");
    type_and_wait(cx, &serbian, "zdravo zdravox");
    wait_for_misspellings(cx, &serbian, &[7..14]);

    // Because `en_US-large` was skipped, bare `en` has only one installed region
    // and resolves unambiguously to `en-US`.
    let bare_english = field(cx, language("en"));
    wait_for_status(cx, &bare_english, available("en-US"));
}

#[cfg(unix)]
#[gpui::test]
fn discovery_follows_symlinks_for_dictionary_aliases(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");
    symlink(dir.path().join("en_US.aff"), dir.path().join("en_PH.aff")).unwrap();
    symlink(dir.path().join("en_US.dic"), dir.path().join("en_PH.dic")).unwrap();

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);

    assert_eq!(languages(cx), Ok(tags(&["en-PH", "en-US"])));

    let ph = ready_field(cx, "en-PH");
    type_and_wait(cx, &ph, "hello wrld");
    wait_for_misspellings(cx, &ph, &[6..10]);
}

#[gpui::test]
fn bare_language_resolution_follows_unordered_rule_and_never_falls_back_from_vietnamese(
    cx: &mut TestAppContext,
) {
    // 1. Bare language with one installed region uses it even with no preferred languages.
    {
        let dir = TempDir::new().unwrap();
        write_english(dir.path(), "en_GB");
        write_vietnamese(dir.path(), "vi_VN");
        let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
        let _data = setup(cx, &backend);

        let en = field(cx, language("en"));
        let vi = field(cx, language("vi"));
        wait_for_status(cx, &en, available("en-GB"));
        wait_for_status(cx, &vi, available("vi-VN"));
    }

    // 2. Several regions with one preferred (sourced through hunspell_preferred_languages).
    {
        let dir = TempDir::new().unwrap();
        write_english(dir.path(), "en_GB");
        write_english(dir.path(), "en_US");
        let preferred_owned =
            hunspell_preferred_languages(env_lookup(&[("LANGUAGE", "fr_FR.UTF-8:en_US.UTF-8")]));
        let preferred_refs: Vec<&str> = preferred_owned.iter().map(String::as_str).collect();
        let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &preferred_refs);
        let _data = setup(cx, &backend);

        let en = field(cx, language("en"));
        wait_for_status(cx, &en, available("en-US"));
    }

    // 3. Several regions with none preferred -> unavailable (NoLanguage), while exact tag works.
    {
        let dir = TempDir::new().unwrap();
        write_english(dir.path(), "en_GB");
        write_english(dir.path(), "en_US");
        let backend =
            SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &["fr-FR", "de-DE"]);
        let _data = setup(cx, &backend);

        let bare = field(cx, language("en"));
        wait_for_status(cx, &bare, unavailable(SpellcheckUnavailable::NoLanguage));
        type_and_wait(cx, &bare, "wrld");
        settle(cx);
        assert!(misspellings(cx, &bare).is_empty());

        let exact = field(cx, language("en-GB"));
        wait_for_status(cx, &exact, available("en-GB"));
    }

    // 4. Vietnamese never falls back to English.
    {
        let dir = TempDir::new().unwrap();
        write_english(dir.path(), "en_US");
        let backend =
            SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &["en-US", "vi-VN"]);
        let _data = setup(cx, &backend);

        let bare_vi = field(cx, language("vi"));
        let regional_vi = field(cx, language("vi-VN"));
        wait_for_status(cx, &bare_vi, unavailable(SpellcheckUnavailable::NoLanguage));
        wait_for_status(
            cx,
            &regional_vi,
            unavailable(SpellcheckUnavailable::NoLanguage),
        );

        type_and_wait(cx, &bare_vi, VUONN_NFC);
        type_and_wait(cx, &regional_vi, VUONN_NFC);
        settle(cx);
        assert!(misspellings(cx, &bare_vi).is_empty());
        assert!(misspellings(cx, &regional_vi).is_empty());
    }
}

#[gpui::test]
fn nothing_installed_makes_every_language_unavailable(cx: &mut TestAppContext) {
    let empty = TempDir::new().unwrap();
    let backend =
        SpellcheckBackend::hunspell(vec![empty.path().to_path_buf()], &["en-US", "vi-VN"]);
    let _data = setup(cx, &backend);

    assert_eq!(languages(cx), Ok(Vec::new()));

    for tag in ["en", "en-US", "vi", "vi-VN"] {
        let f = field(cx, language(tag));
        wait_for_status(cx, &f, unavailable(SpellcheckUnavailable::NoLanguage));
    }
}

#[gpui::test]
fn listing_never_reads_file_contents_and_field_shows_checking_until_loaded(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");
    // Garbage bytes that cannot decode or parse.
    write_pair(
        dir.path(),
        "fr_FR",
        b"\xff\xfe\x00garbage",
        b"\xff\xfe\x00garbage",
    );

    #[cfg(unix)]
    let (unreadable_active, _restore) = {
        use std::os::unix::fs::PermissionsExt as _;
        write_english(dir.path(), "de_DE");
        let aff = dir.path().join("de_DE.aff");
        let dic = dir.path().join("de_DE.dic");
        fs::set_permissions(&aff, fs::Permissions::from_mode(0o000)).unwrap();
        fs::set_permissions(&dic, fs::Permissions::from_mode(0o000)).unwrap();
        let active = fs::read(&aff).is_err();
        (active, RestoreMode(vec![aff, dic]))
    };

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);

    #[cfg(unix)]
    assert_eq!(languages(cx), Ok(tags(&["de-DE", "en-US", "fr-FR"])));
    #[cfg(not(unix))]
    assert_eq!(languages(cx), Ok(tags(&["en-US", "fr-FR"])));

    // Opening a field starts in Checking until the worker loads the dictionary.
    let english = field(cx, language("en-US"));
    assert_eq!(status(cx, &english), SpellcheckStatus::Checking);
    wait_for_status(cx, &english, available("en-US"));
    type_and_wait(cx, &english, "hello wrld");
    wait_for_misspellings(cx, &english, &[6..10]);

    // Garbage dictionary fails only once a field actually asks for it.
    let french = field(cx, language("fr-FR"));
    wait_for_status(cx, &french, unavailable(SpellcheckUnavailable::Failed));

    #[cfg(unix)]
    if unreadable_active {
        let german = field(cx, language("de-DE"));
        wait_for_status(cx, &german, unavailable(SpellcheckUnavailable::Failed));
    }
}

#[gpui::test]
fn encodings_utf8_iso8859_1_and_absent_set_all_load_and_check(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");
    write_iso8859_1(dir.path(), "fr_FR");
    write_without_set(dir.path(), "nl_NL");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);

    // SET UTF-8
    let english = ready_field(cx, "en-US");
    type_and_wait(cx, &english, "hello books wrld");
    wait_for_misspellings(cx, &english, &[12..16]);

    // SET ISO8859-1: café and naïve accepted in UTF-8 input; cafe marked and suggests café.
    let french = ready_field(cx, "fr-FR");
    let text = "caf\u{00E9} na\u{00EF}ve cafe";
    let cafe_start = text.find("cafe").unwrap();
    let cafe_end = cafe_start + "cafe".len();
    type_and_wait(cx, &french, text);
    wait_for_misspellings(cx, &french, &[cafe_start..cafe_end]);
    let french_suggestions = suggestions(cx, &french, cafe_start..cafe_end);
    assert!(
        french_suggestions
            .iter()
            .any(|word| word.as_str() == "caf\u{00E9}"),
        "expected ISO-8859-1 dictionary to suggest \"café\", got {french_suggestions:?}"
    );

    // Absent SET defaults to UTF-8.
    let dutch = ready_field(cx, "nl-NL");
    let dutch_text = "hallo caf\u{00E9} haloo";
    let haloo_start = dutch_text.find("haloo").unwrap();
    let haloo_end = haloo_start + "haloo".len();
    type_and_wait(cx, &dutch, dutch_text);
    wait_for_misspellings(cx, &dutch, &[haloo_start..haloo_end]);
}

#[gpui::test]
fn unusable_dictionaries_fail_only_their_own_language(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");
    write_unknown_encoding(dir.path(), "de_DE", "hallo");
    write_invalid_utf8(dir.path(), "fr_FR", "bonjour");
    write_oversized_dic(dir.path(), "es_ES");
    write_oversized_aff(dir.path(), "pt_PT");
    write_refused_by_spellbook(dir.path(), "it_IT", "ciao");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);

    // Every pair still lists before any file is read.
    assert_eq!(
        languages(cx),
        Ok(tags(&[
            "de-DE", "en-US", "es-ES", "fr-FR", "it-IT", "pt-PT"
        ]))
    );

    for broken in ["de-DE", "fr-FR", "es-ES", "pt-PT", "it-IT"] {
        let f = field(cx, language(broken));
        wait_for_status(cx, &f, unavailable(SpellcheckUnavailable::Failed));
    }

    // Valid language in the same folder still loads and checks normally.
    let english = ready_field(cx, "en-US");
    type_and_wait(cx, &english, "hello wrld");
    wait_for_misspellings(cx, &english, &[6..10]);
}

#[gpui::test]
fn checking_handles_suffixes_apostrophes_numbers_and_emoji_with_exact_ranges(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);
    let english = ready_field(cx, "en-US");

    // Suffix rule (`book/S` -> `books`) and misspelled word.
    type_and_wait(cx, &english, "book books bookx");
    wait_for_misspellings(cx, &english, &[11..16]);

    // Apostrophe word accepted; misspelled apostrophe word marked.
    type_and_wait(cx, &english, "don't hello don'tx");
    wait_for_misspellings(cx, &english, &[12..18]);

    // Numbers are never marked; misspelled word alongside them is marked.
    let numbers_text = "hello 123 2026 3.14 42,000 wrld";
    let wrld_start = numbers_text.find("wrld").unwrap();
    type_and_wait(cx, &english, numbers_text);
    wait_for_misspellings(cx, &english, &[wrld_start..wrld_start + 4]);

    // Emoji next to words: UTF-8 byte ranges stay exact.
    // 😀 = 4 bytes (0..4), " " = 4..5, helo = 5..9, " " = 9..10,
    // 👍🏽 = 8 bytes (10..18), " " = 18..19, wrld = 19..23, " " = 23..24,
    // hello = 24..29, 😀 = 29..33.
    let emoji_text = "😀 helo 👍🏽 wrld hello😀";
    assert_eq!(&emoji_text[5..9], "helo");
    assert_eq!(&emoji_text[19..23], "wrld");
    type_and_wait(cx, &english, emoji_text);
    wait_for_misspellings(cx, &english, &[5..9, 19..23]);
}

#[gpui::test]
fn vietnamese_composed_and_decomposed_check_and_suggest_with_original_ranges(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    write_vietnamese(dir.path(), "vi_VN");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);
    let vietnamese = ready_field(cx, "vi-VN");

    // Composed (NFC) valid words accepted; composed misspelling marked at exact range.
    let composed = format!("{TOI_NFC} {NGUOI_NFC} {VIET_NFC} {VUONN_NFC}");
    let nfc_start = composed.find(VUONN_NFC).unwrap();
    let nfc_end = nfc_start + VUONN_NFC.len();
    type_and_wait(cx, &vietnamese, &composed);
    wait_for_misspellings(cx, &vietnamese, &[nfc_start..nfc_end]);
    assert_eq!(&composed[nfc_start..nfc_end], VUONN_NFC);

    // Decomposed (NFD) valid words accepted against the NFC dictionary;
    // decomposed misspelling marked with exact UTF-8 byte range in the original NFD text.
    let decomposed = format!("{TOI_NFD} {NGUOI_NFD} {VIET_NFD} {VUONN_NFD}");
    let nfd_start = decomposed.find(VUONN_NFD).unwrap();
    let nfd_end = nfd_start + VUONN_NFD.len();
    type_and_wait(cx, &vietnamese, &decomposed);
    wait_for_misspellings(cx, &vietnamese, &[nfd_start..nfd_end]);
    assert_eq!(&decomposed[nfd_start..nfd_end], VUONN_NFD);

    // Suggestions for the decomposed misspelling come from the Vietnamese dictionary.
    let suggested = suggestions(cx, &vietnamese, nfd_start..nfd_end);
    assert!(
        suggested.iter().any(|word| word.as_str() == VUON_NFC),
        "expected Vietnamese suggestion {VUON_NFC:?} for decomposed {VUONN_NFD:?}, got {suggested:?}"
    );
}

#[gpui::test]
fn words_over_360_bytes_are_skipped_and_not_marked(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);
    let english = ready_field(cx, "en-US");

    let long_ascii = "a".repeat(361);
    let long_multibyte = "\u{00E9}".repeat(181); // 181 chars, 362 UTF-8 bytes
    assert!(long_ascii.len() > 360);
    assert!(long_multibyte.len() > 360);

    let text = format!("hello {long_ascii} {long_multibyte} wrld");
    let wrld_start = text.rfind("wrld").unwrap();
    type_and_wait(cx, &english, &text);
    wait_for_misspellings(cx, &english, &[wrld_start..text.len()]);
}

#[gpui::test]
fn suggestions_come_from_the_dictionary_and_are_capped_at_five(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    write_english(dir.path(), "en_US");

    let backend = SpellcheckBackend::hunspell(vec![dir.path().to_path_buf()], &[]);
    let _data = setup(cx, &backend);
    let english = ready_field(cx, "en-US");

    let dictionary: HashSet<&str> = ENGLISH_WORDS.iter().copied().collect();

    // "zat" is 1 edit away from 7 dictionary words (cat, bat, hat, mat, rat, sat, pat).
    type_and_wait(cx, &english, "zat helo");
    wait_for_misspellings(cx, &english, &[0..3, 4..8]);

    let zat_suggestions = suggestions(cx, &english, 0..3);
    assert!(
        !zat_suggestions.is_empty(),
        "expected suggestions for \"zat\""
    );
    assert!(
        zat_suggestions.len() <= 5,
        "suggestions must be capped at 5, got {zat_suggestions:?}"
    );
    let unique: HashSet<&str> = zat_suggestions.iter().map(|s| s.as_str()).collect();
    assert_eq!(
        unique.len(),
        zat_suggestions.len(),
        "suggestions must not contain duplicates: {zat_suggestions:?}"
    );
    for word in &zat_suggestions {
        assert!(
            dictionary.contains(word.as_str()),
            "suggestion {word:?} did not come from the dictionary"
        );
    }

    let helo_suggestions = suggestions(cx, &english, 4..8);
    assert!(
        helo_suggestions.iter().any(|word| word.as_str() == "hello"),
        "expected \"hello\" among suggestions for \"helo\", got {helo_suggestions:?}"
    );
    assert!(helo_suggestions.len() <= 5);
}

#[test]
fn learned_word_is_accepted_survives_restart_never_suggested_and_leaves_dictionary_untouched() {
    let dicts = TempDir::new().unwrap();
    let data = TempDir::new().unwrap();
    write_english(dicts.path(), "en_US");
    let dicts_before = snapshot_files(dicts.path());
    let dictionary: HashSet<&str> = ENGLISH_WORDS.iter().copied().collect();

    {
        let backend = SpellcheckBackend::hunspell(vec![dicts.path().to_path_buf()], &[]);
        let mut cx = new_app(10, &backend, data.path());

        let first = ready_field(&mut cx, "en-US");
        let second = ready_field(&mut cx, "en-US");
        set_text(&mut cx, &first, "flurb flurbb");
        set_text(&mut cx, &second, "flurb flurbb");
        cx.executor().advance_clock(SPELLCHECK_DELAY);
        wait_for_misspellings(&mut cx, &first, &[0..5, 6..12]);
        wait_for_misspellings(&mut cx, &second, &[0..5, 6..12]);

        learn_word(&mut cx, &first, 0..5).expect("Learn in app succeeds");
        wait_for_misspellings(&mut cx, &first, &[6..12]);
        wait_for_misspellings(&mut cx, &second, &[6..12]);

        // Learned words are accepted, never suggested (even for a 1-edit neighbor like "flurbb").
        let suggested = suggestions(&mut cx, &first, 6..12);
        assert!(
            !suggested.iter().any(|word| word.as_str() == "flurb"),
            "a learned word must never be suggested: {suggested:?}"
        );
        for word in &suggested {
            assert!(
                dictionary.contains(word.as_str()),
                "suggestion {word:?} must come only from the Hunspell dictionary"
            );
        }
    }

    assert_eq!(
        snapshot_files(dicts.path()),
        dicts_before,
        "Learn must never modify dictionary files"
    );

    // Restart: fresh app and fresh Hunspell backend against the same data folder.
    {
        let backend = SpellcheckBackend::hunspell(vec![dicts.path().to_path_buf()], &[]);
        let mut cx = new_app(11, &backend, data.path());

        let field = ready_field(&mut cx, "en-US");
        type_and_wait(&mut cx, &field, "flurb flurbb");
        wait_for_misspellings(&mut cx, &field, &[6..12]);

        let suggested = suggestions(&mut cx, &field, 6..12);
        assert!(
            !suggested.iter().any(|word| word.as_str() == "flurb"),
            "a learned word must never be suggested after restart: {suggested:?}"
        );
    }
}

#[gpui::test]
fn ignore_works_per_field_and_language_without_writing_to_disk_or_dictionary(
    cx: &mut TestAppContext,
) {
    let dicts = TempDir::new().unwrap();
    write_english(dicts.path(), "en_US");
    write_vietnamese(dicts.path(), "vi_VN");
    let dicts_before = snapshot_files(dicts.path());

    let backend = SpellcheckBackend::hunspell(vec![dicts.path().to_path_buf()], &[]);
    let data = setup(cx, &backend);

    let first = ready_field(cx, "en-US");
    let second = ready_field(cx, "en-US");
    set_text(cx, &first, "helo wrld");
    set_text(cx, &second, "helo wrld");
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &first, &[0..4, 5..9]);
    wait_for_misspellings(cx, &second, &[0..4, 5..9]);

    ignore_word(cx, &first, 0..4);
    wait_for_misspellings(cx, &first, &[5..9]);
    settle(cx);
    assert_eq!(
        misspellings(cx, &second),
        vec![0..4, 5..9],
        "Ignore must stay scoped to the field"
    );

    // Switching languages does not carry the Ignore over.
    set_spellcheck(cx, &first, language("vi-VN"));
    wait_for_status(cx, &first, available("vi-VN"));
    cx.executor().advance_clock(SPELLCHECK_DELAY);
    wait_for_misspellings(cx, &first, &[0..4, 5..9]);

    // Dropping the field ends its ignores.
    drop(first);
    cx.run_until_parked();

    let fresh = ready_field(cx, "en-US");
    type_and_wait(cx, &fresh, "helo");
    wait_for_misspellings(cx, &fresh, &[0..4]);

    assert!(
        snapshot_files(data.path()).is_empty(),
        "Ignore must write nothing to the data folder"
    );
    assert_eq!(
        snapshot_files(dicts.path()),
        dicts_before,
        "Ignore must never modify dictionary files"
    );
}
