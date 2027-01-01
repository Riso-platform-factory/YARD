#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

use gpui::{
    Element, IntoElement, Pixels, Render, TestAppContext,
    accesskit::{Action, Node, Role},
    point, px, size,
};
use serde_json::Value;
use std::{cell::RefCell, fs, path::PathBuf};
use support::{Fixture, NORMALIZED, RAW};
use yard_ui::TextArea;

type Endpoint = (usize, usize);

fn selection(f: &mut Fixture) -> (Endpoint, Endpoint) {
    f.update(|area, window, _| area.a11y_selection(window))
}

fn set_selection(f: &mut Fixture, anchor: Endpoint, focus: Endpoint) -> bool {
    f.update(|area, window, cx| area.set_a11y_selection(anchor, focus, window, cx))
}

#[gpui::test]
fn accessibility_runs_cover_every_visual_row_including_empty_and_offscreen_rows(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 100., Some(2), false);
    let empty = f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(empty.len(), 1);
    assert!(empty[0].text.is_empty());
    assert!(empty[0].character_lengths.is_empty());
    assert_eq!(selection(&mut f), ((0, 0), (0, 0)));

    let text = format!("{}\n\nlast\n", "m".repeat(40));
    f.set_text(&text);
    let rows = f.read(TextArea::visual_rows);
    let runs = f.update(|area, window, _| area.a11y_runs(window));
    assert!(rows.len() > 5, "the first line wraps outside the viewport");
    assert_eq!(runs.len(), rows.len());
    assert_eq!(
        runs.iter()
            .map(|run| -> &str { run.text.as_ref() })
            .collect::<String>(),
        text
    );
    for (row, run) in rows.iter().zip(&runs) {
        let end = row.end + usize::from(text.as_bytes().get(row.end) == Some(&b'\n'));
        assert_eq!(&*run.text, &text[row.start..end]);
        assert_eq!(
            run.character_lengths
                .iter()
                .map(|length| usize::from(*length))
                .sum::<usize>(),
            end - row.start
        );
    }
    assert_eq!(&*runs[runs.len() - 3].text, "\n");
    assert_eq!(runs[runs.len() - 3].character_lengths, [1]);
    assert!(runs.last().unwrap().text.is_empty());
    assert!(runs.last().unwrap().character_lengths.is_empty());
    let trailing = (runs.len() - 1, 0);
    assert_eq!(selection(&mut f), (trailing, trailing));

    let blank = (runs.len() - 3, 0);
    assert!(set_selection(&mut f, blank, blank));
    assert_eq!(f.caret(), 41, "the empty middle line can hold the caret");
    assert_eq!(selection(&mut f), (blank, blank));
}

#[gpui::test]
fn accessibility_runs_use_grapheme_byte_lengths_and_editor_word_classes(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 400., Some(2), false);
    f.set_text("a_e\u{301}??👩🏽‍💻 b9\r\n");
    let runs = f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(runs.len(), 2);
    let first = &runs[0];
    assert_eq!(&*first.text, "a_e\u{301}??👩🏽‍💻 b9\n");
    assert_eq!(first.character_lengths, [1, 1, 3, 1, 1, 15, 1, 1, 1, 1]);
    assert!(first.word_starts.windows(2).all(|pair| pair[0] < pair[1]));
    // The first start can be implicit. AccessKit also permits trailing
    // whitespace to be included in the preceding word.
    assert_eq!(
        first
            .word_starts
            .iter()
            .copied()
            .filter(|index| ![0, 6, 9].contains(index))
            .collect::<Vec<_>>(),
        [3, 7]
    );

    for index in (0..first.character_lengths.len()).rev() {
        f.keys("left");
        assert_eq!(selection(&mut f), ((0, index), (0, index)));
    }

    let mut wrapped = Fixture::new(cx, 100., None, false);
    wrapped.set_text(&"m".repeat(40));
    let runs = wrapped.update(|area, window, _| area.a11y_runs(window));
    assert!(runs.len() > 2);
    assert!(
        runs[1..].iter().all(|run| run.word_starts.is_empty()),
        "a soft wrap doesn't start a new word"
    );
}

#[gpui::test]
fn accessibility_run_ids_survive_equal_layout_and_edits_on_later_rows(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 100., Some(3), false);
    let text = format!("{}\nsecond\nlast", "m".repeat(34));
    f.set_text(&text);
    let before = f.update(|area, window, _| area.a11y_runs(window));
    let ids: Vec<_> = before.iter().map(|run| run.id_key).collect();
    assert!(ids.len() > 3);
    assert_eq!(
        ids.iter().collect::<std::collections::HashSet<_>>().len(),
        ids.len()
    );
    f.set_text(&text);
    let equal = f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(equal.iter().map(|run| run.id_key).collect::<Vec<_>>(), ids);
    f.cx.simulate_input("!");
    f.draw();
    let edited = f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(edited.len(), before.len());
    assert_eq!(&*edited.last().unwrap().text, "last!");
    assert_eq!(
        edited[..edited.len() - 1]
            .iter()
            .map(|run| run.id_key)
            .collect::<Vec<_>>(),
        ids[..ids.len() - 1]
    );
}

