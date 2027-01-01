//! Contract tests for long tab titles (`yard_ui::Tab` and `yard_ui::TabBar`).

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod rt_support;

use gpui::{
    Bounds, IntoElement, Modifiers, ParentElement, Pixels, Role, SharedString, Styled,
    TestAppContext, VisualTestContext, point, px, rems, size,
};
use rt_support::CodeAwareTextSystem;
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};
use yard_ui::{
    A11yPreferences, ButtonSize, IconButton, IconName, IconSize, Tab, TabBar, Tooltip,
    forced_colors::{PaletteSource, SystemColorRole},
    h_flex, set_system_a11y_preferences_for_test, set_system_forced_colors_for_test, v_flex,
};

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);
const TITLE_CAP_REMS: f32 = 12.0;

const LONG_ENGLISH: &str =
    "This is a very long English tab title that must definitely be truncated at twelve rems";
// Decomposed Vietnamese (NFD) with combining diacritical marks.
const LONG_VIETNAMESE_NFD: &str = "Ta\u{0300}i lie\u{0323}\u{0302}u kie\u{0302}\u{0309}m thu\u{031b}\u{0309} tie\u{0302}u đe\u{0302}\u{0300} ra\u{0302}\u{0301}t da\u{0300}i vo\u{031b}\u{0301}i da\u{0302}\u{0301}u to\u{0302}\u{0309} ho\u{031b}\u{0323}p";
const LONG_ONE_WORD: &str =
    "SupercalifragilisticexpialidociousAntidisestablishmentarianismHonorificabilitudinitatibus";
const LONG_CJK: &str = "这是一个非常非常非常非常非常非常非常非常非常长的中文标签页标题测试";

const LONG_TITLES: [(&str, &str, &str, &str, &str); 4] = [
    (
        "english",
        LONG_ENGLISH,
        "TAB-english",
        "ICON-english",
        "CLOSE-english",
    ),
    (
        "vietnamese",
        LONG_VIETNAMESE_NFD,
        "TAB-vietnamese",
        "ICON-vietnamese",
        "CLOSE-vietnamese",
    ),
    (
        "oneword",
        LONG_ONE_WORD,
        "TAB-oneword",
        "ICON-oneword",
        "CLOSE-oneword",
    ),
    ("cjk", LONG_CJK, "TAB-cjk", "ICON-cjk", "CLOSE-cjk"),
];

const SHORT_TINY: &str = "Hi";
const SHORT_MEDIUM: &str = "Alpha Beta";
const CUSTOM_TIP: &str = "Caller custom tooltip text";

const AQUATIC: [u32; 8] = [
    0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0xA6A6A6, 0x75E9FC,
];

struct FixedPalette([u32; 8]);

