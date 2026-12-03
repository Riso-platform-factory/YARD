#![cfg(feature = "dev")]

#[path = "support/menu.rs"]
#[allow(dead_code)]
mod support;

use gpui::{
    AppContext, Bounds, Element, Entity, EntityInputHandler, Focusable, InteractiveElement,
    IntoElement, ParentElement, Pixels, RenderOnce, Size, Styled, TestAppContext,
    VisualTestContext,
    accesskit::{Node, Role},
    div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use support::Fixture;
use theme::ActiveTheme;
use yard_ui::{
    ActionRow, Card, CheckState, Checkbox, FormRow, Headline, HeadlineSize, Label, LabelSize,
    NumberField, RadioGroup, SectionHeader, Slider, Space, StatusLine, Switch, TextArea, TextColor,
    TextField, Toast, ToastKind, ToastLayer,
};

// The trace assertion shares the Label renderer with the control test in this binary.
static TEXT_RENDER: Mutex<()> = Mutex::new(());

struct ThemeFixture(PathBuf);

impl ThemeFixture {
    fn apply(visual: &mut VisualTestContext, density: &str, font: f32) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-ui-rules-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let settings = serde_json::json!({
            "theme": { "ui_density": density, "ui_font_size": font, "mode": "dark" }
        });
        std::fs::write(&path, settings.to_string()).unwrap();
        visual.update(|window, cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, path.clone());
            yard_ui::apply_theme_setting(cx);
            let font_size = yard_ui::ui_font_size(cx);
            assert_eq!(font_size, px(font));
            window.set_rem_size(font_size);
        });
        Self(path)
    }
}

impl Drop for ThemeFixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).unwrap();
    }
}

#[gpui::test]
fn named_spacing_resolves_through_density_and_the_ui_font(cx: &mut TestAppContext) {
    let steps = [
        (Space::S2, [1., 2., 4.]),
        (Space::S4, [2., 4., 6.]),
        (Space::S6, [3., 6., 8.]),
        (Space::S8, [4., 8., 10.]),
        (Space::S12, [10., 12., 14.]),
        (Space::S16, [14., 16., 18.]),
        (Space::S20, [18., 20., 22.]),
        (Space::S24, [20., 24., 28.]),
        (Space::S32, [28., 32., 36.]),
        (Space::S40, [36., 40., 44.]),
        (Space::S48, [44., 48., 52.]),
    ];
    for (index, density) in ["compact", "default", "comfortable"]
        .into_iter()
        .enumerate()
    {
        for font in [16., 24.] {
            let mut app = cx.new_app();
            let mut fixture = Fixture::open(&mut app, |_, _, _| div().into_any_element());
            let _settings = ThemeFixture::apply(&mut fixture.visual, density, font);
            fixture.visual.update(|window, cx| {
                for (step, values) in &steps {
                    let expected = px(values[index] * font / 16.);
                    let base = values[1];
                    assert_eq!(step.px(window, cx), expected, "{density}, {font}, S{base}");
                    assert_eq!(
                        step.rems(cx).to_pixels(window.rem_size()),
                        expected,
                        "{density}, {font}, S{base}",
                    );
                }
            });
        }
    }
}

#[derive(Clone, Default)]
struct LabelTrace(std::sync::Arc<Mutex<Vec<(String, String)>>>);

impl tracing::Subscriber for LabelTrace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target() == "yard_ui::text"
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        #[derive(Default)]
        struct Role {
            size: String,
            color: String,
        }

        impl tracing::field::Visit for Role {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                match field.name() {
                    "size" => self.size = format!("{value:?}"),
                    "color" => self.color = format!("{value:?}"),
                    _ => {}
                }
            }
        }

        let mut role = Role::default();
        event.record(&mut role);
        if !role.color.is_empty() {
            self.0.lock().unwrap().push((role.size, role.color));
        }
    }
}

