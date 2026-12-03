#![cfg(feature = "dev")]

#[path = "support/menu.rs"]
#[allow(dead_code)]
mod support;

use gpui::{
    AppContext, Bounds, Element, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, Size, Styled, TestAppContext, VisualTestContext,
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
};
use support::Fixture;
use yard_ui::{
    ActionRow, Card, CheckState, Checkbox, FormRow, Headline, HeadlineSize, Label, LabelSize,
    NumberField, RadioGroup, SectionHeader, Slider, Space, StatusLine, Switch, TextColor,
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

gpui::actions!(ui_rules, [NextRuleControl]);
