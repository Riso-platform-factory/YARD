use super::{page, row, section, specimen};
use gpui::{
    App, Context, IntoElement, ParentElement, Render, Styled, Window, prelude::FluentBuilder,
};
use std::{cell::Cell, rc::Rc};
use yard_ui::{
    CheckState, Checkbox, Dropdown, IconName, Label, RadioGroup, Slider, Space, Switch,
    ToggleButtonGroup, v_flex,
};

pub(super) struct Value<T>(Rc<Cell<T>>);

impl<T: Copy + 'static> Value<T> {
    fn new(value: T) -> Self {
        Self(Rc::new(Cell::new(value)))
    }

    fn get(&self) -> T {
        self.0.get()
    }

    fn change<U>(
        &self,
        convert: impl Fn(U) -> T + 'static,
    ) -> impl Fn(U, &mut Window, &mut App) + 'static {
        let value = self.0.clone();
        move |next, window, _| {
            value.set(convert(next));
            window.refresh();
        }
    }
}

pub(super) enum Controls {
    Checkbox([Value<CheckState>; 4]),
    RadioGroup([Value<Option<usize>>; 3]),
    ToggleButtonGroup([Value<usize>; 3]),
    Switch([Value<bool>; 3]),
    Slider([Value<f64>; 4]),
    Dropdown {
        values: [Value<Option<usize>>; 3],
        open: bool,
    },
}

impl Controls {
    pub(super) fn new(page: &str) -> Self {
        use CheckState::*;
        match page {
            "checkbox" => {
                Self::Checkbox([Unchecked, Checked, Indeterminate, Unchecked].map(Value::new))
            }
            "radio-group" => Self::RadioGroup([Some(0), None, Some(0)].map(Value::new)),
            "toggle-button-group" => Self::ToggleButtonGroup([0, 1, 2].map(Value::new)),
            "switch" => Self::Switch([false, true, true].map(Value::new)),
            "slider" => Self::Slider([50., 0., 100., 5.].map(Value::new)),
            "dropdown" | "dropdown-open" => Self::Dropdown {
                values: [Some(0), None, Some(10)].map(Value::new),
                open: page == "dropdown-open",
            },
            _ => unreachable!("unknown control page: {page}"),
        }
    }
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, title, groups) = match self {
            Self::Checkbox(values) => ("checkbox", "Checkbox", checkboxes(values, cx)),
            Self::RadioGroup(values) => ("radio-group", "Radio group", radios(values, cx)),
            Self::ToggleButtonGroup(values) => (
                "toggle-button-group",
                "Toggle button group",
                toggle_buttons(values, cx),
            ),
            Self::Switch(values) => ("switch", "Switch", switches(values, cx)),
            Self::Slider(values) => ("slider", "Slider", sliders(values, cx)),
            Self::Dropdown { values, open } => (
                if *open { "dropdown-open" } else { "dropdown" },
                "Dropdown",
                dropdowns(values, *open, cx),
            ),
        };
        page(name, title, groups, cx)
    }
}

fn checkboxes(values: &[Value<CheckState>; 4], cx: &App) -> gpui::Div {
    use CheckState::*;
    let states = [
        ("unchecked", "Unchecked"),
        ("checked", "Checked"),
        ("mixed", "Mixed"),
        ("description", "Description"),
    ];
    let enabled = states.into_iter().zip(values).map(|((id, label), value)| {
        Checkbox::new(id, label, value.get())
            .when(id == "description", |control| {
                control.description("Show line numbers")
            })
            .on_change(value.change(|value| value))
    });
    let disabled = [
        ("disabled-unchecked", "Disabled unchecked", Unchecked),
        ("disabled-checked", "Disabled checked", Checked),
        ("disabled-mixed", "Disabled mixed", Indeterminate),
    ];
    v_flex()
        .w_full()
        .gap(Space::S16.rems(cx))
        .child(section(
            "States",
            row(cx).children(
                states
                    .into_iter()
                    .zip(enabled)
                    .map(|((id, _), control)| specimen("checkbox", id, control)),
            ),
            cx,
        ))
        .child(section(
            "Disabled",
            row(cx).children(disabled.into_iter().map(|(id, label, state)| {
                specimen(
                    "checkbox",
                    id,
                    Checkbox::new(id, label, state).disabled(true),
                )
            })),
            cx,
        ))
}

