#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
mod tour_cards_support;

use gpui::{
    App, ClipboardItem, EntityId, ExternalPaths, FileDropEvent, Global, Image, ImageFormat,
    MouseButton, Pixels, Point, VisualTestContext, WeakEntity,
    accesskit::{Action, Live, NodeId, Role, TreeUpdate},
    point, px,
};
use std::{cell::Cell, fs, path::PathBuf, rc::Rc, sync::OnceLock};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, focused_border_quads_in, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use yard_shell::{
    ClipboardAdapter, ClipboardKind, ClipboardRefusal, Extension, set_clipboard_adapter,
};
use yard_test::{Trace, capture_logs, capture_logs_on_all_threads};
use yard_ui::drag_drop::{FileDropTarget, FilesDropped};

const ENV: &str = "CLIPBOARD_TOUR";
const UNSET_CLIPBOARD: &str = "private-clipboard-seed-4029";
const PASTE_TEXT: &str = "private-clipboard-paste-5857 Tiếng Việt 🦑";
const UNKNOWN: &str = "private-clipboard-case-7152";
const CLIPBOARD_BUTTONS: &[(&str, &str)] = &[
    ("clipboard-tour-copy-text", "Copy text"),
    ("clipboard-tour-paste-text", "Paste text"),
    ("clipboard-tour-copy-image", "Copy image"),
    ("clipboard-tour-paste-image", "Paste image"),
    ("clipboard-tour-copy-files", "Copy files"),
    ("clipboard-tour-paste-files", "Paste files"),
];
const DROP_TARGETS: &[(&str, &str, &str)] = &[
    (
        "clipboard-tour-any-files",
        "Any files",
        "clipboard-tour-any-files/choose-files",
    ),
    (
        "clipboard-tour-images-only",
        "Images only",
        "clipboard-tour-images-only/choose-files",
    ),
    (
        "clipboard-tour-files-and-folders",
        "Files and folders",
        "clipboard-tour-files-and-folders/choose-files",
    ),
];
const CHOOSE_FOLDER: &str = "clipboard-tour-files-and-folders/choose-folder";
const LEFT: &str = "clipboard-tour-left";
const RIGHT: &str = "clipboard-tour-right";
const REFUSING: &str = "clipboard-tour-refusing";
const SOURCE: &str = "clipboard-tour-item-0";
const HANDLE: &str = "clipboard-tour-item-0/handle";
const PREVIEW: &str = "clipboard-tour-preview";

#[derive(Clone, Default)]
struct ClipboardProbe {
    reads: Rc<Cell<usize>>,
    writes: Rc<Cell<usize>>,
    write_checks: Rc<Cell<usize>>,
}

impl Global for ClipboardProbe {}

#[derive(Default)]
struct FileDrops {
    targets: Vec<WeakEntity<FileDropTarget>>,
    batches: Vec<(EntityId, Vec<PathBuf>)>,
}

impl Global for FileDrops {}

impl ClipboardAdapter for ClipboardProbe {
    fn supports_write(&self, kind: ClipboardKind) -> bool {
        self.write_checks.set(self.write_checks.get() + 1);
        match kind {
            ClipboardKind::Text => true,
            ClipboardKind::Image => cfg!(any(target_os = "macos", target_os = "windows")),
            ClipboardKind::Files => false,
        }
    }

    fn read(&self, cx: &App) -> Result<Option<ClipboardItem>, ClipboardRefusal> {
        self.reads.set(self.reads.get() + 1);
        Ok(cx.read_from_clipboard())
    }

    fn write(&self, cx: &App, item: ClipboardItem) -> Result<(), ClipboardRefusal> {
        self.writes.set(self.writes.get() + 1);
        cx.write_to_clipboard(item);
        Ok(())
    }
}

fn install_probe(cx: &mut App, _: &Extension) {
    let probe = ClipboardProbe::default();
    cx.write_to_clipboard(ClipboardItem::new_string(UNSET_CLIPBOARD.into()));
    set_clipboard_adapter(cx, Box::new(probe.clone()));
    cx.set_global(probe);
    cx.observe_new::<FileDropTarget>(|_, _, cx| {
        let target = cx.entity();
        cx.default_global::<FileDrops>()
            .targets
            .push(target.downgrade());
        cx.subscribe_self(|_, event: &FilesDropped, cx| {
            let id = cx.entity_id();
            cx.default_global::<FileDrops>()
                .batches
                .push((id, event.paths.clone()));
        })
        .detach();
    })
    .detach();
}

