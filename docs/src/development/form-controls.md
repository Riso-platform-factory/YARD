# form-controls: checkbox, radio, toggle-button group, text field, number field, and slider in `yard_ui`

<p><img src="../images/tours/form_controls_tour.gif" alt="Toggling the Wrap lines checkbox" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Form controls</b>: Toggle Wrap lines and inspect the checked state.</sub></p>

Today `yard_ui` has a `Switch` with no visible label, a borderless `TextInput`, and nothing else for a form. Settings screens and dialogs on YARD need the usual controls. Each must have a role, a focus ring, and keys that a screen reader and a keyboard user expect.

The research behind this contract is kept by the lead. Its sources:
- YARD's `switch.rs`, `button.rs`, `text_input.rs`, `text_area.rs`, `toolbar/roving.rs`, and `settings_editor`;
- Zed at the pin: `ui::Checkbox`, `ui::Switch`, `ToggleState`, `ChoiceCard`, `ui_input::InputField`, and `settings_ui::NumberField`, as design only (GPL);
- GPUI's `div` accessibility builders and `a11y_synthetic_children`;
- AccessKit 0.24.1 and its macOS, Windows, and Unix adapters at the lock;
- the WAI-ARIA Authoring Practices for checkbox, switch, radio group, slider, and spinbutton; AppKit, WinUI 3, GTK4, and HTML `input`.

## What YARD writes, and what it reuses

