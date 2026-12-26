//! YARD#141: an enum with a `///` comment on a variant is edited in the app.
//! schemars writes such an enum as `oneOf` with one `const` branch per
//! commented variant (and one `enum` branch for the others), not as an `enum`
//! list. `docs/src/development/settings-ui.md`, the field table and "More
//! rules": such a `oneOf` is a dropdown of every branch's values in order, the
//! chosen value's `description` is a muted line under the field's help, and an
//! `anyOf` (or `oneOf`) of one schema and `null` is read as that schema.

use gpui::{AppContext, Pixels, TestAppContext, VisualTestContext};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings_editor::{FieldKind, field_kind};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use yard_settings::Settings;
use yard_shell::Extension;

const WRAP_HELP: &str = "How long lines are wrapped.";
const WRAP_NONE: &str = "Never wrap lines.";
const WRAP_WINDOW: &str = "Wrap at the window's edge.";
const WRAP_RULER: &str = "Wrap at the ruler.";
const DENSITY_HELP: &str = "Spacing of rows.";
const DENSITY_REGULAR: &str = "The usual spacing.";
const DENSITY_TOUCH: &str = "Extra room for touch.";
const PREVIEW_HELP: &str = "A wrap for previews.";
const UNSUPPORTED: &str = "This value has an unsupported shape the editor cannot show. A developer can edit it in settings.json.";

/// Every variant has a doc comment: a `oneOf` of `const` branches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Wrap {
    /// Never wrap lines.
    #[default]
    None,
    /// Wrap at the window's edge.
    Window,
    /// Wrap at the ruler.
    Ruler,
}

/// Some variants have a doc comment: a `oneOf` of one `enum` branch (the
/// variants without one) and a `const` branch per commented variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Density {
    Compact,
    /// The usual spacing.
    #[default]
    Regular,
    Roomy,
    /// Extra room for touch.
    Touch,
}

/// A variant with data: a `oneOf` with an object branch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Rule {
    /// Everything.
    #[default]
    All,
    /// At most this many.
    Limit(u32),
}

/// No doc comment on any variant: a plain `enum` list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Name,
    Date,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Wrapping {
    /// How long lines are wrapped.
    wrap: Wrap,
    /// Kept as saved.
    keep: bool,
}
impl Settings for Wrapping {
    const KEY: &'static str = "wrapping";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Spacing {
    /// Spacing of rows.
    density: Density,
}
impl Settings for Spacing {
    const KEY: &'static str = "spacing";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Previews {
    /// A wrap for previews.
    wrap: Option<Wrap>,
}
impl Settings for Previews {
    const KEY: &'static str = "previews";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Rules {
    /// Which items are shown.
    rule: Rule,
}
impl Settings for Rules {
    const KEY: &'static str = "rules";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sorting {
    /// Sort order.
    order: Order,
    /// An order for previews.
    preview_order: Option<Order>,
}
impl Settings for Sorting {
    const KEY: &'static str = "sorting";
}

/// The schema as `yard_settings` describes a section: every subschema inline.
fn inlined<T: JsonSchema>() -> Value {
    let mut settings = schemars::generate::SchemaSettings::draft07();
    settings.inline_subschemas = true;
    serde_json::to_value(settings.into_generator().into_root_schema_for::<T>()).unwrap()
}

/// The schema with `#/definitions/…` and `$ref`s.
fn with_definitions<T: JsonSchema>() -> Value {
    let settings = schemars::generate::SchemaSettings::draft07();
    serde_json::to_value(settings.into_generator().into_root_schema_for::<T>()).unwrap()
}

fn choice(values: &[&str]) -> FieldKind {
    FieldKind::Choice(values.iter().map(|value| value.to_string()).collect())
}

fn kind_of(schema: &Value, field: &str) -> FieldKind {
    field_kind(schema, &schema["properties"][field])
}