fn measured_text(
    cx: &mut TestAppContext,
    content: impl Fn() -> gpui::AnyElement + 'static,
) -> (Pixels, Vec<(String, String)>) {
    let mut app = cx.new_app();
    let mut fixture = Fixture::open(&mut app, move |_, _, _| {
        div()
            .flex()
            .items_start()
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "rule-text".into())
                    .child(content()),
            )
            .into_any_element()
    });
    let trace = LabelTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        fixture.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    });
    let width = fixture.bounds("rule-text").size.width;
    let roles = trace.0.lock().unwrap().clone();
    (width, roles)
}

#[gpui::test]
fn typography_measures_the_default_scale_and_uses_muted_caption_and_status(
    cx: &mut TestAppContext,
) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let text = "Settings";
    let expected_width = |font| {
        gpui::PlatformTextSystem::layout_line(&gpui::NoopTextSystem, text, px(font), &[])
            .width
            .as_f32()
    };

    let [xsmall, small, body, large] = [10., 12., 14., 16.].map(expected_width);
    for (label, width) in [
        (LabelSize::XSmall, xsmall),
        (LabelSize::Small, small),
        (LabelSize::Default, body),
        (LabelSize::Large, large),
    ] {
        let (actual, _) =
            measured_text(cx, move || Label::new(text).size(label).into_any_element());
        assert!(
            (actual.as_f32() - width).abs() <= 1.,
            "{label:?}: {actual:?}"
        );
    }
    for (headline_size, width) in [(HeadlineSize::XSmall, body), (HeadlineSize::Small, large)] {
        let (headline, _) = measured_text(cx, move || {
            Headline::new(text).size(headline_size).into_any_element()
        });
        assert!(
            (headline.as_f32() - width).abs() <= 1.,
            "{headline_size:?}: {headline:?}",
        );
    }

    let (caption, caption_roles) =
        measured_text(cx, move || Label::caption(text).into_any_element());
    let (status, status_roles) =
        measured_text(cx, move || StatusLine::new(text).into_any_element());
    for (kind, actual, roles) in [
        ("caption", caption, caption_roles),
        ("status", status, status_roles),
    ] {
        assert!((actual.as_f32() - small).abs() <= 1., "{kind}: {actual:?}");
        assert!(
            !roles.is_empty() && roles.iter().all(|(_, color)| color == "Muted"),
            "{kind} must draw a muted Label: {roles:?}",
        );
    }

    let (section, section_roles) =
        measured_text(cx, move || SectionHeader::new(text).into_any_element());
    let mut section_issues = Vec::new();
    if (section.as_f32() - small).abs() > 1. {
        section_issues.push(format!(
            "expected 12px Small width (~{small}px), got {section:?}"
        ));
    }
    if section_roles.is_empty()
        || !section_roles
            .iter()
            .all(|(size, color)| size == "Small" && color == "Muted")
    {
        section_issues.push(format!(
            "expected Small Muted (text_muted) Label trace, got {section_roles:?}"
        ));
    }

    let mut app = cx.new_app();
    let mut heading_fixture = Fixture::open(&mut app, move |_, _, _| {
        yard_ui::v_flex()
            .w(px(240.))
            .debug_selector(|| "rule-section-heading".into())
            .child(SectionHeader::new(text))
            .into_any_element()
    });
    let heading = heading_fixture.bounds("rule-section-heading");
    heading_fixture.visual.update(|window, cx| {
        assert_eq!(
            TextColor::Muted.hsla(cx),
            yard_ui::color("text_muted", cx).expect("text_muted"),
        );
        let border_variant = yard_ui::color("border_variant", cx).expect("border_variant");
        let scale = window.scale_factor();
        let has_divider = window.painted_quads().iter().any(|quad| {
            let bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
            quad.background == gpui::Background::from(border_variant)
                && bounds.size.height >= px(0.5)
                && bounds.size.height <= px(1.5)
                && bounds.size.width >= heading.size.width - px(2.)
                && bounds.left() >= heading.left() - px(0.5)
                && bounds.right() <= heading.right() + px(0.5)
                && bounds.top() >= heading.top() + px(10.)
                && bounds.bottom() <= heading.bottom() + px(0.5)
        });
        if !has_divider {
            section_issues.push(format!(
                "missing border_variant divider under text in {heading:?}"
            ));
        }

        let element = RenderOnce::render(SectionHeader::new(text), window, cx).into_element();
        let has_id = element.id().is_some();
        let role = element.a11y_role();
        let mut node = Node::new(Role::Heading);
        element.write_a11y_info(&mut node);
        let name = node.label().map(str::to_owned);
        if !has_id || role != Some(Role::Heading) || name.as_deref() != Some(text) {
            section_issues.push(format!(
                "expected Heading role with id and label {text:?}, got id={has_id} role={role:?} label={name:?}"
            ));
        }
    });
    assert!(
        section_issues.is_empty(),
        "SectionHeader mismatches: {section_issues:?}",
    );
}