fn spec() -> TourSpec {
    static EXTENSIONS: OnceLock<[(&str, yard_app::Init); 2]> = OnceLock::new();
    let extensions = EXTENSIONS.get_or_init(|| {
        let registered = yard::dev::extensions();
        let mut tours = registered
            .into_iter()
            .filter(|(name, _)| *name == "clipboard_dnd_tour");
        let tour = tours
            .next()
            .expect("register clipboard_dnd_tour in dev review");
        assert!(
            tours.next().is_none(),
            "register clipboard_dnd_tour only once"
        );
        [("test_clipboard_probe", install_probe), tour]
    });
    TourSpec::simple(
        "clipboard_dnd_tour",
        "clipboard-tour",
        ENV,
        "clipboard",
        extensions,
    )
    .with_expected_titles(&["Clipboard and drag"])
}

fn open(case: Option<&str>) -> BootedTour {
    // SAFETY: every test holds the tour lock while booting and interacting.
    unsafe { std::env::remove_var(ENV) };
    BootedTour::open_with_env(spec(), case, 16., 1400., 1200.)
}

fn clipboard(tour: &BootedTour) -> (usize, usize, Option<ClipboardItem>) {
    tour.cx.read(|cx| {
        let probe = cx.global::<ClipboardProbe>();
        (
            probe.reads.get(),
            probe.writes.get(),
            cx.read_from_clipboard(),
        )
    })
}

fn assert_idle_clipboard(tour: &BootedTour) {
    tour.cx
        .read(|cx| assert_eq!(cx.global::<ClipboardProbe>().write_checks.get(), 0));
    assert_eq!(
        clipboard(tour),
        (
            0,
            0,
            Some(ClipboardItem::new_string(UNSET_CLIPBOARD.into()))
        )
    );
}

fn assert_text(tour: &mut BootedTour, expected: &str) {
    let lines = tour.shaped_lines();
    let search = expected.to_lowercase();
    assert!(
        lines
            .iter()
            .any(|line| line.to_lowercase().contains(&search)),
        "missing {expected:?} in {lines:?}"
    );
}

fn focus_control(tour: &mut BootedTour, selector: &'static str) {
    let mut visual = tour.visual();
    let control = bounds(&mut visual, selector);
    for _ in 0..60 {
        visual.simulate_keystrokes("tab");
        tour.redraw();
        if visual.update(|window, cx| window.focused(cx).is_some())
            && !focused_border_quads_in(&mut visual, control.dilate(px(4.))).is_empty()
        {
            return;
        }
    }
    panic!("{selector} is not keyboard reachable");
}

#[test]
fn cards_are_inert_until_enabled_and_use_the_template() {
    let _lock = lock_tests();
    let mut disabled = open(None);
    let draw = RenderTrace::default();
    disabled.redraw_capturing(&draw);
    assert_eq!(draw.snapshot().cards, 0);
    assert_idle_clipboard(&disabled);
    const CASE_CONTROLS: &[(&str, &[&str])] = &[
        (
            "clipboard",
            &[CLIPBOARD_BUTTONS[0].0, CLIPBOARD_BUTTONS[1].0],
        ),
        ("drop", &[DROP_TARGETS[2].2, CHOOSE_FOLDER]),
        ("drag", &[SOURCE]),
    ];
    for &(case, selectors) in CASE_CONTROLS {
        // SAFETY: every test holds the tour lock, including while the template helper boots.
        unsafe { std::env::remove_var(ENV) };
        let case_spec = spec().with_control_selectors(selectors);
        verify_tour_card_template_with_env(
            if case == "drag" {
                case_spec.single_control()
            } else {
                case_spec
            },
            case,
        );
        let mut tour = open(Some(case));
        tour.redraw_capturing(&draw);
        assert_eq!(draw.snapshot().cards, 1, "{case}");
        assert_idle_clipboard(&tour);
        let mut visual = tour.visual();
        for &selector in selectors {
            let position = bounds(&mut visual, selector).center();
            visual.simulate_mouse_move(position, None, Default::default());
            tour.redraw();
            assert_idle_clipboard(&tour);
            focus_control(&mut tour, selector);
            tour.redraw();
            assert_idle_clipboard(&tour);
        }
    }
}