/// The kind of a property schema that stands alone, with no definitions.
fn kind(property: Value) -> FieldKind {
    field_kind(&json!({}), &property)
}

// ---------------------------------------------------------------------------
// The schema shapes, through `field_kind`.
// ---------------------------------------------------------------------------

// Fails before the fix: `oneOf` is not read, so the field is `FileOnly`.
#[test]
fn a_one_of_of_string_consts_is_a_choice_of_every_value_in_order() {
    // What schemars writes: guards the shape this test is about.
    let schema = inlined::<Wrapping>();
    assert_eq!(
        schema["properties"]["wrap"]["oneOf"],
        json!([
            {"description": WRAP_NONE, "type": "string", "const": "none"},
            {"description": WRAP_WINDOW, "type": "string", "const": "window"},
            {"description": WRAP_RULER, "type": "string", "const": "ruler"},
        ])
    );
    assert_eq!(
        kind_of(&schema, "wrap"),
        choice(&["none", "window", "ruler"])
    );
    // The same enum behind a `$ref` in a single-item `allOf`.
    let referenced = with_definitions::<Wrapping>();
    assert!(referenced["definitions"]["Wrap"]["oneOf"].is_array());
    assert_eq!(
        kind_of(&referenced, "wrap"),
        choice(&["none", "window", "ruler"])
    );
    // The order is the schema's, not alphabetical.
    assert_eq!(
        kind(json!({"oneOf": [
            {"type": "string", "const": "zulu"},
            {"type": "string", "const": "alpha"},
            {"type": "string", "const": "mike"},
        ]})),
        choice(&["zulu", "alpha", "mike"])
    );
}

// Fails before the fix: `oneOf` is not read, so the field is `FileOnly`.
#[test]
fn a_one_of_of_const_and_enum_branches_is_one_choice_of_every_value_in_order() {
    // What schemars writes: the variants without a comment share one `enum`
    // branch, which comes first.
    let schema = inlined::<Spacing>();
    assert_eq!(
        schema["properties"]["density"]["oneOf"],
        json!([
            {"type": "string", "enum": ["compact", "roomy"]},
            {"description": DENSITY_REGULAR, "type": "string", "const": "regular"},
            {"description": DENSITY_TOUCH, "type": "string", "const": "touch"},
        ])
    );
    let merged = choice(&["compact", "roomy", "regular", "touch"]);
    assert_eq!(kind_of(&schema, "density"), merged);
    assert_eq!(kind_of(&with_definitions::<Spacing>(), "density"), merged);
    // Branches of both kinds, in any mix, keep the schema's order.
    assert_eq!(
        kind(json!({"oneOf": [
            {"type": "string", "const": "a"},
            {"type": "string", "enum": ["b", "c"]},
            {"description": "D.", "type": "string", "const": "d"},
            {"type": "string", "enum": ["e"]},
        ]})),
        choice(&["a", "b", "c", "d", "e"])
    );
}

// Fails before the fix: the `anyOf` is unwrapped to the enum, whose `oneOf` is
// then not read; and a `oneOf` of one schema and `null` is not read at all.
#[test]
fn an_optional_enum_is_read_as_the_enum_and_never_offers_null() {
    let wrap = choice(&["none", "window", "ruler"]);
    // What schemars writes for `Option<Wrap>`: `anyOf` of the enum and `null`.
    let schema = inlined::<Previews>();
    assert_eq!(
        schema["properties"]["wrap"]["anyOf"][1],
        json!({"type": "null"})
    );
    assert!(schema["properties"]["wrap"]["anyOf"][0]["oneOf"].is_array());
    assert_eq!(kind_of(&schema, "wrap"), wrap);
    assert_eq!(kind_of(&with_definitions::<Previews>(), "wrap"), wrap);

    let consts = json!({"oneOf": [
        {"description": WRAP_NONE, "type": "string", "const": "none"},
        {"description": WRAP_WINDOW, "type": "string", "const": "window"},
        {"description": WRAP_RULER, "type": "string", "const": "ruler"},
    ]});
    let plain = json!({"type": "string", "enum": ["name", "date"]});
    let no_value = json!({"type": "null"});
    // `null` first or last, under `anyOf` or `oneOf`.
    for union in ["anyOf", "oneOf"] {
        let of = |first: &Value, second: &Value| {
            let mut schema = serde_json::Map::new();
            schema.insert(union.into(), json!([first, second]));
            kind(Value::Object(schema))
        };
        assert_eq!(
            of(&consts, &no_value),
            wrap,
            "{union} of a oneOf enum and null"
        );
        assert_eq!(
            of(&no_value, &consts),
            wrap,
            "{union} of null and a oneOf enum"
        );
        assert_eq!(
            of(&plain, &no_value),
            choice(&["name", "date"]),
            "{union} of a plain enum and null"
        );
        assert_eq!(
            of(&no_value, &plain),
            choice(&["name", "date"]),
            "{union} of null and a plain enum"
        );
    }
}