fn sample(selector: &'static str, width: f32) -> gpui::Div {
    div()
        .debug_selector(move || selector.into())
        .w(px(width))
        .h(px(24.))
        .flex_none()
}

fn measure_child(
    host: gpui::Div,
    child: impl IntoElement,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> gpui::Div {
    host.on_children_prepainted(move |children, _, _| bounds.set(children[0]))
        .child(child)
}

#[gpui::test]
fn card_is_bounded_and_start_aligned_and_rows_keep_controls_reachable(cx: &mut TestAppContext) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let [card_bounds, action_bounds, form_bounds] = [(); 3].map(|_| Rc::new(Cell::default()));
    let (card, actions, form) = (
        card_bounds.clone(),
        action_bounds.clone(),
        form_bounds.clone(),
    );
    let mut fixture = Fixture::open_sized(cx, size(px(1_040.), px(480.)), move |_, _, _| {
        let host = div()
            .debug_selector(|| "rule-card-host".into())
            .size_full()
            .flex()
            .flex_col();
        let row = ActionRow::new()
            .child(sample("rule-action-one", 96.))
            .child(sample("rule-action-two", 96.));
        let card_element = Card::new()
            .child(sample("rule-card-first", 40.))
            .child(measure_child(div().w_full(), row, actions.clone()))
            .child(measure_child(
                div().w_full(),
                FormRow::new("Mode", sample("rule-form-control", 48.)),
                form.clone(),
            ))
            .child(sample("rule-card-last", 40.).w_full());
        measure_child(host, card_element, card.clone()).into_any_element()
    });

    let host = fixture.bounds("rule-card-host");
    let card = card_bounds.get();
    assert_eq!(card.left(), host.left());
    assert!(card.size.width < host.size.width);
    let first = fixture.bounds("rule-card-first");
    let last = fixture.bounds("rule-card-last");
    assert_eq!(first.left() - card.left(), px(16.));
    assert_eq!(first.top() - card.top(), px(16.));
    assert_eq!(card.right() - last.right(), px(16.));
    assert_eq!(card.bottom() - last.bottom(), px(16.));

    let actions = action_bounds.get();
    let action_one = fixture.bounds("rule-action-one");
    let action_two = fixture.bounds("rule-action-two");
    assert_eq!(action_one.top(), action_two.top());
    assert_eq!(actions.left(), action_one.left());
    assert_eq!(actions.right(), action_two.right());
    assert_eq!(action_two.left() - action_one.right(), px(8.));

    let form = form_bounds.get();
    let label = fixture.bounds("form-row-label");
    let control = fixture.bounds("rule-form-control");
    assert_eq!(form.left(), label.left());
    assert!(label.right() <= control.left());
    assert_eq!(label.center().y, control.center().y);
    assert_eq!(form.right(), control.right());

    fixture.visual.simulate_resize(size(px(1_340.), px(480.)));
    fixture.draw();
    assert_eq!(card_bounds.get().size.width, card.size.width);

    fixture.visual.simulate_resize(size(px(190.), px(480.)));
    fixture.draw();
    let card = card_bounds.get();
    let actions = action_bounds.get();
    let action_one = fixture.bounds("rule-action-one");
    let action_two = fixture.bounds("rule-action-two");
    assert!(
        action_two.top() >= action_one.bottom(),
        "{action_one:?}, {action_two:?}"
    );
    assert_eq!(action_one.left(), action_two.left());
    assert!(action_two.right() <= actions.right() && action_two.bottom() <= actions.bottom());
    assert!(card.contains(&actions.bottom_right()));
}

