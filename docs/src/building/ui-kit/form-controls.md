# Switches, Dropdowns, and Toolbars

These controls are controlled: your view owns the value, passes it in when drawing, and updates it in the callback.

## Switch

```rust
use gpui::{App, Window};
use yard_ui::Switch;

fn alerts(on: bool, update: impl Fn(bool, &mut Window, &mut App) + 'static) -> Switch {
    Switch::new("alerts", "Alerts", on).show_label(true).on_toggle(update)
}
```

- The callback receives the new state; store it and redraw. `.description(text)` adds a description for screen readers; `.show_label(true)` draws the label, which is clickable.
- Click, `space`, `enter`, and assistive technology toggle it. Without a callback, or with `.disabled(true)`, it is not focusable.

## Dropdown

```rust
use gpui::{App, Window};
use yard_ui::Dropdown;

fn sort(selected: Option<usize>, update: impl Fn(usize, &mut Window, &mut App) + 'static) -> Dropdown {
    Dropdown::new("sort", "Sort order", vec!["Newest".into(), "Oldest".into()], selected)
        .on_select(update)
}
```

- A short list of choices; the callback receives the chosen index. With no selection it shows "Select" (localized). Without a callback or options, or with `.disabled(true)`, it is drawn disabled, is marked `Disabled` on its node, and offers no Expand or Collapse action.
- In the list: arrows, `home`, `end`, `space` or `enter` to choose, `escape` or `tab` to close; focus returns to the trigger. It closes when the language changes, and when the window stops being the active one.
- `.on_highlight(callback)` receives `Some(index)` when another row becomes highlighted, by keyboard or pointer, and `None` once when the list closes for any reason. Use it to preview a choice before it is made.
- No search, multiple selection, or disabled options; for long lists, use a list view.

## Toolbar

```rust
use gpui::{App, ParentElement, Window};
use yard_ui::{Button, Toolbar};

fn actions(
    save: impl Fn(&mut Window, &mut App) + 'static,
    clear: impl Fn(&mut Window, &mut App) + 'static,
) -> Toolbar {
    Toolbar::new("note-actions")
        .aria_label("Note actions")
        .child(Button::new("save", "Save").on_click(save))
        .child(Button::new("clear", "Clear").on_click(clear))
}
```

- A horizontal row with an accessible name. `left` and `right` move between its buttons, switches, and dropdowns (text inputs keep their arrows); `tab` still visits each control. There is no overflow menu.

## Logging

Changes log as `form-control-change{control, id}` (switches) and `menu-open` / `menu-run` (dropdowns); values are not logged. The contracts are [`form-controls.md`](../development/form-controls.md) and [`keyboard-navigation.md`](../development/keyboard-navigation.md).