// Passes before the fix and must keep passing: a `oneOf` with a branch that is
// not a string `const` or a string `enum` is still an unsupported shape.
#[test]
fn a_one_of_with_a_non_string_branch_is_still_file_only() {
    // What schemars writes for an enum with a data variant: an object branch.
    let schema = inlined::<Rules>();
    assert_eq!(
        schema["properties"]["rule"]["oneOf"][1]["type"],
        json!("object")
    );
    assert_eq!(kind_of(&schema, "rule"), FieldKind::FileOnly);
    assert_eq!(
        kind_of(&with_definitions::<Rules>(), "rule"),
        FieldKind::FileOnly
    );
    let string = json!({"type": "string", "const": "all"});
    for (what, branch) in [
        ("a number const", json!({"type": "integer", "const": 1})),
        ("a number enum", json!({"type": "integer", "enum": [1, 2]})),
        ("a boolean const", json!({"type": "boolean", "const": true})),
        ("any string", json!({"type": "string"})),
        ("any number", json!({"type": "number"})),
        (
            "an object",
            json!({"type": "object", "properties": {"limit": {"type": "integer"}}}),
        ),
        (
            "an array",
            json!({"type": "array", "items": {"type": "string"}}),
        ),
        (
            "an enum with a number in it",
            json!({"type": "string", "enum": ["some", 2]}),
        ),
    ] {
        assert_eq!(
            kind(json!({"oneOf": [string.clone(), branch.clone()]})),
            FieldKind::FileOnly,
            "a oneOf with {what} after a string const"
        );
        assert_eq!(
            kind(json!({"oneOf": [branch, string.clone()]})),
            FieldKind::FileOnly,
            "a oneOf with {what} before a string const"
        );
    }
    // Under an `Option` too.
    assert_eq!(
        kind(json!({"anyOf": [
            {"oneOf": [string, {"type": "integer", "const": 1}]},
            {"type": "null"},
        ]})),
        FieldKind::FileOnly
    );
}

// Passes before the fix and must keep passing: the plain `enum` list.
#[test]
fn a_plain_enum_is_the_same_choice_as_before() {
    let schema = inlined::<Sorting>();
    assert_eq!(
        schema["properties"]["order"]["enum"],
        json!(["name", "date"])
    );
    assert!(schema["properties"]["order"].get("oneOf").is_none());
    for schema in [schema, with_definitions::<Sorting>()] {
        assert_eq!(kind_of(&schema, "order"), choice(&["name", "date"]));
        assert_eq!(kind_of(&schema, "preview_order"), choice(&["name", "date"]));
    }
}

// ---------------------------------------------------------------------------
// The editor.
// ---------------------------------------------------------------------------

/// A line the editor shaped, with its font size.
type ShapedLine = (String, Pixels);
type ShapedLines = Arc<Mutex<Vec<ShapedLine>>>;

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: ShapedLines,
}