fn paint_width_or_height(
    fixture: &mut Fixture,
    within: Bounds<Pixels>,
    token: &str,
    dimension: impl Fn(Size<Pixels>) -> Pixels,
) -> Pixels {
    fixture.visual.update(|window, cx| {
        let color = yard_ui::color(token, cx).expect("theme color");
        let within = within.dilate(px(0.5));
        window
            .painted_quads()
            .iter()
            .filter_map(|quad| {
                let bounds = quad
                    .bounds
                    .map(|pixel| px(pixel.as_f32() / window.scale_factor()));
                (quad.background == gpui::Background::from(color)
                    && within.left() <= bounds.left()
                    && within.top() <= bounds.top()
                    && within.right() >= bounds.right()
                    && within.bottom() >= bounds.bottom())
                .then(|| dimension(bounds.size))
            })
            .max()
            .unwrap_or_else(|| panic!("no {token} paint in {within:?}"))
    })
}

#[gpui::test]
fn custom_control_marks_scale_with_font_and_density_and_keep_keyboard_rings(
    cx: &mut TestAppContext,
) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut samples = Vec::new();
    for (density, font) in [("compact", 16.), ("default", 16.), ("default", 24.)] {
        let mut app = cx.new_app();
        let number_slot = RefCell::new(None);
        let mut fixture =
            Fixture::open_sized(
                &mut app,
                size(px(640.), px(480.)),
                move |host, window, cx| {
                    let number = number_slot
                        .borrow_mut()
                        .get_or_insert_with(|| cx.new(|cx| NumberField::new(window, cx).value(50.)))
                        .clone();
                    yard_ui::v_flex()
                        .key_context("UiRulesControls")
                        .on_action(|_: &NextRuleControl, window, cx| window.focus_next(cx))
                        .items_start()
                        .gap_3()
                        .child(div().id("control-start").track_focus(&host.target))
                        .child(Checkbox::new("rule-check", "Enable", CheckState::Unchecked))
                        .child(
                            RadioGroup::new("rule-radio", "Mode")
                                .option("rule-radio-option", "Automatic")
                                .selected(Some(0))
                                .on_change(|_, _, _| {}),
                        )
                        .child(div().w(px(240.)).child(
                            Slider::new("rule-slider", "Amount", 50.).on_change(|_, _, _| {}),
                        ))
                        .child(div().w(px(300.)).child(number))
                        .into_any_element()
                },
            );
        let _settings = ThemeFixture::apply(&mut fixture.visual, density, font);
        fixture.draw();

        let radio = fixture.bounds("rule-radio-option");
        let slider = fixture.bounds("slider-track");
        let box_size = fixture.bounds("checkbox-indicator").size;
        let radio_circle =
            paint_width_or_height(&mut fixture, radio, "element_background", |size| size.width);
        let radio_dot =
            paint_width_or_height(&mut fixture, radio, "text_accent", |size| size.width);
        let track = paint_width_or_height(&mut fixture, slider, "border", |size| size.height);
        let thumb = fixture.bounds("slider-thumb").size;
        let decrement = fixture.bounds("number-field-decrement").size;
        let increment = fixture.bounds("number-field-increment").size;
        samples.push([
            box_size.width,
            box_size.height,
            radio_circle,
            radio_dot,
            track,
            thumb.width,
            thumb.height,
            decrement.width,
            decrement.height,
            increment.width,
            increment.height,
        ]);

        fixture.visual.update(|window, cx| {
            cx.bind_keys([gpui::KeyBinding::new("tab", NextRuleControl, None)]);
            window.refresh();
        });
        for selector in [
            "rule-check",
            "rule-radio-option",
            "slider",
            "text-field-box",
        ] {
            fixture.key("tab");
            assert!(fixture.ring(selector), "{selector}, {density}, {font}");
        }
    }
    let mismatches: Vec<_> = [
        "checkbox width",
        "checkbox height",
        "radio ring",
        "radio dot",
        "slider track",
        "thumb width",
        "thumb height",
        "decrement width",
        "decrement height",
        "increment width",
        "increment height",
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(index, part)| {
        let sizes = [samples[0][index], samples[1][index], samples[2][index]];
        let [compact, default, larger_font] = sizes;
        (compact >= default || default >= larger_font).then_some((part, sizes))
    })
    .collect();
    assert!(
        mismatches.is_empty(),
        "expected compact < default < larger UI font: {mismatches:?}",
    );
}