#[gpui::test]
fn accessibility_caret_preserves_both_affinities_at_a_soft_break(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 100., Some(5), false);
    f.set_text(&"m".repeat(40));
    let rows = f.read(TextArea::visual_rows);
    let edge = rows[0].end;
    assert_eq!(rows[1].start, edge);
    f.shortcut(if cfg!(target_os = "macos") {
        "up"
    } else {
        "home"
    });
    for _ in 0..edge {
        f.keys("right");
    }
    for (run, character) in [(0, edge), (1, 0)] {
        let endpoint = (run, character);
        assert_eq!(f.caret(), edge);
        assert_eq!(selection(&mut f), (endpoint, endpoint));
        assert!(set_selection(&mut f, endpoint, endpoint));
        assert_eq!(selection(&mut f), (endpoint, endpoint));
        f.keys("right left");
    }
}

#[gpui::test]
fn accessibility_selection_round_trips_in_both_directions_across_soft_and_hard_breaks(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 100., Some(3), false);
    let first = "m".repeat(34);
    let text = format!("{first}\nlast");
    f.set_text(&text);
    let rows = f.read(TextArea::visual_rows);
    let last_run = rows.len() - 1;
    assert!(last_run >= 3);
    let start = (0, 1);
    let end = (last_run, 2);
    assert_eq!(selection(&mut f), ((last_run, 4), (last_run, 4)));
    f.keys("left left");
    for _ in 1..first.len() + 3 {
        f.keys("shift-left");
    }
    let reversed = selection(&mut f);
    assert_eq!(reversed, (end, start));
    assert!(f.read(TextArea::selection_reversed));
    assert!(set_selection(&mut f, reversed.0, reversed.1));
    assert_eq!(selection(&mut f), reversed);
    assert_eq!(f.read(TextArea::selection), 1..first.len() + 3);
    assert!(f.read(TextArea::selection_reversed));

    f.keys("left");
    for _ in 1..first.len() + 3 {
        f.keys("shift-right");
    }
    let forward = selection(&mut f);
    assert_eq!(forward, (start, end));
    assert!(set_selection(&mut f, forward.0, forward.1));
    assert_eq!(selection(&mut f), forward);
    assert_eq!(f.read(TextArea::selection), 1..first.len() + 3);
    assert!(!f.read(TextArea::selection_reversed));
}

#[gpui::test]
fn read_only_accessibility_selection_reveals_the_focus_and_refuses_invalid_endpoints(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::new(cx, 240., Some(2), true);
    let text = "abcd\n".repeat(7) + "abcd";
    f.set_text(&text);
    let viewport = f.viewport();
    let start = (0, 1);
    let end = (7, 2);
    for (anchor, focus, caret) in [(start, end, 37), (end, start, 1)] {
        assert!(set_selection(&mut f, anchor, focus));
        f.draw();
        assert_eq!(f.caret(), caret);
        assert_eq!(selection(&mut f), (anchor, focus));
        assert!(viewport.contains(&f.bounds(caret..caret).center()));
    }
    let before_scroll = f.read(TextArea::scroll_y);
    for (anchor, focus) in [((usize::MAX, 0), start), (end, (0, 6))] {
        assert!(!set_selection(&mut f, anchor, focus));
        f.draw();
        assert_eq!(f.read(TextArea::selection), 1..37);
        assert!(f.read(TextArea::selection_reversed));
        assert_eq!(selection(&mut f), (end, start));
        assert_eq!(f.read(TextArea::scroll_y), before_scroll);
    }
    assert_eq!(f.text(), text);
    assert_eq!(f.changed.get(), 1);
    assert_eq!(f.read(TextArea::undo_len), 0);
}

#[gpui::test]
fn accessibility_runs_rebuild_once_per_revision_and_width(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 100., Some(3), false);
    f.update(|area, window, _| area.a11y_runs(window));
    let baseline = f.read(TextArea::a11y_runs_built);
    let paragraph = "some text ".repeat(10_240);
    f.set_text(&paragraph);
    let runs = f.update(|area, window, _| area.a11y_runs(window));
    assert!(runs.len() > 100);
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 1);
    f.draw();
    f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 1);
    f.cx.executor()
        .advance_clock(std::time::Duration::from_millis(1100));
    f.draw();
    f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 1);
    f.wheel(-80.);
    assert!(f.read(TextArea::scroll_y) > Pixels::ZERO);
    f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 1);

    f.host.update(&mut f.cx, |host, cx| {
        host.width = px(200.);
        cx.notify();
    });
    f.draw();
    let wider = f.update(|area, window, _| area.a11y_runs(window));
    assert!(wider.len() < runs.len());
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 2);
    f.cx.simulate_input("x");
    f.draw();
    let edited = f.update(|area, window, _| area.a11y_runs(window));
    assert!(edited.last().unwrap().text.ends_with('x'));
    f.draw();
    f.update(|area, window, _| area.a11y_runs(window));
    assert_eq!(f.read(TextArea::a11y_runs_built), baseline + 3);
}