#[test]
fn unknown_case_warns_and_draws_one_refusal_card() {
    let _lock = lock_tests();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();
    capture_logs(|trace| {
        let mut tour = open(Some(UNKNOWN));
        let draw = RenderTrace::default();
        tour.redraw_capturing_in(trace, &draw);
        assert_eq!(draw.snapshot().cards, 1);
        tour_cards_support::assert_refused_page(&mut tour, &baseline, "clipboard_dnd_tour", true);
        assert_idle_clipboard(&tour);
        assert!(
            trace.warnings().iter().any(|warning| warning.contains(ENV))
                || trace
                    .lines()
                    .iter()
                    .any(|line| line.level == tracing::Level::WARN
                        && (line.message.contains(ENV)
                            || line.fields.values().any(|value| value == ENV))),
            "expected a WARN identifying {ENV}"
        );
        assert_private(trace, &[UNKNOWN, UNSET_CLIPBOARD]);
    });
}

fn assert_private(trace: &Trace, private: &[&str]) {
    let groups = trace.groups();
    // The separate file-dialog contract permits its own chooser result to carry paths.
    let lines: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            !(line.message == "chosen"
                && groups
                    .iter()
                    .any(|group| Some(group.id) == line.group && group.name == "file-dialog"))
        })
        .collect();
    let captured = format!("{:?} {:?} {:?}", groups, lines, trace.records());
    for secret in private {
        assert!(
            !captured.contains(secret),
            "private fixture data appeared in logs"
        );
    }
    trace.assert_no_errors();
}

fn assert_results(trace: &Trace, name: &str, count: usize) {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect();
    assert_eq!(groups.len(), count, "{name}");
    for group in groups {
        assert!(
            trace.lines_in(&group).last().is_some_and(|line| {
                line.level == tracing::Level::DEBUG && line.fields.contains_key("result")
            }),
            "{name} lacks a DEBUG result"
        );
    }
}

#[test]
fn only_copy_writes_and_only_paste_reads() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open(Some("clipboard"));
        let mut visual = tour.visual();
        let draw = RenderTrace::default();
        let rendered_text = tour.redraw_capturing_in(trace, &draw);
        let buttons = draw.snapshot().buttons;
        for &(selector, label) in CLIPBOARD_BUTTONS {
            bounds(&mut visual, selector);
            assert!(
                buttons.iter().any(|(id, _)| id == selector),
                "missing rendered button {selector}"
            );
            assert!(
                rendered_text.iter().any(|(text, _)| text == label),
                "missing visible button label {label:?}"
            );
        }
        assert_idle_clipboard(&tour);

        click(&mut visual, CLIPBOARD_BUTTONS[0].0);
        let (reads, writes, item) = clipboard(&tour);
        assert_eq!((reads, writes), (0, 1));
        let copied = item.and_then(|item| item.text()).expect("copied text");
        assert!(
            copied
                .chars()
                .any(|ch| matches!(ch, 'ă' | 'đ' | 'ơ' | 'ư' | 'ệ' | 'ế'))
        );
        assert!(copied.chars().any(|ch| ch >= '\u{1f300}'));

        let pasted = ClipboardItem::new_string(PASTE_TEXT.into());
        tour.cx.update(|cx| cx.write_to_clipboard(pasted.clone()));
        click(&mut visual, CLIPBOARD_BUTTONS[1].0);
        assert_eq!(clipboard(&tour), (1, 1, Some(pasted)));
        let length = PASTE_TEXT.chars().count().to_string();
        assert!(
            tour.shaped_lines()
                .iter()
                .any(|line| { line.contains(PASTE_TEXT) && line.contains(&length) }),
            "paste status must show the text and its character count"
        );

        click(&mut visual, CLIPBOARD_BUTTONS[2].0);
        let (reads, writes, image) = clipboard(&tour);
        assert_eq!(reads, 1);
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            assert_eq!(writes, 2);
            assert!(
                matches!(image.as_ref().unwrap().entries(), [gpui::ClipboardEntry::Image(image)] if image.format == ImageFormat::PNG)
            );
        } else {
            assert_eq!(writes, 1);
            assert_text(&mut tour, "unavailable");
        }

        click(&mut visual, CLIPBOARD_BUTTONS[4].0);
        assert_eq!(clipboard(&tour), (1, writes, image));
        assert_text(&mut tour, "unavailable");

        let jpeg =
            ClipboardItem::new_image(&Image::from_bytes(ImageFormat::JPEG, vec![255, 216, 255]));
        tour.cx.update(|cx| cx.write_to_clipboard(jpeg.clone()));
        click(&mut visual, CLIPBOARD_BUTTONS[3].0);
        assert_eq!(clipboard(&tour), (2, writes, Some(jpeg)));
        assert_text(&mut tour, "unavailable");

        let large = ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::PNG,
            vec![0; 16 * 1024 * 1024 + 1],
        ));
        tour.cx.update(|cx| cx.write_to_clipboard(large.clone()));
        click(&mut visual, CLIPBOARD_BUTTONS[3].0);
        assert_eq!(clipboard(&tour), (3, writes, Some(large)));
        assert_text(&mut tour, "too large");

        let empty = ClipboardItem::new_string(UNSET_CLIPBOARD.into());
        tour.cx.update(|cx| cx.write_to_clipboard(empty.clone()));
        click(&mut visual, CLIPBOARD_BUTTONS[5].0);
        assert_eq!(clipboard(&tour), (4, writes, Some(empty)));
        assert_results(trace, "clipboard-read", 4);
        assert_results(trace, "clipboard-write", 3);
        assert_private(trace, &[UNSET_CLIPBOARD, PASTE_TEXT, &copied]);
    });
}