#[gpui::test]
fn control_rows_match_their_label_line_height_and_focus_rings_do_not_change_layout(
    cx: &mut TestAppContext,
) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut app = cx.new_app();
    let [check_outer, radio_outer, switch_outer] = [(); 3].map(|_| Rc::new(Cell::default()));
    let (check_box, radio_box, switch_box) = (
        check_outer.clone(),
        radio_outer.clone(),
        switch_outer.clone(),
    );
    let mut fixture = Fixture::open_sized(&mut app, size(px(640.), px(480.)), move |host, _, _| {
        yard_ui::v_flex()
            .key_context("UiRulesControlRows")
            .on_action(|_: &NextRuleControl, window, cx| window.focus_next(cx))
            .items_start()
            .gap_3()
            .child(div().id("row-control-start").track_focus(&host.target))
            .child(
                div()
                    .debug_selector(|| "rule-row-label".into())
                    .child(Label::new("Enable")),
            )
            .child(measure_child(
                div(),
                Checkbox::new("rule-row-check", "Enable", CheckState::Unchecked)
                    .on_change(|_, _, _| {}),
                check_box.clone(),
            ))
            .child(measure_child(
                div(),
                RadioGroup::new("rule-row-radios", "Mode")
                    .show_label(false)
                    .option("rule-row-radio", "Automatic")
                    .selected(Some(0))
                    .on_change(|_, _, _| {}),
                radio_box.clone(),
            ))
            .child(measure_child(
                div(),
                Switch::new("rule-row-switch", "Notifications", false)
                    .show_label(true)
                    .on_toggle(|_, _, _| {}),
                switch_box.clone(),
            ))
            .into_any_element()
    });
    let _settings = ThemeFixture::apply(&mut fixture.visual, "default", 16.);
    fixture.visual.update(|window, cx| {
        cx.bind_keys([gpui::KeyBinding::new("tab", NextRuleControl, None)]);
        window.refresh();
    });
    fixture.draw();

    let label_height = fixture.bounds("rule-row-label").size.height;
    assert!(
        (label_height - px(22.5)).abs() <= px(1.),
        "expected ~22.5px label line height at default density and rem 16, got {label_height:?}",
    );
    let min_height = label_height - px(0.5);
    let max_height = label_height + px(2.);

    let controls = [
        ("Checkbox", "rule-row-check", &check_outer),
        ("RadioOption", "rule-row-radio", &radio_outer),
        ("Switch", "rule-row-switch", &switch_outer),
    ];
    let unfocused: Vec<_> = controls
        .iter()
        .map(|(name, selector, outer)| {
            assert!(
                !fixture.ring(selector),
                "{name} must not show focus ring before Tab"
            );
            (fixture.bounds(selector), outer.get())
        })
        .collect();

    let mut violations = Vec::new();
    for ((name, selector, outer), (unfocused_row, unfocused_outer)) in
        controls.iter().zip(unfocused)
    {
        fixture.key("tab");
        assert!(
            fixture.ring(selector),
            "{name} must draw a keyboard focus ring"
        );
        let focused_row = fixture.bounds(selector);
        let focused_outer = outer.get();
        if focused_row != unfocused_row || focused_outer != unfocused_outer {
            violations.push(format!(
                "{name} focus changed layout: unfocused=({unfocused_row:?}, outer={unfocused_outer:?}), focused=({focused_row:?}, outer={focused_outer:?})"
            ));
        }
        let unfocused_height = unfocused_row.size.height.max(unfocused_outer.size.height);
        let focused_height = focused_row.size.height.max(focused_outer.size.height);
        if unfocused_row.size.height < min_height
            || unfocused_height > max_height
            || focused_row.size.height < min_height
            || focused_height > max_height
        {
            violations.push(format!(
                "{name} row height unfocused={unfocused_height:?} focused={focused_height:?} outside {min_height:?}..={max_height:?} (label={label_height:?})"
            ));
        }
    }
    assert!(
        violations.is_empty(),
        "control row height or focus layout violations: {violations:?}",
    );
}

