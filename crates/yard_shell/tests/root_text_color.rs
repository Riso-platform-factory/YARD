//! YARD#166 item 3: text with no color of its own is drawn in the theme's
//! `text` color (docs/src/building/colors-and-themes.md). The forced-colors
//! guard is in `app/yard/tests/root_text_color_forced.rs`.

use gpui::{
    AppContext as _, Hsla, IntoElement, ParentElement as _, Styled as _, TestAppContext,
    VisualTestContext, div,
};
use std::{cell::RefCell, collections::BTreeMap, fs, path::PathBuf, rc::Rc};
use yard_shell::{Extension, Page, SideBar, View};

/// The inherited text color each probe was last painted with.
type Seen = Rc<RefCell<BTreeMap<&'static str, Hsla>>>;

struct Probe {
    name: &'static str,
    seen: Seen,
}

impl gpui::Render for Probe {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let name = self.name;
        let seen = self.seen.clone();
        div().size_full().child(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    seen.borrow_mut().insert(name, window.text_style().color);
                },
            )
            .size_full(),
        )
    }
}

struct Shell {
    _temp: tempfile::TempDir,
    host: Extension,
    visual: VisualTestContext,
    seen: Seen,
}

// The shell with a probe as its root, one in the left side bar, and one as a
// page that is not open yet.
fn shell(cx: &mut TestAppContext, mode: &str) -> Shell {
    let temp = tempfile::tempdir().unwrap();
    let settings: PathBuf = temp.path().join("settings.json");
    fs::write(&settings, format!(r#"{{"theme": {{"mode": "{mode}"}}}}"#)).unwrap();
    let seen = Seen::default();
    let probe = |name: &'static str, seen: Seen| {
        move |cx: &mut gpui::App| gpui::AnyView::from(cx.new(|_| Probe { name, seen }))
    };
    let host = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings);
        yard_ui::init(cx);
        yard_ui::apply_theme_setting(cx);
        let host = Extension::new(cx, "probe").unwrap();
        let root = seen.clone();
        host.register(cx, "probe.root", &[], move |_, _, _, cx| {
            probe("root", root.clone())(cx)
        });
        host.place_root(cx, "root", "probe.root");
        let side = seen.clone();
        host.register_view(
            cx,
            View::new("probe.side").at(SideBar::Left),
            move |_, cx| probe("side", side.clone())(cx),
        );
        host.show_view_at_first(cx, "probe.side");
        let page = seen.clone();
        host.register_page(cx, Page::new("probe.page"), move |_, cx| {
            probe("page", page.clone())(cx)
        });
        host
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.run_until_parked();
    Shell {
        _temp: temp,
        host,
        visual: VisualTestContext::from_window(window.into(), cx),
        seen,
    }
}

impl Shell {
    fn redraw(&mut self) {
        self.visual.update(|window, _| window.refresh());
        self.visual.run_until_parked();
    }

    fn open_page(&mut self) {
        let host = self.host.clone();
        self.visual
            .update(|window, cx| host.open_page(window, cx, "probe.page"));
        self.redraw();
    }

    fn theme_text(&mut self) -> Hsla {
        self.visual.update(|_, cx| yard_ui::palette(cx).text)
    }

    // The colors of the probes drawn since the last call.
    fn drawn(&mut self) -> BTreeMap<&'static str, Hsla> {
        self.seen.borrow_mut().clear();
        self.redraw();
        self.seen.borrow().clone()
    }

    // The root and the side bar, then the page and the side bar.
    fn assert_text(&mut self, expected: Hsla) {
        assert_eq!(
            self.drawn(),
            BTreeMap::from([("root", expected), ("side", expected)]),
        );
        self.open_page();
        assert_eq!(
            self.drawn(),
            BTreeMap::from([("page", expected), ("side", expected)]),
        );
    }
}

#[gpui::test]
fn plain_text_in_the_shell_uses_the_dark_themes_text_color(cx: &mut TestAppContext) {
    let mut shell = shell(cx, "dark");
    let text = shell.theme_text();
    assert_ne!(text, gpui::black());
    shell.assert_text(text);
}

#[gpui::test]
fn plain_text_in_the_shell_uses_the_light_themes_text_color(cx: &mut TestAppContext) {
    let mut shell = shell(cx, "light");
    let text = shell.theme_text();
    assert_ne!(text, gpui::black());
    shell.assert_text(text);
}

#[gpui::test]
fn the_default_text_color_follows_a_theme_change(cx: &mut TestAppContext) {
    let mut shell = shell(cx, "dark");
    let dark = shell.theme_text();
    shell
        .visual
        .update(|_, cx| yard_ui::choose_theme(cx, "One Light"));
    shell.visual.run_until_parked();
    let light = shell.theme_text();
    assert_ne!(dark, light);
    shell.assert_text(light);
}