impl gpui::PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<std::borrow::Cow<'static, [u8]>>) -> gpui::Result<()> {
        gpui::NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        gpui::NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &gpui::Font) -> gpui::Result<gpui::FontId> {
        gpui::NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: gpui::FontId) -> gpui::FontMetrics {
        gpui::NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Bounds<f32>> {
        gpui::NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(
        &self,
        font_id: gpui::FontId,
        glyph_id: gpui::GlyphId,
    ) -> gpui::Result<gpui::Size<f32>> {
        gpui::NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: gpui::FontId, ch: char) -> Option<gpui::GlyphId> {
        gpui::NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(
        &self,
        params: &gpui::RenderGlyphParams,
    ) -> gpui::Result<gpui::Bounds<gpui::DevicePixels>> {
        gpui::NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &gpui::RenderGlyphParams,
        raster_bounds: gpui::Bounds<gpui::DevicePixels>,
    ) -> gpui::Result<(gpui::Size<gpui::DevicePixels>, Vec<u8>)> {
        gpui::NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(
        &self,
        text: &str,
        font_size: Pixels,
        runs: &[gpui::FontRun],
    ) -> gpui::LineLayout {
        self.lines
            .lock()
            .unwrap()
            .push((text.to_owned(), font_size));
        gpui::NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(
        &self,
        font_id: gpui::FontId,
        font_size: Pixels,
    ) -> gpui::TextRenderingMode {
        gpui::NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

struct EmptyCard;

impl gpui::Render for EmptyCard {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::Styled;
        gpui::div().size_full()
    }
}

/// The lines of one drawn frame, in the order they were shaped.
struct Frame(Vec<ShapedLine>);

impl Frame {
    fn has(&self, text: &str) -> bool {
        self.0.iter().any(|(line, _)| line == text)
    }

    fn position(&self, text: &str) -> usize {
        self.0
            .iter()
            .position(|(line, _)| line == text)
            .unwrap_or_else(|| panic!("{text:?} is not drawn as a line of its own in {self:?}"))
    }

    fn size(&self, text: &str) -> Pixels {
        self.0[self.position(text)].1
    }

    /// `description` is a line of its own, right under the field's `help` and
    /// in the help's caption size (a caption is the small muted line).
    fn assert_description_under_help(&self, help: &str, description: &str) {
        assert!(
            self.position(help) < self.position(description),
            "{description:?} is not drawn under the help {help:?}: {self:?}"
        );
        assert_eq!(
            self.size(description),
            self.size(help),
            "{description:?} is not drawn at the help's caption size: {self:?}"
        );
        // It is not the field's help with more text on the same line.
        assert!(
            !self
                .0
                .iter()
                .any(|(line, _)| line.contains(help) && line.contains(description)),
            "{description:?} is joined to the help: {self:?}"
        );
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|(line, _)| line))
            .finish()
    }
}

struct Editor {
    app: TestAppContext,
    visual: VisualTestContext,
    window: gpui::WindowHandle<yard_shell::Shell>,
    text: RecordingTextSystem,
    path: PathBuf,
}

impl Editor {
    /// Opens the Settings page on the section `section`, with `saved` as the
    /// content of `settings.json`.
    fn open(cx: &mut TestAppContext, saved: &str, section: &'static str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "settings-enum-variant-docs-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, saved).unwrap();
        let text = RecordingTextSystem::default();
        let app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(text.clone()),
        );
        app.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_ui::bind_text_input_keys(cx);
            let editor = Extension::new(cx, "settings_editor").unwrap();
            settings_editor::init(cx, &editor);
            let wrapping = Extension::new(cx, "wrapping").unwrap();
            wrapping.register_editable_settings::<Wrapping>(cx);
            Extension::new(cx, "spacing")
                .unwrap()
                .register_editable_settings::<Spacing>(cx);
            Extension::new(cx, "previews")
                .unwrap()
                .register_editable_settings::<Previews>(cx);
            Extension::new(cx, "rules")
                .unwrap()
                .register_editable_settings::<Rules>(cx);
            Extension::new(cx, "sorting")
                .unwrap()
                .register_editable_settings::<Sorting>(cx);
            wrapping.register(cx, "wrapping.card", &[], |_, _, _, cx| {
                cx.new(|_| EmptyCard).into()
            });
            wrapping.place_root(cx, "root", "wrapping.card");
        });
        let window = {
            let __yard_open = app
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            app.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            app.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        app.simulate_window_resize(window.into(), gpui::size(gpui::px(1000.), gpui::px(800.)));
        let visual = VisualTestContext::from_window(window.into(), &app);
        let mut editor = Self {
            app,
            visual,
            window,
            text,
            path,
        };
        editor.draw();
        editor.visual.dispatch_action(settings_editor::Open);
        editor.draw();
        editor.click(Box::leak(
            format!("settings-nav:app:{section}").into_boxed_str(),
        ));
        editor
    }

    fn draw(&mut self) {
        for _ in 0..3 {
            gpui::AnyWindowHandle::from(self.window)
                .update(&mut self.app, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
            self.app.run_until_parked();
        }
    }

    fn is_drawn(&mut self, selector: &'static str) -> bool {
        self.visual.debug_bounds(selector).is_some()
    }

    fn click(&mut self, selector: &'static str) {
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is not drawn"));
        self.visual
            .simulate_click(bounds.center(), gpui::Modifiers::default());
        self.draw();
    }

    /// Opens the dropdown of `field` and checks that its menu holds exactly
    /// `items`, from top to bottom, and none of `absent`.
    fn open_menu(&mut self, field: &'static str, items: &[&'static str], absent: &[&'static str]) {
        assert!(self.is_drawn(field), "{field} is not drawn");
        self.click(field);
        let tops: Vec<Pixels> = items
            .iter()
            .map(|item| {
                self.visual
                    .debug_bounds(item)
                    .unwrap_or_else(|| panic!("{field} does not offer {item}"))
                    .top()
            })
            .collect();
        assert!(
            tops.windows(2).all(|pair| pair[0] < pair[1]),
            "the items of {field} are not in the order {items:?}: {tops:?}"
        );
        for item in absent {
            assert!(!self.is_drawn(item), "{field} offers {item}");
        }
    }

    /// Opens the dropdown of `field` and chooses `item`.
    fn choose(&mut self, field: &'static str, item: &'static str) {
        self.click(field);
        self.click(item);
    }

    /// Draws again with nothing cached, so the frame holds every line that
    /// is drawn now and no line that is gone.
    fn frame(&mut self) -> Frame {
        self.text.lines.lock().unwrap().clear();
        self.app
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.draw();
        Frame(self.text.lines.lock().unwrap().clone())
    }

    fn saved(&self) -> Value {
        serde_json::from_slice(&fs::read(&self.path).unwrap()).unwrap()
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.path.parent().unwrap());
    }
}

// Fails before the fix: the field shows "unsupported shape" and a button to
// edit the file, with no dropdown.
#[gpui::test]
fn an_enum_with_a_comment_on_every_variant_is_a_dropdown_with_the_chosen_values_description(
    cx: &mut TestAppContext,
) {
    let mut editor = Editor::open(cx, r#"{"wrapping": {"keep": true}}"#, "wrapping");
    let frame = editor.frame();
    assert!(
        !frame.has(UNSUPPORTED),
        "wrapping.wrap is shown as an unsupported shape: {frame:?}"
    );
    // The description of the value in use (the default) is under the help;
    // the other values' descriptions are not drawn.
    frame.assert_description_under_help(WRAP_HELP, WRAP_NONE);
    assert!(
        frame.position(WRAP_NONE) < frame.position("Keep"),
        "{frame:?}"
    );
    assert!(
        !frame.has(WRAP_WINDOW) && !frame.has(WRAP_RULER),
        "{frame:?}"
    );

    // One dropdown with every value, in the enum's order.
    editor.open_menu(
        "field:wrapping.wrap",
        &["MENU_ITEM-none", "MENU_ITEM-window", "MENU_ITEM-ruler"],
        &["MENU_ITEM-Use default"],
    );
    // Choosing a value writes it.
    editor.click("MENU_ITEM-ruler");
    assert_eq!(
        editor.saved(),
        json!({"wrapping": {"keep": true, "wrap": "ruler"}})
    );
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Wrapping>(cx).wrap, Wrap::Ruler);
    });
    assert!(editor.is_drawn("reset:wrapping.wrap"));
    // The line under the help is now the chosen value's description.
    let frame = editor.frame();
    frame.assert_description_under_help(WRAP_HELP, WRAP_RULER);
    assert!(
        !frame.has(WRAP_NONE) && !frame.has(WRAP_WINDOW),
        "{frame:?}"
    );

    editor.choose("field:wrapping.wrap", "MENU_ITEM-window");
    assert_eq!(
        editor.saved(),
        json!({"wrapping": {"keep": true, "wrap": "window"}})
    );
    let frame = editor.frame();
    frame.assert_description_under_help(WRAP_HELP, WRAP_WINDOW);
    assert!(!frame.has(WRAP_NONE) && !frame.has(WRAP_RULER), "{frame:?}");

    // A reset shows the default's description again.
    editor.click("reset:wrapping.wrap");
    assert_eq!(editor.saved(), json!({"wrapping": {"keep": true}}));
    let frame = editor.frame();
    frame.assert_description_under_help(WRAP_HELP, WRAP_NONE);
    assert!(
        !frame.has(WRAP_WINDOW) && !frame.has(WRAP_RULER),
        "{frame:?}"
    );
}