fn highlighted(visual: &mut VisualTestContext, position: Point<Pixels>) -> bool {
    visual.update(|window, cx| {
        let background = yard_ui::color("drop_target_background", cx).expect("drop hover token");
        let position = position.scale(window.scale_factor());
        window
            .painted_quads()
            .iter()
            .any(|quad| quad.bounds.contains(&position) && quad.background == background.into())
    })
}

fn file_drop(tour: &mut BootedTour, choice: &'static str, paths: &[PathBuf], hover_status: &str) {
    let mut visual = tour.visual();
    let position = bounds(&mut visual, choice).center();
    visual.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.to_vec().into()),
    });
    visual.simulate_event(FileDropEvent::Pending { position });
    assert_text(tour, hover_status);
    for &(_, _, selector) in DROP_TARGETS {
        let target = bounds(&mut visual, selector).center();
        assert_eq!(
            highlighted(&mut visual, target),
            selector == choice,
            "{selector}"
        );
    }
    visual.simulate_event(FileDropEvent::Submit { position });
    visual.simulate_event(FileDropEvent::Ended);
    tour.redraw();
    assert!(!highlighted(&mut visual, position));
}

fn choose(tour: &mut BootedTour, selector: &'static str, path: PathBuf, folder: bool) {
    click(&mut tour.visual(), selector);
    assert!(tour.cx.did_prompt_for_paths(), "{selector}");
    tour.cx.simulate_path_prompt_response(|options| {
        assert_eq!((options.files, options.directories), (!folder, folder));
        Some(vec![path])
    });
    tour.redraw();
}

fn file_target(tour: &BootedTour, label: &str) -> (EntityId, gpui::accesskit::NodeId, TreeUpdate) {
    let index = DROP_TARGETS
        .iter()
        .position(|(_, candidate, _)| *candidate == label)
        .unwrap_or_else(|| panic!("unknown drop target label {label:?}"));
    let mut visual = tour.visual();
    let entity_id = visual.update(|_, cx| {
        cx.global::<FileDrops>()
            .targets
            .get(index)
            .and_then(WeakEntity::upgrade)
            .unwrap_or_else(|| panic!("missing file drop target {index} ({label:?})"))
            .entity_id()
    });
    let tree = a11y::draw_tree(&mut visual);
    let (group_id, _) = a11y::find_in(&tree, a11y::root_id(&tree), Role::Group, label);
    (entity_id, group_id, tree)
}

fn polite_status_in(tree: &TreeUpdate, group_id: NodeId) -> (NodeId, String) {
    let (id, node) = a11y::descendants(tree, group_id)
        .into_iter()
        .find(|(id, node)| {
            node.role() == Role::Status && a11y::parent_of(tree, *id) == Some(group_id)
        })
        .expect("target status");
    assert_eq!(node.live(), Some(Live::Polite));
    assert_eq!(node.label(), node.value());
    (id, node.value().unwrap().to_owned())
}