fn painted_cursor_in(fixture: &mut Fixture, within: Bounds<Pixels>) -> Bounds<Pixels> {
    fixture.visual.update(|window, cx| {
        let color = gpui::Background::from(cx.theme().players().local().cursor);
        let scale = window.scale_factor();
        let within = within.dilate(px(0.5));
        window
            .painted_quads()
            .iter()
            .filter_map(|quad| {
                let bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                (quad.background == color
                    && within.left() <= bounds.left()
                    && within.top() <= bounds.top()
                    && within.right() >= bounds.right()
                    && within.bottom() >= bounds.bottom())
                .then_some(bounds)
            })
            .next()
            .unwrap_or_else(|| panic!("no painted cursor quad in {within:?}"))
    })
}

#[gpui::test]
fn text_area_inset_matches_rule_13_and_aligns_with_text_field_in_column(cx: &mut TestAppContext) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut app = cx.new_app();
    let field_slot: Rc<RefCell<Option<Entity<TextField>>>> = Rc::default();
    let area_slot: Rc<RefCell<Option<Entity<TextArea>>>> = Rc::default();
    let (field_ref, area_ref) = (field_slot.clone(), area_slot.clone());

    let mut fixture =
        Fixture::open_sized(&mut app, size(px(640.), px(480.)), move |_, window, cx| {
            let field = field_ref
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| TextField::new(window, cx).placeholder("Single line"))
                })
                .clone();
            let area = area_ref
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| TextArea::new(window, cx).placeholder("Multi line"))
                })
                .clone();
            let focused = area.focus_handle(cx).is_focused(window);
            yard_ui::v_flex()
                .w(px(280.))
                .gap(Space::S8.rems(cx))
                .child(field)
                .child(
                    TextField::frame(focused, cx)
                        .debug_selector(|| "rule-text-area-frame".into())
                        .child(area),
                )
                .into_any_element()
        });
    let _settings = ThemeFixture::apply(&mut fixture.visual, "default", 16.);
    fixture.draw();

    let field = field_slot.borrow().clone().expect("TextField created");
    let area = area_slot.borrow().clone().expect("TextArea created");
    let (expected_x, expected_y) = fixture
        .visual
        .update(|window, cx| (Space::S8.px(window, cx), Space::S4.px(window, cx)));
    assert_eq!(expected_x, px(8.));
    assert_eq!(expected_y, px(4.));

    // Focus the empty TextField to read its true painted text origin.
    fixture.visual.update(|window, cx| {
        field.focus_handle(cx).focus(window, cx);
    });
    fixture.draw();
    let field_box = fixture.bounds("text-field-box");
    let field_caret = painted_cursor_in(&mut fixture, field_box);
    assert_eq!(field_caret.left() - field_box.left(), px(1.) + expected_x);
    assert_eq!(field_caret.top() - field_box.top(), px(1.) + expected_y);

    // Measure the framed TextArea while empty (placeholder visible).
    let area_frame = fixture.bounds("rule-text-area-frame");
    let area_viewport = fixture.bounds("yard-text-area-viewport");
    let area_placeholder = fixture.bounds("yard-text-area-placeholder");
    let area_empty_caret = fixture.visual.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.bounds_for_range(0..0, area_viewport, window, cx)
        })
        .expect("TextArea reports bounds at offset 0")
    });
    assert_eq!(area_frame.left(), field_box.left(), "same column");

    let mut issues = Vec::new();
    let expected_frame_x = px(1.) + expected_x;
    let expected_frame_y = px(1.) + expected_y;
    if area_empty_caret.left() - area_frame.left() != expected_frame_x {
        issues.push(format!(
            "framed TextArea text horizontal inset from frame: expected {expected_frame_x:?} (1px border + Space::S8), got {:?}",
            area_empty_caret.left() - area_frame.left()
        ));
    }
    if area_placeholder.left() - area_frame.left() != expected_frame_x {
        issues.push(format!(
            "framed TextArea placeholder horizontal inset from frame: expected {expected_frame_x:?} (1px border + Space::S8), got {:?}",
            area_placeholder.left() - area_frame.left()
        ));
    }
    if area_empty_caret.top() - area_frame.top() != expected_frame_y {
        issues.push(format!(
            "framed TextArea text vertical inset from frame: expected {expected_frame_y:?} (1px border + Space::S4), got {:?}",
            area_empty_caret.top() - area_frame.top()
        ));
    }
    if area_placeholder.top() - area_frame.top() != expected_frame_y {
        issues.push(format!(
            "framed TextArea placeholder vertical inset from frame: expected {expected_frame_y:?} (1px border + Space::S4), got {:?}",
            area_placeholder.top() - area_frame.top()
        ));
    }
    if area_empty_caret.left() != field_caret.left() {
        issues.push(format!(
            "TextArea text left ({:?}) does not align with TextField text left ({:?})",
            area_empty_caret.left(),
            field_caret.left()
        ));
    }
    if area_placeholder.left() != field_caret.left() {
        issues.push(format!(
            "TextArea placeholder left ({:?}) does not align with TextField text left ({:?})",
            area_placeholder.left(),
            field_caret.left()
        ));
    }

    // Measure again with non-empty text in both controls.
    fixture.visual.update(|_, cx| {
        area.update(cx, |area, cx| area.set_text("Hello\nWorld", cx));
    });
    fixture.draw();
    let area_text_start = fixture.visual.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.bounds_for_range(0..0, area_viewport, window, cx)
        })
        .expect("TextArea reports bounds for non-empty value")
    });
    if area_text_start.left() != field_caret.left() {
        issues.push(format!(
            "non-empty TextArea text left ({:?}) does not align with TextField text left ({:?})",
            area_text_start.left(),
            field_caret.left()
        ));
    }
    if area_text_start.top() - area_frame.top() != expected_frame_y {
        issues.push(format!(
            "non-empty TextArea vertical inset from frame: expected {expected_frame_y:?}, got {:?}",
            area_text_start.top() - area_frame.top()
        ));
    }

    // Standalone TextArea viewport inset must also be Space::S8 (8 px) horizontal and Space::S4 (4 px) vertical.
    let mut standalone_app = cx.new_app();
    let standalone_slot: Rc<RefCell<Option<Entity<TextArea>>>> = Rc::default();
    let standalone_ref = standalone_slot.clone();
    let mut standalone = Fixture::open_sized(
        &mut standalone_app,
        size(px(400.), px(240.)),
        move |_, window, cx| {
            let area = standalone_ref
                .borrow_mut()
                .get_or_insert_with(|| {
                    cx.new(|cx| TextArea::new(window, cx).placeholder("Standalone"))
                })
                .clone();
            div().w(px(280.)).child(area).into_any_element()
        },
    );
    let _standalone_settings = ThemeFixture::apply(&mut standalone.visual, "default", 16.);
    standalone.draw();
    let standalone_area = standalone_slot
        .borrow()
        .clone()
        .expect("standalone TextArea");
    let viewport = standalone.bounds("yard-text-area-viewport");
    let placeholder = standalone.bounds("yard-text-area-placeholder");
    let caret = standalone.visual.update(|window, cx| {
        standalone_area
            .update(cx, |area, cx| {
                area.bounds_for_range(0..0, viewport, window, cx)
            })
            .expect("standalone TextArea bounds")
    });
    if caret.left() - viewport.left() != expected_x {
        issues.push(format!(
            "standalone TextArea text left inset: expected {expected_x:?} (Space::S8), got {:?}",
            caret.left() - viewport.left()
        ));
    }
    if placeholder.left() - viewport.left() != expected_x {
        issues.push(format!(
            "standalone TextArea placeholder left inset: expected {expected_x:?} (Space::S8), got {:?}",
            placeholder.left() - viewport.left()
        ));
    }
    if caret.top() - viewport.top() != expected_y {
        issues.push(format!(
            "standalone TextArea text top inset: expected {expected_y:?} (Space::S4), got {:?}",
            caret.top() - viewport.top()
        ));
    }
    if placeholder.top() - viewport.top() != expected_y {
        issues.push(format!(
            "standalone TextArea placeholder top inset: expected {expected_y:?} (Space::S4), got {:?}",
            placeholder.top() - viewport.top()
        ));
    }

    assert!(
        issues.is_empty(),
        "TextArea inset / alignment mismatches:\n{}",
        issues.join("\n")
    );
}