- **No Zed form widget is wrapped.** `ui::Checkbox` has no role, focus, or keys. `ui_input` and `settings_ui` pull in Zed's editor. YARD writes each control on GPUI, with the theme's colors and `yard_ui`'s own `Label`, `Icon`, `TextInput`, `control_focus`, focus ring, and `toolbar_control`.
- **No GPL type is public.** A checkbox's state is YARD's own `CheckState`.
- **Accessibility flags the `div` lacks** (`Disabled`, `ReadOnly`, the slider's jump) are set through `a11y_synthetic_children` on the control's own node, as `TextArea` does for read-only.

## The controls

All controls are controlled: the caller owns the value and passes it in. A change is reported by a callback or an event, and the caller sets the new value. A control never changes its value on its own, except when the caller narrows a number field's range: the value is clamped, and `Changed` tells the caller. `TextField` and `NumberField` are entities: they take their label, help, and (for the number field) range and step from the builder, and the caller changes them later with `set_label`, `set_help`, `set_range`, `set_step`, and `set_large_step`. A setter that does not change anything does not notify. Changing the label, help, range, or step updates the accessible name, description, and range at once.

Every enabled control is a tab stop. A disabled one keeps its focus handle with `tab_stop(false)`, ignores pointer, keys, and accessibility actions, and is marked `Disabled` on its node. The focus ring follows keyboard-navigation: shown after keyboard input, never shifting the layout.

Every control gives the caller the same three hooks: `with_focus_handle(handle)`, so a form can move the focus to it; `field_accessibility(description, invalid)`, so a form can mark it invalid and describe the error (the text controls have `set_error` and `help` for this); and `tooltip(builder)`. A tab is the exception: its focus belongs to its bar, which moves it with the arrows, so it takes no focus handle of its own. A form that finds its first invalid control focuses it with the handle it gave.

### `Checkbox`

```rust
Checkbox::new("wrap", "Wrap lines", CheckState::Checked)
    .description("Long lines wrap at the window's edge")
    .on_change(|next, window, cx| { /* store next */ })
```

- **States:** `CheckState::{Unchecked, Checked, Indeterminate}`, plus `.disabled(bool)`.
- **Visible label:** beside the box. Clicking the label toggles, as the box does.
- **Activation:** click, `space`, `enter`, or the accessibility `Click`.
  - `Unchecked` goes to `Checked`.
  - `Checked` goes to `Unchecked`.
  - `Indeterminate` goes to `Checked`, as Zed, HTML, and a "select all" box do. The caller may then set `Indeterminate` again; the control has no three-state cycle.
- **Drawing:** the check is the bundled `Check` icon. The indeterminate dash is drawn as geometry, so no new icon is needed.
- **Accessibility:** `Role::CheckBox`, the label as its name, the description, and `Toggled::{False, True, Mixed}`.
  - `TODO(form-controls)`: AccessKit's macOS adapter at the lock reports `Mixed` as checked. It is fixed when AccessKit is upgraded with GPUI (stability roadmap S14).

### `Switch` (production; extended)

`Switch::new(id, label, on)` keeps its signature and behavior. It gains:
- `.description(..)`, which becomes the node's description;
- `.show_label(true)`, which draws the label beside the track, clickable like the track. The default stays label-less, so existing callers do not change.
- When disabled, its node is marked `Disabled`.

### `RadioGroup`

```rust
RadioGroup::new("theme-mode", "Appearance")
    .option("light", "Light")
    .option("dark", "Dark")
    .option_disabled("auto", "Follow the system")
    .selected(Some(1))
    .on_change(|index, window, cx| { /* store index */ })
```

- **Selection:** `selected: Option<usize>`. `None` means nothing is checked yet.
- **The label** is drawn above the options, as a form's group legend. `.show_label(false)` hides it for a group labelled elsewhere; it stays the group's accessible name.
- **Orientation:** vertical by default; `.horizontal()` lays the options out in a row.
- **One tab stop for the group:** `tab` enters on the checked option, or on the first enabled option when none is checked, and leaves the group.
- **Arrows:** all four arrows move, whatever the orientation. `left` and `up` go to the previous enabled option, `right` and `down` to the next. Movement wraps from the last option to the first and back, as WAI-ARIA and HTML do. Moving checks the option it lands on and reports it.
- **Space and enter** check the focused option when it is not already checked. Clicking the checked option reports nothing.
- **Disabled options** are skipped by the arrows and cannot be clicked. A disabled group is not a tab stop.
- **Roving:** built on `RovingGroup`, with a new `RovingKind::Radio` that takes all four arrows and wraps. `Tabs` and `List` keep clamping.
- **Accessibility:**
  - The group is `Role::RadioGroup` with the label as its name and its orientation.
  - Each option is `Role::RadioButton` with its label, its position in the set, and the set's size.
  - **Toggled:** `Toggled::True` or `False`, which each adapter reads for one radio's checked state.
  - **Selected:** the same value is also set as `selected`, because the group-level selection APIs read that instead (UIA `SelectionPattern`, `AXSelectedChildren`, and the AT-SPI `Selection` interface).
  - **Set size on the group:** the group also carries the set's size, because UIA and AT-SPI look for it on an ancestor.

### `ToggleButtonGroup`

```rust
ToggleButtonGroup::new("view-mode", "View")
    .option("list", "List")
    .option("grid", "Grid")
    .icon_option("tree", IconName::ListTree, "Tree")
    .selected(0)
    .on_change(|index, window, cx| { /* store index */ })
```

A few adjacent modes drawn as joined buttons in one row. It behaves as a `RadioGroup`, and the time picker's AM/PM choice is one.

- **Selection:** exactly one option is selected: `selected: usize`, owned by the caller. Clicking the selected option reports nothing.
- **The options** are text or icons. An icon option takes its accessible label and tooltip from its third argument. An option with an empty label is refused: a `WARN` once, and it is drawn without a name.
- **The look:** the options are `Button`s of one size, joined: no gap between them, the outer corners rounded, a 1 px `border_variant` line between neighbours. The selected option is Tinted; the others are Subtle. The group takes its content's width.
- **One tab stop for the group:** `tab` enters on the selected option and leaves the group.
- **Arrows:** all four arrows move, as in `RadioGroup`: `left` and `up` to the previous enabled option, `right` and `down` to the next, wrapping. Moving selects the option it lands on and reports it.
- **Space and enter** select the focused option when it is not already selected.
- **Disabled options** (`option_disabled`) are skipped by the arrows and cannot be clicked. A disabled group (`disabled(true)`) is not a tab stop and is marked `Disabled`.
- **Roving:** built on `RovingGroup` with `RovingKind::Radio`, like `RadioGroup`.
- **Inside another control:** `.arrows(false)` leaves the keys to the parent. The group then takes no arrow, `space`, or `enter`, and is not a tab stop of its own: the parent gives it its focus handle with `with_focus_handle` and changes the selection itself. Clicks and the accessibility click still select and report. The time picker's AM/PM uses this, so its keys stay the picker's.
- **Hooks:** `with_focus_handle`, `field_accessibility`, and `tooltip`, as every control.
- **Accessibility:** the same tree as `RadioGroup`: the group is `Role::RadioGroup`, with its label as its name, a horizontal orientation, and the set's size; each option is `Role::RadioButton` with its label, its position in the set, the set's size, and `Toggled` and `selected` for the selected one.
- **Logging:** a change is `form-control-change{control = "toggle_button_group", id}` at `debug`.

### `TextField`

A bordered field around a `TextInput`, with a label above, help below, and an error that replaces the help.

```rust
let name = cx.new(|cx| {
    TextField::new(window, cx)
        .label("Name")
        .placeholder("Jane Doe")
        .help("As it appears on your invoices")
        .max_length(64)
});
name.update(cx, |field, cx| field.set_error(Some("Required".into()), cx));
```

- **The field is an entity** that owns its `TextInput` and re-emits its `TextInputEvent`s (`Changed`, `Confirmed`).
  - `text()`, `set_text(.., cx)`, `set_error(Option<SharedString>, cx)`, `set_disabled(bool, cx)`, `set_read_only(bool, cx)`, `set_label(Option<SharedString>, cx)`, `set_help(Option<SharedString>, cx)`, and the matching builders.
  - `input()` gives the inner entity for focus.
- **Chrome:**
  - the editor background, a border that is the focus color while focused and the error color while there is an error;
  - the error text in the error color replaces the help text;
  - clicking the label focuses the input.
- **`TextInput` gains what the field needs,** usable on its own too:
  - **`disabled`:** not a tab stop; every edit, selection, and pointer action is ignored; muted text.
  - **`read_only`:** focus, movement, selection, and copy work. Typing, paste, cut, deletion, undo, IME, and accessibility writes do not, and `accepts_text_input` is false. This is the same rule as `TextArea`.
  - **`masked`:**
    - the text is drawn as one `•` per grapheme;
    - copy and cut do nothing; paste works, for password managers;
    - word movement and word deletion treat the value as one word, so they reveal nothing.
    - no input method composes into it, as a native secure field: preedit updates are ignored, only committed text is inserted, and the input handler returns no text for any range, so an input method cannot read the password back.
  - **`max_length(n)`:** at most `n` graphemes, counted as the caret counts them.
    - Typing past the limit inserts nothing.
    - A paste or an accessibility write is cut at a grapheme boundary, to fit.
    - An IME preedit may exceed the limit while composing; the commit is cut to fit.
    - `set_text` is not cut: the caller's value is kept as given.
    - Fitting a long paste costs time in proportion to the paste, not to the paste times the value.
  - **One rule for every text that enters,** the one of [`TextArea`](./text-area.md#the-component): a line break of any kind (`CRLF`, `CR`, `LF`, `NEL`, `LS`, `PS`, `VT`, `FF`) and a tab each become one space, and other control characters and `U+FEFF` are removed. `max_length` counts what is left.
  - **The pointer, the composition's range, and the selection without focus** work as in [`TextArea`](./text-area.md): a drag ends when the button is no longer held, and an unfocused selection has half its opacity.
  - **Changing a mode while composing:** turning on `disabled`, `read_only`, or `masked` during a composition cancels it and restores the text from before it.
- **Password fields:**
  - the node's role is `Role::PasswordInput`;
  - its value is the bullets, never the text, because the adapters do not redact it;
  - no reveal button in this slice (`TODO(form-controls)`: a show/hide toggle with its icons).
- **Accessibility:**
  - `Role::TextInput` (or `PasswordInput`), named by the label, with the placeholder;
  - the description is the error, followed by the help when both exist. The adapters ignore `invalid`, `error_message`, and `described_by`, so the description is the channel that reaches screen readers today;
  - `Invalid::True` is also set while there is an error, for later adapters;
  - `Disabled` and `ReadOnly` as above.

### `NumberField`

A text field for a number, with decrement and increment buttons.

```rust
let size = cx.new(|cx| {
    NumberField::new(window, cx)
        .label("Font size")
        .range(6.0, 72.0)
        .step(1.0)
        .precision(0)
        .value(14.0)
});
// NumberFieldEvent::Changed(f64), NumberFieldEvent::Confirmed(f64)
```

- **The value** is an `f64`.
  - `.range(min, max)` bounds it; without a range it is unbounded.
  - `.step(s)` defaults to 1. `.large_step(s)` defaults to 10 steps.
  - `.precision(digits)` defaults to 0, an integer.
  - Stepped values are rounded to the precision, so stepping by 0.1 never shows `0.30000000000000004`.
  - The range's ends are rounded inward to the precision (a maximum of 1.2 at precision 0 is 1), so every value the field can reach is one it can show, and a button is disabled exactly at an end. A range that holds no value at the precision (0.1–0.2 at precision 0) makes the field disabled.
- **Typing is free.** Intermediate text (`""`, `"-"`, `"1."`) can be typed without the field fighting it.
  - **Committing:** on `enter` (also `Confirmed`) or when focus leaves, the text is parsed and clamped to the range. A valid number becomes the value; anything else reverts the text to the last value. A value set while text is being typed is replaced by the typed text when it commits.
  - **`commit(cx)`** commits the text being typed as `enter` does, without `Confirmed`, and returns the value: `Some(value)` when the text is a valid number (clamped and rounded) or unchanged, `None` when the text is not a number. Invalid text is left as typed and the value is unchanged, so a form can refuse to save and show the error. A form calls it before it reads `value()` from a button's click: a YARD button keeps the focus on mouse down, so clicking it does not commit the field.
  - **`value()`** is the committed value, never the text being typed.
  - **Changed:** `Changed` is emitted when the value changes, never per keystroke.
- **Stepping starts from the number being typed.** Keys, buttons, and accessibility `Increment` and `Decrement` step from the text being typed when it is a valid number (clamped and rounded), or else from the value. The result becomes the value and replaces the text, with one `Changed` when the value changes (13 typed over 14 committed, then `up`, gives 14 and no `Changed`). A step is a change, logged as `form-control-change`, not a commit: it opens no `number-field-commit` group. The buttons are disabled by the same number: at the maximum, typing 10 enables `+`. With 14 committed, typing 20 and pressing `up` gives 21.
- **`set_value` does not overwrite typing.** `set_value(v)` sets the committed value. It writes the field's text only when the text still equals the old formatted value; text that is being typed stays, and its commit on `enter` or blur wins over the value that was set meanwhile. `set_value` never emits `Changed`, and setting the same value does not notify.
- **Setters:** `set_label`, `set_help`, `set_range(Option<(f64, f64)>, cx)`, `set_step(f64, cx)`, and `set_large_step(f64, cx)`. A new range rounds its ends inward as `.range` does, keeps text being typed until it commits, clamps the committed value with one `Changed` if the value moved, and the `−` and `+` buttons follow it. The buttons' names follow a change of language.
- **Number format:** parsing and formatting use the locale's decimal separator (for example `,` in Vietnamese), in the field and its accessible value, with an optional sign. No grouping, no exponent, no expression; in a `,` locale a typed `.` is refused.
- **Keys** (in the `NumberField` context, through `yard_keymap`):
  - `up` and `down` step by `step`;
  - `pageup` and `pagedown` step by `large_step`;
  - every other key is the text input's. `home` and `end` stay caret movement, as WinUI and GTK do.
- **The buttons:** `−` and `+`, mouse and accessibility `Click` only, and not tab stops, as HTML, WinUI, and GTK have them. Each handles the accessibility `Click` itself, so it works also when the field is partly scrolled out of view.
  - Each is disabled at its end of the range.
  - The `−` is drawn as geometry, and the `+` is the bundled `Plus` icon.
- **The wheel** does not change the value, so scrolling a form never edits it.
- **Accessibility:**
  - `Role::SpinButton`, named by the label;
  - the value, minimum, maximum, and step as numbers, and the text as the value string;
  - the jump is the large step, and the description holds the error and help;
  - it handles `Increment`, `Decrement`, and `SetValue` with a number or a string, because VoiceOver sends the first two, and UIA and AT-SPI send the third.
- `disabled`, `read_only`, `help`, and `set_error` as for `TextField`.

### `Slider`

```rust
Slider::new("volume", "Volume", value)
    .range(0.0, 100.0)
    .step(1.0)
    .on_change(|value, window, cx| { /* live */ })
    .on_change_end(|value, window, cx| { /* commit */ })
```

- **The value:**
  - `.range(min, max)` defaults to 0–100.
  - `.step(s)` defaults to 1. Every value snaps to `min + k × step`, clamped, and the maximum is always reachable. From a maximum that is off the grid, one step down goes to the last grid point below it (0–10 with step 3: 10, then 9), for keys and accessibility alike. A value within a billionth of a step of a grid point counts as on it, so decimal steps never stop one rounding error short (0–0.9 with step 0.3: 0.9, then 0.6).
  - `.large_step(s)` defaults to 10 steps.
- **Bad ranges:** a range with `min >= max`, or any value that is not finite, draws the thumb at the start and is not interactive. It logs one `WARN` per slider id, never one per frame.
- **Keys:**
  - `right` and `up` increase by a step, `left` and `down` decrease;
  - `pageup` and `pagedown` move by the large step;
  - `home` goes to the minimum, `end` to the maximum;
  - `space` and `enter` do nothing.
- **Pointer:**
  - a press on the track jumps to that value and starts a drag;
  - the drag follows the pointer outside the track until release. A drag whose release was never seen (for example, released outside the window) ends at the first mouse move without the left button: it counts as a release at the last value, once, with `on_change_end`. A later release of the left button anywhere does nothing.
- **Events:**
  - `on_change` fires on every change: a drag move, a key, or an accessibility action;
  - `on_change_end` fires on release, or after a key or accessibility change.
- **Shape:** horizontal only in this slice. The caller shows the value if it wants to.
- **Accessibility:**
  - `Role::Slider`, named by the label;
  - the value, minimum, maximum, and step, the horizontal orientation, and the jump;
  - it handles `Increment`, `Decrement`, and `SetValue`.

## Strings

New built-in strings (the `−` and `+` buttons' names "Decrement" and "Increment") go in `crates/yard_ui/locales/en.json` and `vi.json`, read with `yard_i18n::t` inside `render`.

## Logging

Values the user enters can be private, so no group logs a text, a number the user typed, or a password.

| Group | When |
|---|---|
| `form-control-change{control, id}` | a user change to a checkbox, switch, radio group, number field, or slider, at `debug` |
| `text-field-limit{id}` | an input cut to fit `max_length`; `debug` with the byte lengths before and after |
| `number-field-commit{id}` | a commit; `debug` with `valid` and `clamped`, never the text |
| `form-control-a11y{control, action}` | an accessibility action handled by a control |

- **What is refused:** an action on a disabled control is a `trace`. A bad slider range is a `WARN` once.
- **Per frame:** drag moves and hover log only at `trace`.
- **Setters:** a setter that changes the label, help, range, or step logs at `trace`.
- **A lost release:** a slider drag that ends without a release logs `slider drag ended without a release` at `debug`, once.

## Tests

- **Every control:**
  - its role, name, description, and state on the node;
  - focus with `tab` and the ring after keyboard input;
  - `space` and `enter`;
  - disabled: no tab stop, no change, and `Disabled` on the node.
- **Checkbox:** each transition, including `Indeterminate` to `Checked`; label click.
- **Switch:** the existing tests still pass; the description, the visible label, and disabled.
- **Toggle-button group:**
  - one tab stop, entering on the selected option;
  - the four arrows with wrapping and skipping disabled options;
  - no report when clicking the selected option, and one report per change;
  - the node tree: group, options, position, size, toggled;
  - an option with an empty label: the `WARN` once;
  - the time picker's AM/PM tests, unchanged.
- **Radio group:**
  - entering on the checked option, and on the first enabled option with none checked;
  - the four arrows with wrapping and skipping disabled options;
  - no report when clicking the checked option;
  - toggled, position, and size on each option.
- **Text input and field:**
  - disabled, read-only (every refused path), and masked (bullets drawn, copy and cut refused, paste accepted, the accessibility value bullets, `PasswordInput`);
  - `max_length` on typing, paste with emoji and combining marks, IME commit, and accessibility writes; `set_text` not cut;
  - the error and help description;
  - label click focuses.
- **Number field:**
  - stepping with keys, buttons, and accessibility actions;
  - clamping at the range, and the buttons disabled at its ends;
  - rounding to the precision;
  - commit on `enter` and blur, with valid, clamped, invalid, and empty text;
  - stepping from typed text with a key, a button, and an accessibility action: one `Changed` with the typed number plus a step, and the buttons' disabled state following the typed number;
  - `commit(cx)` from a button's click in a real form: type, click Save, read the typed number; invalid text gives `None`, keeps the text and the value;
  - the wheel ignored.
- **Slider:**
  - snapping, including a range that is not a multiple of the step;
  - the keys;
  - a track press and a drag outside the track;
  - `on_change` and `on_change_end`;
  - accessibility actions;
  - a bad range.
- **Logging,** in a file of its own, run 20 times. No text or entered number appears in it.

### The test extension

`examples/form_controls_tour`. With `FORM_CONTROLS_TOUR=1`, it shows a card with:
- each control, enabled and disabled;
- a password field;
- a field with a length limit and a counter that the tour itself draws;
- a number field with a range and precision 1;
- a slider;
- under them, the last event of each.

A button toggles an error on the name field.

## Stages

- **New parts,** written in `crates/yard_ui/src/dev/` and promoted after review (`539e017`): `yard_ui/checkbox`, `yard_ui/radio_group`, `yard_ui/text_field`, `yard_ui/number_field`, `yard_ui/slider`.
- **`yard_ui/toggle_button_group`** (#165) is written in `crates/yard_ui/src/` as a production part and stamped after review, because the time picker, a production part, uses it.
- **Production parts changed,** stamped after review:
  - `yard_ui/switch`;
  - `yard_ui/text_input` (disabled, read-only, masked, length limit);
  - `yard_ui/toolbar` (`RovingKind::Radio`);
  - `yard_app/startup`, if the number field's keys bind there.

## Parts

- **A:** `Checkbox`, the `Switch` additions, and `RadioGroup`, with the roving change.
- **B:** the `TextInput` additions and `TextField`.
- **C:** `NumberField` and `Slider`.

## Not in this slice

- A password reveal button.
- A live character counter in the field.
- Suggestions while typing in a `TextInput`: done in [text-completion](./text-completion.md) (#85), `.completions(provider)`.
- Locale decimal separators (#74).
- Expressions in the number field.
- A vertical slider, tick marks, and a value tooltip.
- Auto-repeat on the stepper buttons.
- Form layout and validation helpers beyond one field's error.
- Exposing `Disabled` on `Button` and `IconButton` (they wrap Zed's `ButtonLike`; it stays `TODO(accessibility)`).
