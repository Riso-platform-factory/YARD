use super::humanize_action_name;
use super::matching::{SearchKeys, match_query, query_words, rank_candidates, rank_commands};

#[test]
fn humanize_formats_namespaces_underscores_words_and_acronyms() {
    assert_eq!(
        humanize_action_name("editor::GoToDefinition"),
        "editor: go to definition"
    );
    assert_eq!(
        humanize_action_name("editor::Backspace"),
        "editor: backspace"
    );
    assert_eq!(
        humanize_action_name("go_to_line::Toggle"),
        "go to line: toggle"
    );
    assert_eq!(
        humanize_action_name("yard::ToggleZoom"),
        "yard: toggle zoom"
    );
    assert_eq!(
        humanize_action_name("editor::FormatHTML"),
        "editor: format HTML"
    );
    assert_eq!(
        humanize_action_name("editor::HTMLFormat"),
        "editor: HTML format"
    );
    assert_eq!(
        humanize_action_name("zed::OpenURLInBrowser"),
        "zed: open URL in browser"
    );
}

#[test]
fn subsequence_matching_is_case_insensitive_and_rejects_non_subsequences() {
    assert!(match_query("tz", "yard: toggle zoom").is_some());
    assert!(match_query("TZ", "yard: toggle zoom").is_some());
    assert!(match_query("url", "zed: open URL").is_some());
    assert!(match_query("zt", "yard: toggle zoom").is_none());
    assert!(match_query("qeq", "palette test: quest").is_none());
}

#[test]
fn ranking_orders_word_starts_then_fewer_gaps_then_by_name() {
    let candidates = [
        "palette test: bequest",
        "palette test: quiet",
        "palette test: banquet",
        "palette test: quest",
        "yard: toggle zoom",
    ];
    let matched: Vec<&str> = rank_candidates("qe", &candidates)
        .into_iter()
        .map(|index| candidates[index])
        .collect();
    assert_eq!(
        matched,
        [
            "palette test: quest",
            "palette test: quiet",
            "palette test: banquet",
            "palette test: bequest",
        ]
    );
}

#[test]
fn empty_query_returns_every_command_by_name() {
    let candidates = ["yard: toggle zoom", "yard: focus down", "yard: hide"];
    let matched: Vec<&str> = rank_candidates("", &candidates)
        .into_iter()
        .map(|index| candidates[index])
        .collect();
    assert_eq!(
        matched,
        ["yard: focus down", "yard: hide", "yard: toggle zoom"]
    );
}

#[test]
fn optimal_subsequence_prefers_word_starts_and_tight_gaps_over_earlier_letters() {
    let candidates = ["ritual: tab size", "ritual: toggle zoom"];
    let matched: Vec<&str> = rank_candidates("tz", &candidates)
        .into_iter()
        .map(|index| candidates[index])
        .collect();
    assert_eq!(matched, ["ritual: toggle zoom", "ritual: tab size"]);
}

// YARD#142. The tests below are written before the code, against the seam the
// design names in `matching`:
//   `query_words(query: &str) -> Vec<String>`
//   `SearchKeys::new(label: &str, action_name: &str) -> SearchKeys`
//   `rank_commands(query: &str, keys: &[SearchKeys], labels: &[&str]) -> Vec<usize>`
// `label` is the row's text in the current language, `action_name` the GPUI
// action name (`yard::ToggleZoom`), whose readable English form is the second
// name searched. `rank_commands` returns indices into `keys`/`labels`.

/// One command of a ranking fixture: its label and its GPUI action name.
type Command = (&'static str, &'static str);

/// The labels of the commands `query` finds, in ranked order.
fn ranked(query: &str, commands: &[Command]) -> Vec<&'static str> {
    let keys: Vec<SearchKeys> = commands
        .iter()
        .map(|(label, action_name)| SearchKeys::new(label, action_name))
        .collect();
    let labels: Vec<&str> = commands.iter().map(|(label, _)| *label).collect();
    rank_commands(query, &keys, &labels)
        .into_iter()
        .map(|index| commands[index].0)
        .collect()
}