#[gpui::test]
fn toast_entrance_target_offset_uses_space_s40_with_and_without_reduced_motion(
    cx: &mut TestAppContext,
) {
    let _guard = TEXT_RENDER
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut app = cx.new_app();
    app.update(yard_ui::init);
    let viewport_size = size(px(800.), px(600.));
    let window = app.open_window(viewport_size, |_, _| ToastLayer::new());
    let layer = window.root(&mut app).expect("toast layer root");
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    let _settings = ThemeFixture::apply(&mut visual, "compact", 20.);

    let expected_offset = visual.update(|window, cx| Space::S40.px(window, cx));
    assert_eq!(
        expected_offset,
        px(45.),
        "Space::S40 at compact density (36) and 20 px UI font resolves to 45 px"
    );

    let draw = |visual: &mut VisualTestContext| {
        visual.run_until_parked();
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    };
    let show = |visual: &mut VisualTestContext, layer: &Entity<ToastLayer>| {
        visual.update(|_, cx| {
            layer.update(cx, |layer, cx| {
                layer.show_toast(Toast::new(ToastKind::Info, "Settings saved"), cx);
            });
        });
    };

    // Without reduced motion: entrance animation settles at Space::S40 resolved.
    visual.update(|_, cx| cx.set_reduce_motion(false));
    show(&mut visual, &layer);
    draw(&mut visual);
    app.executor().advance_clock(Duration::from_secs(1));
    draw(&mut visual);
    let animated = visual
        .debug_bounds("TOAST")
        .expect("animated toast was drawn");
    let animated_offset = viewport_size.height - animated.bottom();

    // With reduced motion: toast snaps immediately to Space::S40 resolved.
    visual.update(|_, cx| cx.set_reduce_motion(true));
    show(&mut visual, &layer);
    draw(&mut visual);
    let reduced = visual
        .debug_bounds("TOAST")
        .expect("reduced-motion toast was drawn");
    let reduced_offset = viewport_size.height - reduced.bottom();

    assert!(
        (reduced_offset - expected_offset).abs() <= px(0.5),
        "reduced-motion toast bottom offset should be {expected_offset:?} (Space::S40), got {reduced_offset:?} (bounds {reduced:?})"
    );
    assert!(
        (animated_offset - expected_offset).abs() <= px(0.5),
        "animated toast final bottom offset should be {expected_offset:?} (Space::S40), got {animated_offset:?} (bounds {animated:?})"
    );
    assert_eq!(
        animated, reduced,
        "animated and reduced-motion toast entrances must end at the same position"
    );
}

gpui::actions!(ui_rules, [NextRuleControl]);