impl PaletteSource for FixedPalette {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let [r, g, b] = {
            let rgb = self.0[role as usize];
            [
                ((rgb >> 16) & 0xFF) as u8,
                ((rgb >> 8) & 0xFF) as u8,
                (rgb & 0xFF) as u8,
            ]
        };
        Ok(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarKind {
    Layout,
    Page,
    Item,
}

struct TabsFixture {
    kind: BarKind,
    entries: Vec<(SharedString, SharedString, bool)>,
    closes: Rc<Cell<usize>>,
}

impl gpui::Render for TabsFixture {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let tabs: Vec<Tab> = self
            .entries
            .iter()
            .enumerate()
            .map(|(idx, (id, label, custom_tip))| {
                let closes = self.closes.clone();
                let mut tab = Tab::new(id.clone(), label.clone())
                    .icon(IconName::Info)
                    .selected(idx == 0)
                    .on_close(move |_, _| closes.set(closes.get() + 1));
                if self.kind == BarKind::Page {
                    tab = tab
                        .caption_control()
                        .show_close_when_selected()
                        .transparent_background();
                }
                if *custom_tip {
                    tab = tab.tooltip(Tooltip::text(CUSTOM_TIP));
                }
                tab
            })
            .collect();
        let mut bar = TabBar::new("title-test-bar").tabs(tabs);
        if self.kind == BarKind::Page {
            bar = bar.transparent_background();
        }
        if self.kind == BarKind::Item {
            bar = bar.end_child(
                IconButton::new("new-item", IconName::Plus)
                    .size(ButtonSize::None)
                    .icon_size(IconSize::Small),
            );
        }
        // A distinct font run keeps the label and the floating tooltip from
        // sharing one cached layout for the same uncut text.
        v_flex()
            .size_full()
            .child(h_flex().w_full().font_family("Lilex").child(bar))
    }
}

fn open_fixture(
    cx: &mut TestAppContext,
    kind: BarKind,
    entries: Vec<(SharedString, SharedString, bool)>,
    rem_size: Pixels,
    forced_colors: bool,
) -> (VisualTestContext, CodeAwareTextSystem, Rc<Cell<usize>>) {
    let text_system = CodeAwareTextSystem::default();
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(text_system.clone()),
    );
    app.update(|cx| {
        yard_ui::init(cx);
        if forced_colors {
            set_system_forced_colors_for_test(cx, FixedPalette(AQUATIC));
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: Some(true),
                    reduce_motion: Some(true),
                    ..Default::default()
                },
            );
        }
    });
    let closes = Rc::new(Cell::new(0));
    let closes_in_view = closes.clone();
    let window = app.open_window(size(px(2400.), px(400.)), move |window, _| {
        window.set_rem_size(rem_size);
        window.activate_window();
        TabsFixture {
            kind,
            entries,
            closes: closes_in_view,
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    draw(&mut visual);
    (visual, text_system, closes)
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

fn measured_draw(visual: &mut VisualTestContext, text_system: &CodeAwareTextSystem) {
    // The recorder sees platform shaping, so invalidate GPUI's previous-frame layouts too.
    text_system.shaped_lines.lock().unwrap().clear();
    visual.update(|_, cx| cx.text_system().add_fonts(vec![]).unwrap());
    draw(visual);
}

fn shaped_count(text_system: &CodeAwareTextSystem, needle: &str) -> usize {
    text_system
        .shaped_lines
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.as_str() == needle)
        .count()
}

fn a11y_nodes(
    visual: &mut VisualTestContext,
) -> Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)> {
    visual.update(yard_ui::debug_enable_production_a11y);
    draw(visual);
    visual
        .update(yard_ui::debug_take_production_a11y_updates)
        .pop()
        .expect("production AccessKit frame")
        .nodes
}

fn check_bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"))
}