const VIETNAMESE_WINDOWS: [Command; 3] = [
    ("yard: đóng cửa sổ", "yard::CloseWindow"),
    ("yard: cửa sổ mới", "yard::NewWindow"),
    ("yard: thu nhỏ", "yard::Minimize"),
];

const VIETNAMESE_ZOOM: [Command; 3] = [
    ("yard: bật/tắt thu phóng", "yard::ToggleZoom"),
    ("yard: phóng to", "yard::Zoom"),
    ("yard: ẩn khung", "yard::Hide"),
];

#[test]
fn query_words_fold_case_and_accents_and_split_at_spaces_underscores_and_double_colons() {
    assert_eq!(query_words("dong cua so"), ["dong", "cua", "so"]);
    assert_eq!(query_words("  ĐÓNG   Cửa sổ "), ["dong", "cua", "so"]);
    assert_eq!(query_words("zoom "), ["zoom"]);
    assert_eq!(query_words("toggle_zoom"), ["toggle", "zoom"]);
    assert_eq!(query_words("yard::toggle_zoom"), ["yard", "toggle", "zoom"]);
    // Only spaces, `_` and `::` separate words: a camel-case name is one word.
    assert_eq!(query_words("yard::ToggleZoom"), ["yard", "togglezoom"]);
    for blank in ["", " ", "   ", "::", "_", " :: _ "] {
        assert!(
            query_words(blank).is_empty(),
            "{blank:?} holds no word: {:?}",
            query_words(blank)
        );
    }
}

#[test]
fn words_match_in_any_order_ignoring_case_accents_and_spacing() {
    for query in [
        "dong cua so",
        "DONG CUA SO",
        "đóng cửa sổ",
        "Đóng Cửa Sổ",
        "so dong",
        "  cua   dong  ",
        "dong",
    ] {
        assert_eq!(
            ranked(query, &VIETNAMESE_WINDOWS),
            ["yard: đóng cửa sổ"],
            "{query:?} finds `yard: đóng cửa sổ` alone"
        );
    }
    // Both window commands hold `cua` and `so` at word starts: a tie, by label.
    assert_eq!(
        ranked("so cua", &VIETNAMESE_WINDOWS),
        ["yard: cửa sổ mới", "yard: đóng cửa sổ"]
    );
    // Every word must match: one that matches nothing empties the list.
    for query in ["dong cua soo", "dong xyz", "xyz"] {
        assert_eq!(
            ranked(query, &VIETNAMESE_WINDOWS),
            [] as [&str; 0],
            "{query:?} holds a word that no name has"
        );
    }
}

#[test]
fn a_trailing_space_underscores_and_double_colons_count_as_spaces() {
    let commands = [
        ("yard: toggle zoom", "yard::ToggleZoom"),
        ("yard: zoom", "yard::Zoom"),
        ("yard: hide", "yard::Hide"),
    ];
    let zoom = ranked("zoom", &commands);
    assert_eq!(zoom, ["yard: toggle zoom", "yard: zoom"]);
    for query in ["zoom ", " zoom", "  zoom  "] {
        assert_eq!(
            ranked(query, &commands),
            zoom,
            "{query:?} finds what `zoom` finds"
        );
    }
    for query in [
        "toggle zoom",
        "toggle  zoom ",
        "toggle_zoom",
        "yard::ToggleZoom",
        "yard::toggle_zoom",
        "Yard::Toggle_Zoom",
        "zoom toggle yard",
    ] {
        assert_eq!(
            ranked(query, &commands),
            ["yard: toggle zoom"],
            "{query:?} finds `yard: toggle zoom` alone"
        );
    }
}

#[test]
fn an_action_name_as_written_in_a_keymap_finds_its_command() {
    // The labels say nothing in English: only the action name can match.
    let commands = [
        ("lệnh một", "yard::ToggleZoom"),
        ("lệnh hai", "editor::GoToDefinition"),
        ("lệnh ba", "go_to_line::Toggle"),
        ("lệnh bốn", "editor::FormatHTML"),
        ("lệnh năm", "zed::OpenURLInBrowser"),
        ("lệnh sáu", "palette_test::Quest"),
    ];
    for (label, action_name) in commands {
        assert_eq!(
            ranked(action_name, &commands),
            [label],
            "`{action_name}` finds its own command alone"
        );
        assert_eq!(
            ranked(&humanize_action_name(action_name), &commands),
            [label],
            "the readable name of `{action_name}` finds its own command alone"
        );
    }
    assert_eq!(ranked("format_html", &commands), ["lệnh bốn"]);
    assert_eq!(ranked("go to line", &commands), ["lệnh ba"]);
}