// Fails before the fix: the field shows "unsupported shape", with no dropdown.
#[gpui::test]
fn an_enum_with_a_comment_on_some_variants_is_one_dropdown_of_every_value(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, "{}", "spacing");
    let frame = editor.frame();
    assert!(
        !frame.has(UNSUPPORTED),
        "spacing.density is shown as an unsupported shape: {frame:?}"
    );
    // The default, `regular`, has a comment.
    frame.assert_description_under_help(DENSITY_HELP, DENSITY_REGULAR);
    assert!(!frame.has(DENSITY_TOUCH), "{frame:?}");

    // One dropdown: the `enum` branch's values, then each `const`, as the
    // schema lists them.
    editor.open_menu(
        "field:spacing.density",
        &[
            "MENU_ITEM-compact",
            "MENU_ITEM-roomy",
            "MENU_ITEM-regular",
            "MENU_ITEM-touch",
        ],
        &["MENU_ITEM-Use default"],
    );
    editor.click("MENU_ITEM-touch");
    assert_eq!(editor.saved(), json!({"spacing": {"density": "touch"}}));
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Spacing>(cx).density, Density::Touch);
    });
    let frame = editor.frame();
    frame.assert_description_under_help(DENSITY_HELP, DENSITY_TOUCH);
    assert!(!frame.has(DENSITY_REGULAR), "{frame:?}");

    // A value without a comment writes the same way and has no line.
    editor.choose("field:spacing.density", "MENU_ITEM-roomy");
    assert_eq!(editor.saved(), json!({"spacing": {"density": "roomy"}}));
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Spacing>(cx).density, Density::Roomy);
    });
    let frame = editor.frame();
    assert!(frame.has(DENSITY_HELP), "{frame:?}");
    assert!(
        !frame.has(DENSITY_REGULAR) && !frame.has(DENSITY_TOUCH),
        "a value without a comment shows another value's description: {frame:?}"
    );
}