#[test]
fn drops_route_to_the_target_and_validate_whole_batches() {
    let _lock = lock_tests();
    let mut tour = open(Some("drop"));
    let fixture = tour
        .app
        .paths()
        .data_dir()
        .join("private-drop-fixtures-9923");
    fs::create_dir_all(&fixture).unwrap();
    let png = fixture.join("private-image-8562.png");
    let jpg = fixture.join("private-image-6842.jpg");
    let text = fixture.join("private-text-2660.txt");
    let folder = fixture.join("private-folder-3221");
    for path in [&png, &jpg, &text] {
        fs::write(path, []).unwrap();
    }
    fs::create_dir(&folder).unwrap();

    capture_logs_on_all_threads(|trace| {
        for &(selector, label, choose_files) in DROP_TARGETS {
            assert_text(&mut tour, label);
            bounds(&mut tour.visual(), selector);
            bounds(&mut tour.visual(), choose_files);
            let (_, group_id, snapshot) = file_target(&tour, label);
            let buttons: Vec<_> = a11y::descendants(&snapshot, group_id)
                .into_iter()
                .filter_map(|(_, node)| {
                    (node.role() == Role::Button && node.supports_action(Action::Click))
                        .then_some(node.label())
                        .flatten()
                })
                .collect();
            let expected = if selector == DROP_TARGETS[2].0 {
                &["Choose files", "Choose folder"][..]
            } else {
                &["Choose files"][..]
            };
            assert_eq!(buttons, expected);
        }
        assert_text(&mut tour, "Choose files");
        assert_text(&mut tour, "Choose folder");
        let mut expected_batches = Vec::new();
        for (index, paths, hover, result, accepted) in [
            (
                0,
                vec![text.clone()],
                "Release to drop files",
                "1 file",
                true,
            ),
            (
                1,
                vec![png.clone(), jpg.clone()],
                "Release to drop files",
                "2 files",
                true,
            ),
            (
                1,
                vec![png.clone(), text.clone()],
                "File type not accepted",
                "File type not accepted",
                false,
            ),
            (
                0,
                vec![folder.clone()],
                "Release to drop files",
                "Folders are not accepted",
                false,
            ),
            (
                2,
                vec![folder.clone(), png.clone(), text.clone()],
                "Release to drop files",
                "3 files",
                true,
            ),
        ] {
            let (_, label, choice) = DROP_TARGETS[index];
            let (id, before_group, before) = file_target(&tour, label);
            file_drop(&mut tour, choice, &paths, hover);
            assert_text(&mut tour, result);
            let (_, after_group, after) = file_target(&tour, label);
            assert_ne!(
                polite_status_in(&before, before_group).0,
                polite_status_in(&after, after_group).0
            );
            assert_eq!(
                polite_status_in(&after, after_group).1,
                if accepted { "Files accepted" } else { result }
            );
            if accepted {
                expected_batches.push((id, paths));
            }
            tour.cx
                .read(|cx| assert_eq!(cx.global::<FileDrops>().batches, expected_batches));
            assert_idle_clipboard(&tour);
        }
        assert_results(trace, "file-drop", 5);
        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|g| g.name == "file-drop")
            .collect();
        for (group, expected) in groups.iter().zip(["ok", "ok", "refused", "refused", "ok"]) {
            let lines = trace.lines_in(group);
            assert_eq!(lines.last().unwrap().fields["result"], expected);
        }
        for (selector, label, path, folder) in [
            (DROP_TARGETS[1].2, DROP_TARGETS[1].1, &jpg, false),
            (CHOOSE_FOLDER, DROP_TARGETS[2].1, &folder, true),
        ] {
            let (id, _, _) = file_target(&tour, label);
            for _ in 0..2 {
                let (_, before_group, before) = file_target(&tour, label);
                choose(&mut tour, selector, path.clone(), folder);
                assert_text(&mut tour, "1 file");
                expected_batches.push((id, vec![path.clone()]));
                tour.cx
                    .read(|cx| assert_eq!(cx.global::<FileDrops>().batches, expected_batches));
                let (_, after_group, after) = file_target(&tour, label);
                let (status_id, status) = polite_status_in(&after, after_group);
                assert_eq!(status, "Files accepted");
                assert_ne!(status_id, polite_status_in(&before, before_group).0);
            }
        }
        assert_results(trace, "file-drop", 9);
        let mut private = vec!["private-drop-fixtures-9923"];
        private
            .extend([&png, &jpg, &text, &folder].map(|p| p.file_name().unwrap().to_str().unwrap()));
        assert_private(trace, &private);
        assert_idle_clipboard(&tour);
    });
}

