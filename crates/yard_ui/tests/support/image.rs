use gpui::{
    AnyElement, App, AppContext, Context, HeadlessAppContext, IntoElement, NoopTextSystem, Render,
    Window, WindowHandle, div, px, size,
};
use std::{sync::Arc, time::Duration};
use yard_ui::image::test_support::{ImageProbe, ImageSnapshot};
use yard_ui::{ImageSource, Space};

pub const PNG: &[u8] = include_bytes!("../fixtures/images/red.png");
pub const JPEG: &[u8] = include_bytes!("../fixtures/images/blue.jpg");
pub const SVG: &[u8] = include_bytes!("../fixtures/images/red.svg");
pub const SIDE_LIMIT: &[u8] = include_bytes!("../fixtures/images/side-limit.png");
pub const ENCODED_LIMIT: usize = 32 * 1024 * 1024;

pub fn bytes(data: &[u8]) -> ImageSource {
    ImageSource::Bytes(Arc::from(data))
}

type Draw = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

pub struct Page(Option<Draw>);

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        match &self.0 {
            Some(draw) => draw(window, cx),
            None => div().into_any_element(),
        }
    }
}

pub struct Fixture {
    pub cx: HeadlessAppContext,
    pub probe: ImageProbe,
    window: WindowHandle<Page>,
}

impl Fixture {
    pub fn new(body: Draw) -> Self {
        Self::with_assets(body, Arc::new(yard_ui::Assets))
    }

    pub fn with_assets(body: Draw, assets: Arc<dyn gpui::AssetSource>) -> Self {
        let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), assets);
        let probe = cx.update(|cx| {
            yard_ui::init(cx);
            ImageProbe::install(cx)
        });
        // GPUI draws once at open. Give each test time to configure its gates and scale.
        let window = cx
            .open_window(size(px(640.), px(480.)), |_, cx| cx.new(|_| Page(None)))
            .unwrap();
        let mut fixture = Self { cx, probe, window };
        fixture.replace(body);
        fixture
    }

    pub fn draw(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    pub fn settle(&mut self) {
        self.draw();
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn advance(&mut self, time: Duration) {
        self.cx.advance_clock(time);
        self.settle();
    }

    pub fn replace(&mut self, body: Draw) {
        self.cx.update(|cx| {
            self.window.entity(cx).unwrap().update(cx, |page, cx| {
                page.0 = Some(body);
                cx.notify();
            });
        });
    }

    pub fn snapshot(&self, id: &'static str) -> ImageSnapshot {
        self.probe.snapshot(id).expect("component painted")
    }

    pub fn configured_size(
        &mut self,
        width: Space,
        height: Space,
        density: &str,
        font: f32,
    ) -> gpui::Size<gpui::Pixels> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
            })
            .to_string(),
        )
        .unwrap();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, path);
                yard_ui::apply_theme_setting(cx);
                window.set_rem_size(yard_ui::ui_font_size(cx));
                size(width.px(window, cx), height.px(window, cx))
            })
            .unwrap()
    }
}