// Fails before the fix: the field shows "unsupported shape", with no dropdown.
#[gpui::test]
fn an_optional_enum_with_variant_comments_is_a_dropdown_without_null(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, "{}", "previews");
    let frame = editor.frame();
    assert!(
        !frame.has(UNSUPPORTED),
        "previews.wrap is shown as an unsupported shape: {frame:?}"
    );
    // Nothing is chosen (`null`): the help has no description line.
    assert!(frame.has(PREVIEW_HELP), "{frame:?}");
    assert!(
        !frame.has(WRAP_NONE) && !frame.has(WRAP_WINDOW) && !frame.has(WRAP_RULER),
        "{frame:?}"
    );

    // The enum's values and the nullable choice's reset; `null` is no choice.
    editor.open_menu(
        "field:previews.wrap",
        &[
            "MENU_ITEM-none",
            "MENU_ITEM-window",
            "MENU_ITEM-ruler",
            "MENU_ITEM-Use default",
        ],
        &["MENU_ITEM-null", "MENU_ITEM-Null"],
    );
    editor.click("MENU_ITEM-window");
    assert_eq!(editor.saved(), json!({"previews": {"wrap": "window"}}));
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Previews>(cx).wrap, Some(Wrap::Window));
    });
    let frame = editor.frame();
    frame.assert_description_under_help(PREVIEW_HELP, WRAP_WINDOW);

    // **Use default** resets it, as for every nullable choice.
    editor.choose("field:previews.wrap", "MENU_ITEM-Use default");
    assert_eq!(editor.saved(), json!({}));
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Previews>(cx).wrap, None);
    });
    let frame = editor.frame();
    assert!(frame.has(PREVIEW_HELP), "{frame:?}");
    assert!(!frame.has(WRAP_WINDOW), "{frame:?}");
}