fn radios(values: &[Value<Option<usize>>; 3], cx: &App) -> gpui::Div {
    let radio = |id: &'static str, label| RadioGroup::new(id, label).option((id, 0_usize), "First");
    let vertical = radio("vertical", "Vertical")
        .option("vertical-second", "Second")
        .selected(values[0].get())
        .on_change(values[0].change(Some));
    let horizontal = radio("horizontal", "Horizontal")
        .option("horizontal-second", "Second")
        .selected(values[1].get())
        .on_change(values[1].change(Some))
        .horizontal();
    let disabled_option = radio("disabled-option", "Disabled option")
        .option_disabled("unavailable", "Unavailable")
        .option("third-option", "Third")
        .selected(values[2].get())
        .on_change(values[2].change(Some));
    let disabled = radio("disabled", "Disabled group")
        .option("disabled-second", "Second")
        .selected(Some(0))
        .disabled(true);
    v_flex()
        .w_full()
        .gap(Space::S16.rems(cx))
        .child(section(
            "Orientation",
            row(cx)
                .child(specimen("radio-group", "vertical", vertical))
                .child(specimen("radio-group", "horizontal", horizontal)),
            cx,
        ))
        .child(section(
            "Disabled",
            row(cx)
                .child(specimen("radio-group", "disabled-option", disabled_option))
                .child(specimen("radio-group", "disabled", disabled)),
            cx,
        ))
}

fn toggle_buttons(values: &[Value<usize>; 3], cx: &App) -> gpui::Div {
    let text = ToggleButtonGroup::new("view", "View")
        .option("view-list", "List")
        .option("view-grid", "Grid")
        .option("view-tree", "Tree")
        .selected(values[0].get())
        .on_change(values[0].change(std::convert::identity));
    let icons = ToggleButtonGroup::new("icons", "View icons")
        .icon_option("icon-list", IconName::List, "List")
        .icon_option("icon-grid", IconName::LayoutGrid, "Grid")
        .icon_option("icon-tree", IconName::ListTree, "Tree")
        .selected(values[1].get())
        .on_change(values[1].change(std::convert::identity));
    let disabled_option = ToggleButtonGroup::new("disabled-option", "View with grid unavailable")
        .option("available-list", "List")
        .option_disabled("unavailable-grid", "Grid")
        .option("available-tree", "Tree")
        .selected(values[2].get())
        .on_change(values[2].change(std::convert::identity));
    let disabled = ToggleButtonGroup::new("disabled", "Disabled view")
        .option("disabled-list", "List")
        .option("disabled-grid", "Grid")
        .selected(0)
        .disabled(true);
    let example = |variant, control| specimen("toggle-button-group", variant, control);
    v_flex()
        .w_full()
        .gap(Space::S16.rems(cx))
        .child(section(
            "Text and icons",
            row(cx)
                .child(example("text", text))
                .child(example("icons", icons)),
            cx,
        ))
        .child(section(
            "Disabled",
            row(cx)
                .child(example("disabled-option", disabled_option))
                .child(example("disabled", disabled)),
            cx,
        ))
}

fn switches(values: &[Value<bool>; 3], cx: &App) -> gpui::Div {
    let states = [("off", "Off"), ("on", "On"), ("labeled", "Labeled")];
    let enabled = states.into_iter().zip(values).map(|((id, label), value)| {
        let control = Switch::new(id, label, value.get()).on_toggle(value.change(|value| value));
        let example = if id == "labeled" {
            control
                .show_label(true)
                .description("Show notifications")
                .into_any_element()
        } else {
            yard_ui::FormRow::new(label, control).into_any_element()
        };
        specimen("switch", id, example)
    });
    let disabled = [
        ("disabled-off", "Disabled off", false),
        ("disabled-on", "Disabled on", true),
    ];
    let column = || {
        v_flex()
            .w_full()
            .max_w(Space::S48.rems(cx) * 7.)
            .gap(Space::S8.rems(cx))
    };
    v_flex()
        .w_full()
        .gap(Space::S16.rems(cx))
        .child(section("States", column().children(enabled), cx))
        .child(section(
            "Disabled",
            column().children(disabled.into_iter().map(|(id, label, on)| {
                specimen(
                    "switch",
                    id,
                    yard_ui::FormRow::new(label, Switch::new(id, label, on).disabled(true)),
                )
            })),
            cx,
        ))
}

