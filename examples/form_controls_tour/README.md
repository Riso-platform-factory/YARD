# Form controls tour

This tour exercises `form-controls` (#56): `Checkbox`, the `Switch` additions, and `RadioGroup` (part A). Parts B and C add the text field, the number field, and the slider.

Without `FORM_CONTROLS_TOUR`, it does nothing.

## Running it

```sh
FORM_CONTROLS_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

## The card

- **Checkboxes:**
  - "Wrap lines" (unchecked);
  - "Include headings" (checked);
  - "Select all" (indeterminate);
  - "Locked" (disabled).
- **Switches:**
  - "Show whitespace", off, with its label drawn;
  - "Notifications", on, label-less as before;
  - "Sync disabled", on and disabled, with its label drawn.
- **Radio groups:**
  - "Appearance", vertical: Light (checked), Dark, and "Follow the system" (disabled);
  - "Density", horizontal: Comfortable and Compact, with none checked.
- **The last event,** under the controls.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| Checkbox click | Click each enabled checkbox, then click its label. | Unchecked becomes checked and back. "Select all" goes from indeterminate to checked. A label click toggles like the box. The last event names the new state. The trace has `form-control-change{control=checkbox, id=…}` at `debug`. |
| Checkbox keys | `tab` to a checkbox, then press `space`, then `enter`. | The ring appears only after `tab`. Each key toggles once. |
| Disabled | Click "Locked" and "Sync disabled", and `tab` through the card. | Nothing changes, and `tab` skips both. The trace has only `trace` lines for them. |
| Switch label | Click the drawn label "Show whitespace". | The switch toggles once, not twice. |
| Radio entry | `tab` into "Appearance", then into "Density". | Focus lands on "Light", the checked option. In "Density", with none checked, it lands on "Comfortable" without checking it. One more `tab` leaves each group. |
| Radio arrows | In "Appearance", press `down` and `up`, and `right` and `left`. | Each arrow moves and checks. "Follow the system" is skipped. From "Dark", `down` wraps to "Light". The last event names the option. In "Density", `left` and `right` and `up` and `down` all move. |
| Radio space | In "Density" with none checked, press `space`. | The focused option is checked. Clicking a checked option reports nothing. |
| Accessibility | Read the tree with VoiceOver or Accessibility Inspector. | Checkboxes are checkboxes with their names and states ("Select all" is mixed, though macOS reports it as checked: a known AccessKit limit). Switches are switches. Each radio option is a radio button, checked or not, "1 of 3" and so on, inside a radio group. Disabled controls are disabled. |

Turning on VoiceOver changes a system setting. Do it on a machine where that is fine.