// Passes before the fix and must keep passing: a `oneOf` with an object branch
// is an unsupported shape, with the button to edit the file and no dropdown.
#[gpui::test]
fn an_enum_with_a_data_variant_is_still_an_unsupported_shape(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, "{}", "rules");
    let frame = editor.frame();
    assert!(frame.has(UNSUPPORTED), "{frame:?}");
    assert!(frame.has("Edit in settings.json"), "{frame:?}");
    // The described variant's comment is not shown as a chosen value's line.
    assert!(!frame.has("Everything."), "{frame:?}");
    editor.click("field:rules.rule");
    assert!(!editor.is_drawn("MENU_ITEM-all"));
    assert!(!editor.is_drawn("MENU_ITEM-limit"));
}

// Passes before the fix and must keep passing: a plain `enum` field.
#[gpui::test]
fn a_plain_enum_field_is_the_same_dropdown_as_before(cx: &mut TestAppContext) {
    let mut editor = Editor::open(cx, "{}", "sorting");
    let frame = editor.frame();
    assert!(!frame.has(UNSUPPORTED), "{frame:?}");
    assert!(frame.has("Sort order."), "{frame:?}");
    editor.open_menu(
        "field:sorting.order",
        &["MENU_ITEM-name", "MENU_ITEM-date"],
        &["MENU_ITEM-Use default"],
    );
    editor.click("MENU_ITEM-date");
    assert_eq!(editor.saved(), json!({"sorting": {"order": "date"}}));
    editor.app.read(|cx| {
        assert_eq!(yard_settings::get::<Sorting>(cx).order, Order::Date);
    });
    // Its nullable twin still offers the values and **Use default**.
    editor.open_menu(
        "field:sorting.preview_order",
        &["MENU_ITEM-name", "MENU_ITEM-date", "MENU_ITEM-Use default"],
        &["MENU_ITEM-null"],
    );
    editor.click("MENU_ITEM-name");
    assert_eq!(
        editor.saved(),
        json!({"sorting": {"order": "date", "preview_order": "name"}})
    );
    editor.choose("field:sorting.preview_order", "MENU_ITEM-Use default");
    assert_eq!(editor.saved(), json!({"sorting": {"order": "date"}}));
    editor.click("reset:sorting.order");
    // A section with nothing saved leaves the file.
    assert_eq!(editor.saved(), json!({}));
}