fn assert_tab_titles_contract(
    cx: &mut TestAppContext,
    kind: BarKind,
    rem_size: Pixels,
    forced_colors: bool,
) {
    let mut entries: Vec<(SharedString, SharedString, bool)> = vec![
        ("empty".into(), "".into(), false),
        ("tiny".into(), SHORT_TINY.into(), false),
        ("medium".into(), SHORT_MEDIUM.into(), false),
        ("custom".into(), LONG_ENGLISH.into(), true),
    ];
    for (id, title, _, _, _) in LONG_TITLES {
        entries.push((id.into(), title.into(), false));
    }

    let (mut visual, text_system, closes) =
        open_fixture(cx, kind, entries, rem_size, forced_colors);
    let max_title_width = rems(TITLE_CAP_REMS).to_pixels(rem_size);

    let empty_tab = check_bounds(&mut visual, "TAB-empty");
    let tiny_tab = check_bounds(&mut visual, "TAB-tiny");
    let medium_tab = check_bounds(&mut visual, "TAB-medium");

    // Short titles keep their natural width instead of stretching to the cap.
    assert!(
        tiny_tab.size.width > empty_tab.size.width,
        "short title must be wider than empty tab: {tiny_tab:?} vs {empty_tab:?}"
    );
    assert!(
        medium_tab.size.width > tiny_tab.size.width,
        "longer short title must be wider than shorter one: {medium_tab:?} vs {tiny_tab:?}"
    );
    assert!(
        medium_tab.size.width < empty_tab.size.width + max_title_width,
        "short title must keep its natural width below the 12rem cap: {medium_tab:?} vs max {}",
        empty_tab.size.width + max_title_width
    );

    let tiny_icon = check_bounds(&mut visual, "ICON-tiny");
    let tiny_close = check_bounds(&mut visual, "CLOSE-tiny");

    let max_tab_width = empty_tab.size.width + max_title_width + px(1.);
    for (id, title, tab_sel, icon_sel, close_sel) in LONG_TITLES {
        let tab = check_bounds(&mut visual, tab_sel);
        let icon = check_bounds(&mut visual, icon_sel);
        let close = check_bounds(&mut visual, close_sel);

        assert!(
            tab.size.width <= max_tab_width,
            "tab {id} ({title}) exceeded 12rem title cap: tab={:?}, empty={:?}, cap={:?}, rem={:?}, forced={forced_colors}",
            tab.size.width,
            empty_tab.size.width,
            max_title_width,
            rem_size,
        );
        assert!(
            tab.size.width > medium_tab.size.width,
            "long tab {id} should be wider than short tab: {tab:?} vs {medium_tab:?}"
        );
        assert_eq!(
            icon.size, tiny_icon.size,
            "icon size must stay unchanged on long tab {id}"
        );
        assert_eq!(
            close.size, tiny_close.size,
            "close button size must stay unchanged on long tab {id}"
        );
        assert!(
            tab.contains(&icon.center()) && icon.left() >= tab.left(),
            "icon must stay inside long tab {id}: icon={icon:?} tab={tab:?}"
        );
        assert!(
            tab.contains(&close.center()) && close.right() <= tab.right(),
            "close button must stay inside long tab {id}: close={close:?} tab={tab:?}"
        );
    }

    // Shaped output must contain at least one end-truncated line with an ellipsis.
    measured_draw(&mut visual, &text_system);
    let truncated_lines: Vec<String> = text_system
        .shaped_lines
        .lock()
        .unwrap()
        .iter()
        .filter(|line| line.ends_with('…'))
        .cloned()
        .collect();
    for (id, title, _, _, _) in LONG_TITLES {
        assert!(
            truncated_lines.iter().any(|line| {
                let prefix = line.strip_suffix('…').unwrap();
                !prefix.is_empty() && title.starts_with(prefix)
            }),
            "long tab {id} must truncate at its end with an ellipsis; saw {truncated_lines:?}"
        );
    }

    // Baseline shaping counts while pointer rests away from every tab.
    let corner = point(px(1580.), px(380.));
    visual.simulate_mouse_move(corner, None, Modifiers::default());
    draw(&mut visual);
    measured_draw(&mut visual, &text_system);
    let baseline_english = shaped_count(&text_system, LONG_ENGLISH);
    let baseline_vietnamese = shaped_count(&text_system, LONG_VIETNAMESE_NFD);
    let baseline_one_word = shaped_count(&text_system, LONG_ONE_WORD);
    let baseline_cjk = shaped_count(&text_system, LONG_CJK);
    let baseline_tiny = shaped_count(&text_system, SHORT_TINY);
    let baseline_custom = shaped_count(&text_system, CUSTOM_TIP);

    // Hovering each cut tab shows a tooltip with the full uncut title.
    for (id, title, tab_sel, baseline) in [
        ("english", LONG_ENGLISH, "TAB-english", baseline_english),
        (
            "vietnamese",
            LONG_VIETNAMESE_NFD,
            "TAB-vietnamese",
            baseline_vietnamese,
        ),
        ("oneword", LONG_ONE_WORD, "TAB-oneword", baseline_one_word),
        ("cjk", LONG_CJK, "TAB-cjk", baseline_cjk),
    ] {
        let center = check_bounds(&mut visual, tab_sel).center();
        visual.simulate_mouse_move(center, None, Modifiers::default());
        draw(&mut visual);
        visual.executor().advance_clock(TOOLTIP_DELAY);
        visual.run_until_parked();
        measured_draw(&mut visual, &text_system);
        assert!(
            visual.debug_bounds("yard-tab-title-tooltip").is_some()
                && shaped_count(&text_system, title) > baseline,
            "hovering cut tab {id} must show tooltip with whole title {title:?} (forced={forced_colors}, rem={rem_size:?})"
        );
    }

    // Hovering a short tab that fits shows no tooltip.
    let tiny_center = check_bounds(&mut visual, "TAB-tiny").center();
    visual.simulate_mouse_move(tiny_center, None, Modifiers::default());
    draw(&mut visual);
    visual.executor().advance_clock(TOOLTIP_DELAY);
    visual.run_until_parked();
    measured_draw(&mut visual, &text_system);
    assert!(visual.debug_bounds("yard-tab-title-tooltip").is_none());
    assert_eq!(
        shaped_count(&text_system, SHORT_TINY),
        baseline_tiny,
        "hovering a title that fits must not show a tooltip"
    );

    // A caller-supplied tooltip is kept instead of replacing it with the title.
    let custom_center = check_bounds(&mut visual, "TAB-custom").center();
    visual.simulate_mouse_move(custom_center, None, Modifiers::default());
    draw(&mut visual);
    visual.executor().advance_clock(TOOLTIP_DELAY);
    visual.run_until_parked();
    measured_draw(&mut visual, &text_system);
    assert!(visual.debug_bounds("yard-tab-title-tooltip").is_none());
    assert!(
        shaped_count(&text_system, CUSTOM_TIP) > baseline_custom,
        "caller-supplied tooltip must still be shown on a cut tab"
    );
    assert_eq!(
        shaped_count(&text_system, LONG_ENGLISH),
        baseline_english,
        "caller-supplied tooltip must not be replaced by the auto title tooltip"
    );

    // Accessible names of both tab and close button hold the whole uncut title.
    let nodes = a11y_nodes(&mut visual);
    for (id, title, _, _, _) in LONG_TITLES {
        assert!(
            nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Tab && node.label() == Some(title)),
            "tab {id} accessible name must hold the whole title {title:?}"
        );
        let expected_close = format!("Close {title}");
        assert!(
            nodes.iter().any(|(_, node)| node.role() == Role::Button
                && node.label() == Some(expected_close.as_str())),
            "close button for tab {id} accessible name must hold the whole title {title:?}"
        );
    }

    // Close button on a cut tab still closes it when clicked.
    let long_center = check_bounds(&mut visual, "TAB-english").center();
    visual.simulate_mouse_move(long_center, None, Modifiers::default());
    draw(&mut visual);
    let close_center = check_bounds(&mut visual, "CLOSE-english").center();
    visual.simulate_click(close_center, Modifiers::default());
    assert_eq!(
        closes.get(),
        1,
        "clicking close button on a cut tab must fire on_close once"
    );
}

#[gpui::test]
fn layout_tab_titles_cap_at_twelve_rems_with_tooltip_and_full_a11y(cx: &mut TestAppContext) {
    assert_tab_titles_contract(cx, BarKind::Layout, px(16.), false);
}

#[gpui::test]
fn page_tab_titles_cap_at_twelve_rems_with_tooltip_and_full_a11y(cx: &mut TestAppContext) {
    assert_tab_titles_contract(cx, BarKind::Page, px(16.), false);
}

#[gpui::test]
fn item_tab_titles_cap_at_twelve_rems_with_tooltip_and_full_a11y(cx: &mut TestAppContext) {
    assert_tab_titles_contract(cx, BarKind::Item, px(16.), false);
}

#[gpui::test]
fn long_tab_titles_keep_contract_under_forced_colors(cx: &mut TestAppContext) {
    assert_tab_titles_contract(cx, BarKind::Layout, px(16.), true);
}

#[gpui::test]
fn long_tab_titles_scale_cap_with_larger_ui_font(cx: &mut TestAppContext) {
    assert_tab_titles_contract(cx, BarKind::Layout, px(24.), false);
}
