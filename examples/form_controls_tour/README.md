# Form controls tour

This tour exercises `form-controls` (#56): `Checkbox`, the `Switch` additions, and `RadioGroup` (part A), `TextField` with `TextInput`'s new modes (part B), and `NumberField` and `Slider` (part C).

In `cargo run -p yard dev` it is the **Form controls** tab: open it from the Tours list, or with **Tours: Open Form controls** in the command palette. It does nothing until its tab is first selected. `FORM_CONTROLS_TOUR=<case>` opens its tab on that case at startup.

## Running it

```sh
FORM_CONTROLS_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

## The card

The card follows the tour card template (`docs/src/development/ui-design-rules.md`): the title "Form controls", then four groups, each with a section heading and its own status line ("No changes yet" until a control in the group changes). When the card is taller than the window it scrolls, and `tab` brings the focused control's whole group into view.

- **Choices:**
  - checkboxes "Wrap lines" (unchecked) and "Include headings" (checked);
  - the switch "Show whitespace", off, with its label drawn;
  - "Appearance", vertical: Light (checked), Dark, and "Follow the system" (disabled);
  - "Density", horizontal: Comfortable and Compact, with none checked.
- **Text fields:**
  - "Name", with a placeholder and help, and a button "Toggle required error" under it;
  - "Password", masked;
  - "Code", limited to 6 characters, with a counter the tour draws under it.
- **Numbers and sliders:**
  - "Font size", 6–72, step 1, starting at 14;
  - "Line height", 1.0–3.0, step 0.1, one decimal, starting at 1.5;
  - "Volume", a slider from 0 to 100 starting at 50, with its value drawn by the tour above it.
- **State fixtures:**
  - "Select all" (indeterminate), "Locked" (disabled);
  - "Notifications", a switch on and label-less;
  - "Sync disabled", on and disabled, with its label drawn;
  - "Read-only", holding "You can select and copy this", and "Disabled", holding "Unavailable";
  - "Disabled slider", at 25.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| Checkbox click | Click each enabled checkbox, then click its label. | Unchecked becomes checked and back. "Select all" goes from indeterminate to checked. A label click toggles like the box. The group's status line names the new state. The trace has `form-control-change{control=checkbox, id=…}` at `debug`. |
| Checkbox keys | `tab` to a checkbox, then press `space`, then `enter`. | The ring appears only after `tab`. Each key toggles once. |
| Disabled | Click "Locked" and "Sync disabled", and `tab` through the card. | Nothing changes, and `tab` skips both. The trace has only `trace` lines for them. |
| Switch label | Click the drawn label "Show whitespace". | The switch toggles once, not twice. |
| Radio entry | `tab` into "Appearance", then into "Density". | Focus lands on "Light", the checked option. In "Density", with none checked, it lands on "Comfortable" without checking it. One more `tab` leaves each group. |
| Radio arrows | In "Appearance", press `down` and `up`, and `right` and `left`. | Each arrow moves and checks. "Follow the system" is skipped. From "Dark", `down` wraps to "Light". The group's status line names the option. In "Density", `left` and `right` and `up` and `down` all move. |
| Radio space | In "Density" with none checked, press `space`. | The focused option is checked. Clicking a checked option reports nothing. |
| Text field error | Press "Toggle required error", then press it again. | The border of "Name" turns the error color and "Required" replaces the help. The second press restores the help. |
| Label focus | Click the label "Name". | The input is focused, with its ring after keyboard input only. |
| Password | Type into "Password", select all, copy, and paste somewhere else. Then paste text into it. | Bullets are drawn, one per character, also for an emoji. Copy and cut do nothing; paste inserts. The accessibility value is bullets. No log line holds what was typed. |
| Length limit | Type 8 characters into "Code", then paste `🇻🇳👨‍👩‍👧abc`. | Typing stops at 6 and the counter reads 6/6. A paste is cut to fit, never inside an emoji. The trace has `text-field-limit{id=…}` with byte lengths, not the text. |
| Read-only and disabled | Select and copy in "Read-only", then try to type, paste, and cut. Click and `tab` to "Disabled". | "Read-only" selects and copies, and changes nothing. "Disabled" takes no focus and no input. |
| Number keys | Focus "Font size" and press `up`, `down`, `pageup`, `pagedown`. Then `home` and `end`. | The value steps by 1 and by 10, and stops at 6 and 72, where the `−` or `+` button turns disabled. `home` and `end` move the caret only. `tab` skips the two buttons. |
| Number typing | In "Line height", type `2.` then `5` and press `enter`. Then type `abc`, `1,5`, and `9`, each followed by `tab`. | `2.` stays as typed, then `enter` commits 2.5 and the group's status line says so. `abc` and `1,5` revert to the last value. `9` clamps to 3.0. The trace has `number-field-commit{id=…}` with `valid` and `clamped`, never the text. |
| Number steps | In "Line height", type `1` and press `enter`, then press `up` three times. | The field shows 1.1, 1.2, 1.3, never a long fraction such as 1.3000000000000003. |
| Number wheel | Scroll over "Font size", focused and not. | The value does not change; the card scrolls. |
| Slider keys | `tab` to "Volume", then press `right`, `left`, `pageup`, `pagedown`, `home`, `end`, `space`. | The value moves by 1, by 10, and to 0 and 100. `space` does nothing. The group's status line alternates "changed" and "committed". |
| Slider drag | Press on the track, drag past the right end and back, and release outside. | The thumb follows, stops at 100 outside the track, and one "committed" event comes on release. Drag moves log only at `trace`. |
| Slider disabled | Click and drag "Disabled slider", and `tab` through. | Nothing moves, and `tab` skips it. |
| Accessibility | Read the tree with VoiceOver or Accessibility Inspector. | Checkboxes are checkboxes with their names and states ("Select all" is mixed, though macOS reports it as checked: a known AccessKit limit). Switches are switches. Each radio option is a radio button, checked or not, "1 of 3" and so on, inside a radio group. Number fields are spin buttons with their value, minimum, maximum, and step; VoiceOver's increment and decrement step them. The slider is a slider with its value and range. Disabled controls are disabled. |

Turning on VoiceOver changes a system setting. Do it on a machine where that is fine.