fn rendered_metadata(f: &mut Fixture) -> Node {
    // TestPlatform never activates AccessKit. Read the same Element metadata
    // that GPUI uses to construct an active adapter's node.
    let area = f.area.clone();
    let node = RefCell::new(None);
    f.cx.draw(
        point(px(0.), px(0.)),
        size(px(240.), px(140.)),
        |window, cx| {
            area.update(cx, |area, cx| {
                let element = area.render(window, cx).into_element();
                let role = element
                    .a11y_role()
                    .expect("the rendered TextArea has a role");
                assert!(
                    element.id().is_some(),
                    "the accessibility node has a stable element id"
                );
                let mut metadata = Node::new(role);
                element.write_a11y_info(&mut metadata);
                node.replace(Some(metadata));
                element
            })
        },
    );
    node.into_inner().unwrap()
}

#[gpui::test]
fn rendered_metadata_exposes_name_value_role_and_editability(cx: &mut TestAppContext) {
    let mut f = Fixture::new(cx, 240., None, false);
    f.set_text(RAW);
    let node = rendered_metadata(&mut f);
    assert_eq!(node.role(), Role::MultilineTextInput);
    assert_eq!(node.value(), Some(NORMALIZED));
    assert_eq!(node.label(), Some("Notes"));
    assert!(node.supports_action(Action::Focus));
    assert!(node.supports_action(Action::SetValue));
    assert!(!node.is_read_only());

    let mut unlabeled = Fixture::with_label(cx, 240., None, true, None);
    unlabeled.set_text(RAW);
    unlabeled.update(|area, _, cx| area.set_placeholder("A fallback name", cx));
    let node = rendered_metadata(&mut unlabeled);
    assert_eq!(node.role(), Role::MultilineTextInput);
    assert_eq!(node.label(), Some("A fallback name"));
    assert_eq!(node.value(), Some(NORMALIZED));
    assert!(node.supports_action(Action::Focus));
    assert!(!node.supports_action(Action::SetValue));
    // The positive read-only bit is applied by the synthetic-children
    // callback, which requires an active tree and a GPUI-owned builder.
    // The native test below asserts that bit using the adapter capture.
    unlabeled.update(|area, _, cx| area.set_label("New label", cx));
    assert_eq!(rendered_metadata(&mut unlabeled).label(), Some("New label"));
    assert_eq!(unlabeled.changed.get(), 1);
}

#[gpui::test]
fn text_area_without_label_or_placeholder_has_no_accessible_name(cx: &mut TestAppContext) {
    let mut f = Fixture::with_label(cx, 240., None, false, None);
    f.update(|area, _, cx| area.set_placeholder("", cx));
    let tree = a11y::draw_tree(&mut f.cx);
    assert_eq!(
        a11y::find_by_role(&tree, Role::MultilineTextInput)
            .1
            .label(),
        None
    );
}