#[test]
fn a_command_matches_by_its_label_or_by_its_english_name_never_by_a_mix() {
    // By the label in the current language, with or without accents.
    for query in ["tat thu phong", "tắt thu phóng", "bat/tat"] {
        assert_eq!(
            ranked(query, &VIETNAMESE_ZOOM),
            ["yard: bật/tắt thu phóng"],
            "{query:?} matches the Vietnamese label"
        );
    }
    // By the readable English action name, which the row does not show.
    for query in ["toggle zoom", "toggle", "yard::ToggleZoom", "toggle_zoom"] {
        assert_eq!(
            ranked(query, &VIETNAMESE_ZOOM),
            ["yard: bật/tắt thu phóng"],
            "{query:?} matches the English action name"
        );
    }
    assert_eq!(ranked("hide", &VIETNAMESE_ZOOM), ["yard: ẩn khung"]);
    // `toggle` is only in the English name and `phong` only in the label:
    // the words of one query must all be in the same name.
    for query in ["toggle phong", "phong toggle", "zoom thu"] {
        assert_eq!(
            ranked(query, &VIETNAMESE_ZOOM),
            [] as [&str; 0],
            "{query:?} mixes the two names"
        );
    }
}

#[test]
fn the_better_of_the_two_ranks_counts_and_a_command_is_listed_once() {
    // For `qe`: `quest` matches at a word start with one gap, `quiet` at a
    // word start with two gaps, `banquet` and `bequest` inside a word.
    let commands = [
        // Best by its label (`quiet`); its English name is `x: bequest`.
        ("alpha: quiet", "x::Bequest"),
        // Best by its English name (`x: quest`); its label matches inside a word.
        ("beta: banquet", "x::Quest"),
        // Best by its label (`quest`); its English name is `x: banquet`.
        ("gamma: quest", "x::Banquet"),
    ];
    // By label alone the order would be gamma, alpha, beta; by English name
    // alone beta, alpha, gamma. `beta` and `gamma` tie and order by label.
    assert_eq!(
        ranked("qe", &commands),
        ["beta: banquet", "gamma: quest", "alpha: quiet"]
    );
    // A command that matches by both names is one row.
    let both = [("yard: toggle zoom", "yard::ToggleZoom")];
    assert_eq!(ranked("tz", &both), ["yard: toggle zoom"]);
    assert_eq!(ranked("toggle zoom", &both), ["yard: toggle zoom"]);
}

#[test]
fn ties_order_by_label_not_by_english_name() {
    // The labels order `phóng to`, `thu nhỏ`; the English names order
    // `yard: minimize`, `yard: zoom`.
    let commands = [
        ("yard: thu nhỏ", "yard::Minimize"),
        ("yard: phóng to", "yard::Zoom"),
    ];
    assert_eq!(
        ranked("yard", &commands),
        ["yard: phóng to", "yard: thu nhỏ"]
    );
}

#[test]
fn a_blank_or_separator_only_query_lists_every_command_by_label() {
    let english = [
        ("yard: toggle zoom", "yard::ToggleZoom"),
        ("yard: focus down", "yard::FocusDown"),
        ("yard: hide", "yard::Hide"),
    ];
    let vietnamese = [
        ("yard: thu nhỏ", "yard::Minimize"),
        ("yard: phóng to", "yard::Zoom"),
    ];
    for query in ["", " ", "   ", "::", "_", " :: _ "] {
        assert_eq!(
            ranked(query, &english),
            ["yard: focus down", "yard: hide", "yard: toggle zoom"],
            "{query:?} holds no word: every command, by label"
        );
        assert_eq!(
            ranked(query, &vietnamese),
            ["yard: phóng to", "yard: thu nhỏ"],
            "{query:?} holds no word: every command, by label"
        );
    }
}