fn assert_location(tour: &BootedTour, list: &'static str) {
    let mut visual = tour.visual();
    let source = bounds(&mut visual, SOURCE);
    assert!(
        contains_rect(bounds(&mut visual, list), source),
        "item should be in {list}"
    );
}

fn drag_to(tour: &mut BootedTour, destination: &'static str) -> Point<Pixels> {
    let mut visual = tour.visual();
    let start = bounds(&mut visual, HANDLE).center();
    let target = bounds(&mut visual, destination).center();
    visual.simulate_mouse_move(start, None, Default::default());
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        start + point(px(8.), px(0.)),
        MouseButton::Left,
        Default::default(),
    );
    tour.redraw();
    let before = bounds(&mut visual, PREVIEW);
    visual.simulate_mouse_move(target, MouseButton::Left, Default::default());
    tour.redraw();
    let after = bounds(&mut visual, PREVIEW);
    let delta = after.origin - before.origin;
    let expected = target - (start + point(px(8.), px(0.)));
    assert!(approx(delta.x, expected.x) && approx(delta.y, expected.y));
    for selector in [LEFT, RIGHT, REFUSING] {
        if selector != REFUSING
            && !contains_rect(
                bounds(&mut visual, selector),
                bounds(&mut tour.visual(), destination),
            )
        {
            let position = bounds(&mut visual, selector).center();
            assert!(!highlighted(&mut visual, position), "{selector}");
        }
    }
    if destination == RIGHT {
        assert!(highlighted(&mut visual, target));
    }
    target
}

fn component_status(tour: &BootedTour, message: &str) -> (NodeId, String) {
    let mut visual = tour.visual();
    let tree = a11y::draw_tree(&mut visual);
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == Role::Status
                && node.live() == Some(Live::Polite)
                && node
                    .value()
                    .is_some_and(|v| v.to_lowercase().contains(message))
        })
        .unwrap_or_else(|| panic!("missing polite drag status containing {message:?}"));
    assert_eq!(node.label(), node.value());
    (*id, node.value().unwrap().to_owned())
}

fn assert_drag_ended(tour: &mut BootedTour) {
    tour.redraw();
    let mut visual = tour.visual();
    assert!(!visual.update(|_, cx| cx.has_active_drag()));
    assert!(visual.debug_bounds(PREVIEW).is_none());
    assert_idle_clipboard(tour);
}

#[test]
fn component_drag_moves_refuses_cancels_and_has_a_keyboard_alternative() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open(Some("drag"));
        assert_text(&mut tour, "Move to…");
        assert_location(&tour, LEFT);
        let mut visual = tour.visual();

        let mut refused = |tour: &mut BootedTour| {
            let target = drag_to(tour, REFUSING);
            visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
            assert_drag_ended(tour);
            assert_location(tour, LEFT);
            assert_text(tour, "refus");
            component_status(tour, "refus")
        };
        let first = refused(&mut tour);
        let repeated = refused(&mut tour);
        assert_eq!(first.1, repeated.1);
        assert_ne!(first.0, repeated.0);

        let target = drag_to(&mut tour, RIGHT);
        visual.simulate_keystrokes("escape");
        assert_drag_ended(&mut tour);
        assert_text(&mut tour, "cancel");
        visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
        tour.redraw();
        assert_location(&tour, LEFT);

        drag_to(&mut tour, RIGHT);
        let outside = point(px(1350.), px(1100.));
        visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
        visual.simulate_mouse_up(outside, MouseButton::Left, Default::default());
        assert_drag_ended(&mut tour);
        assert_location(&tour, LEFT);
        assert_text(&mut tour, "cancel");

        let target = drag_to(&mut tour, RIGHT);
        visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
        assert_drag_ended(&mut tour);
        assert_location(&tour, RIGHT);
        let pointer_status = component_status(&tour, "moved to");

        let mut keyboard = open(Some("drag"));
        focus_control(&mut keyboard, SOURCE);
        let mut visual = keyboard.visual();
        visual.simulate_keystrokes("enter");
        keyboard.redraw();
        assert_location(&keyboard, LEFT);
        visual.simulate_keystrokes("enter");
        assert_drag_ended(&mut keyboard);
        assert_location(&keyboard, RIGHT);
        assert_eq!(component_status(&keyboard, "moved to").1, pointer_status.1);
        assert!(visual.update(|window, cx| window.focused(cx).is_some()));

        assert_results(trace, "component-drag", 6);
        assert_private(trace, &[UNSET_CLIPBOARD]);
    });
}