fn native_dump(file: &str) -> Value {
    let dir = std::env::var_os("TEXT_AREA_A11Y_DUMPS").expect("set TEXT_AREA_A11Y_DUMPS");
    let path = PathBuf::from(dir).join(file);
    serde_json::from_slice(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
#[ignore = "requires live GPUI accessibility tree dumps"]
fn native_tree_keeps_the_same_focused_multiline_node() {
    // Capture Window::debug_a11y_tree_json() for a focused TextArea with value
    // "one\ntwo". Take labelled.json and read-only.json in the same window,
    // before and after enabling read-only. For placeholder.json use a control
    // built without a label and with the same value.
    // GPUI's debug JSON omits the raw read-only flag. Capture it directly
    // from the native adapter (for example UIA Value.IsReadOnly on Windows)
    // in native-read-only.json, keyed by the same snapshot filenames.
    let native_state = native_dump("native-read-only.json");
    let mut stable_id = None;
    for (file, label, editable) in [
        ("labelled.json", "Notes", true),
        ("placeholder.json", "Write something…", true),
        ("read-only.json", "Notes", false),
    ] {
        let dump = native_dump(file);
        let nodes = dump["nodes"].as_object().expect("debug dump nodes");
        let mut areas = nodes
            .iter()
            .filter(|(_, node)| node["aria"]["role"] == "MultilineTextInput");
        let (key, node) = areas.next().expect("one multiline input node");
        assert!(areas.next().is_none());
        assert_eq!(dump["gpui_focus"], key.as_str(), "{file}");
        assert_eq!(node["aria"]["label"], label, "{file}");
        assert_eq!(node["aria"]["value"], "one\ntwo", "{file}");
        let actions = node["aria"]["on_action"]
            .as_array()
            .expect("Focus is registered");
        assert_eq!(
            actions.iter().any(|action| action == "SetValue"),
            editable,
            "{file}"
        );
        assert_eq!(
            native_state[file]["read_only"].as_bool(),
            Some(!editable),
            "{file}"
        );
        let id = node["accesskit_id"].as_str().expect("stable AccessKit id");
        if file != "placeholder.json" {
            assert_eq!(
                stable_id.get_or_insert(id.to_owned()).as_str(),
                id,
                "{file}"
            );
        }
    }
}

#[test]
#[ignore = "requires a native SetValue-capable adapter and captured action observations"]
fn native_set_value_normalizes_undoes_and_refuses_writes_in_read_only() {
    // Record set-value.json from the live fixture. Begin with "before\nwrite"
    // and a fresh undo stack. Dispatch AccessKit SetValue with support::RAW,
    // move left once, dispatch the same raw write again, then invoke Undo.
    // Enable read-only and attempt SetValue with a different value. Capture
    // each named step's value, byte caret and Changed count relative to setup.
    // Capture the platform's read-only state as `read_only` in the last step.
    let observed = native_dump("set-value.json");
    let original = "before\nwrite";
    for (step, value, caret, changed) in [
        ("write", NORMALIZED, NORMALIZED.len(), 1),
        ("equal", NORMALIZED, NORMALIZED.len() - 1, 1),
        ("undo", original, original.len(), 2),
        ("read_only", original, original.len(), 2),
    ] {
        assert_eq!(observed[step]["value"], value, "{step}");
        assert_eq!(observed[step]["caret"], caret, "{step}");
        assert_eq!(observed[step]["changed"], changed, "{step}");
    }
    assert_eq!(observed["read_only"]["read_only"], true);
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[test]
#[ignore = "requires a live GPUI tree dump and a platform accessibility selection capture"]
fn native_multiline_text_exposes_text_runs_and_selected_text() {
    // In an active accessibility session, use a TextArea wide enough to hold
    // "note" and "last" without wrapping. Load "note\nlast" and select
    // characters 2..7. Save Window::debug_a11y_tree_json() as
    // text-runs-<os>.json and collect the native adapter's readback in
    // text-selection-<os>.json. Use the Rust target names macos, windows and linux.
    let os = std::env::consts::OS;
    let tree = native_dump(&format!("text-runs-{os}.json"));
    let nodes = tree["nodes"].as_object().expect("GPUI debug dump nodes");
    let mut inputs = nodes.values().filter(|node| {
        node["aria"]["role"] == "MultilineTextInput" && node["aria"]["value"] == "note\nlast"
    });
    let input = inputs.next().expect("the multiline TextArea node");
    assert!(inputs.next().is_none());
    let actions = input["aria"]["on_action"]
        .as_array()
        .expect("registered actions");
    assert!(actions.iter().any(|action| action == "SetTextSelection"));
    let children = input["children"].as_array().expect("text-run children");
    assert_eq!(children.len(), 2);
    for (child, text) in children.iter().zip(["note\n", "last"]) {
        let run = &nodes[child.as_str().unwrap()];
        assert_eq!(run["aria"]["role"], "TextRun");
        assert_eq!(run["aria"]["value"], text);
    }

    let native = native_dump(&format!("text-selection-{os}.json"));
    // macOS: read AXSelectedTextRange and AXSelectedText from AXTextArea.
    #[cfg(target_os = "macos")]
    {
        assert_eq!(native["AXRole"], "AXTextArea");
        assert_eq!(native["AXSelectedTextRange"]["location"], 2);
        assert_eq!(native["AXSelectedTextRange"]["length"], 5);
        assert_eq!(native["AXSelectedText"], "te\nla");
    }
    // Windows: record the number of TextPattern.GetSelection() ranges and
    // the selected range's GetText(-1) from the UIA Edit control.
    #[cfg(target_os = "windows")]
    {
        assert_eq!(native["uia_selection_count"], 1);
        assert_eq!(native["uia_selected_text"], "te\nla");
    }
    // Linux: record GetNSelections, GetSelection(0), and GetText over those
    // endpoints from the native org.a11y.atspi.Text interface.
    #[cfg(target_os = "linux")]
    {
        assert_eq!(native["atspi_selection_count"], 1);
        assert_eq!(native["atspi_selection"]["start"], 2);
        assert_eq!(native["atspi_selection"]["end"], 7);
        assert_eq!(native["atspi_selected_text"], "te\nla");
    }
}