fn sliders(values: &[Value<f64>; 4], cx: &App) -> gpui::Div {
    let states = [
        ("default", "Default"),
        ("min", "Minimum"),
        ("max", "Maximum"),
        ("stepped", "Stepped"),
    ];
    let enabled = states.into_iter().zip(values).map(|((id, label), value)| {
        let slider = Slider::new(id, label, value.get())
            .when(id == "stepped", |slider| {
                slider.range(0., 10.).step(2.5).large_step(5.)
            })
            .on_change(value.change(|value| value));
        slider_specimen(id, label, value.get(), slider, cx)
    });
    let disabled = Slider::new("disabled", "Disabled", 50.).disabled(true);
    section(
        "Values",
        row(cx)
            .children(enabled)
            .child(slider_specimen("disabled", "Disabled", 50., disabled, cx)),
        cx,
    )
}

fn slider_specimen(
    id: &'static str,
    label: &str,
    value: f64,
    slider: Slider,
    cx: &App,
) -> gpui::Div {
    specimen(
        "slider",
        id,
        v_flex()
            .w(Space::S48.rems(cx) * 3.)
            .max_w_full()
            .gap(Space::S4.rems(cx))
            .child(Label::new(label.to_owned()))
            .child(slider)
            .child(Label::caption(value.to_string())),
    )
}

fn dropdowns(values: &[Value<Option<usize>>; 3], open: bool, cx: &App) -> gpui::Div {
    let options = || {
        ["One Light", "One Dark", "High Contrast"]
            .map(Into::into)
            .into()
    };
    let searchable_options: Vec<_> = [
        "Arial",
        "Baskerville",
        "Cascadia Code",
        "Consolas",
        "Courier New",
        "Fira Code",
        "Georgia",
        "Helvetica",
        "IBM Plex Mono",
        "IBM Plex Sans",
        "Inter",
        "JetBrains Mono",
        "Lilex",
        "Lucida Grande",
        "Menlo",
        "Monaco",
        "Noto Sans",
        "Optima",
        "Palatino",
        "Roboto",
        "Source Code Pro",
        "Times New Roman",
        "Trebuchet MS",
        "Verdana",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    let states = [("selected", "Selected"), ("unselected", "Unselected")];
    let enabled = states
        .into_iter()
        .zip(&values[..2])
        .map(|((id, label), value)| {
            let control = Dropdown::new(id, label, options(), value.get())
                .on_select(value.change(Some))
                .when(open && id == "selected", Dropdown::initially_open);
            dropdown_specimen(id, label, control, cx)
        });
    let searchable = Dropdown::new(
        "searchable",
        "Searchable",
        searchable_options,
        values[2].get(),
    )
    .searchable()
    .on_select(values[2].change(Some));
    let disabled = Dropdown::new("disabled", "Disabled", options(), Some(0));
    section(
        "Selection",
        row(cx)
            .children(enabled)
            .child(dropdown_specimen(
                "searchable",
                "Searchable",
                searchable,
                cx,
            ))
            .child(dropdown_specimen("disabled", "Disabled", disabled, cx)),
        cx,
    )
}

fn dropdown_specimen(
    id: &'static str,
    label: &'static str,
    control: Dropdown,
    cx: &App,
) -> gpui::Div {
    specimen(
        "dropdown",
        id,
        v_flex()
            .items_start()
            .gap(Space::S4.rems(cx))
            .child(Label::new(label))
            .child(control),
    )
}
