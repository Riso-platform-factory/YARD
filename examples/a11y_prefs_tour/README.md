# a11y_prefs_tour

A test extension for `a11y-preferences`. When `app/yard/src/dev/review.rs` lists it as `("a11y_prefs_tour", a11y_prefs_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Accessibility preferences** tab: open it from the Tours list, or with **Tours: Open Accessibility preferences** in the command palette. It does nothing until its tab is first selected. `A11Y_PREFS_TOUR=<case>` opens its tab on that case at startup. With `A11Y_PREFS_TOUR=on`, it shows the effective theme and preferences as text, muted and placeholder text, a text input, and a button that shows a toast, inside a bordered panel.

Use a fresh home: `YARD_HOME=/tmp/yard-a11y`. `YARD_LIFECYCLE=info,yard_ui=debug` shows `a11y-preferences{source}` with the detected values, and `a11y-apply`.

## Part A: high contrast

| Settings or action | What to look for |
|---|---|
| `{"theme": {"mode": "dark"}}` | One Dark, "High contrast · off" (on macOS with Increase Contrast off). The log shows the detected values: `high_contrast: Some(false)`, and `text_scale` unsupported. |
| Add `"accessibility": {"high_contrast": "on"}` | "Dark High Contrast": a black background, white borders, readable muted and placeholder text. One `color-snapshot`. `settings.json` is unchanged by the app. |
| Then `"mode": "light"` | "Light High Contrast"; the macOS title bar turns light (explicit mode). |
| Remove `accessibility` | Back to One Dark. |
| System Settings › Accessibility › Display › Increase Contrast, with `"high_contrast": "system"` | The same switch follows the system while the app runs. |

## Part B: reduced motion and text size

| Settings or action | What to look for |
|---|---|
| `"accessibility": {"reduce_motion": "on"}` | `a11y-apply{high_contrast=false, reduce_motion=true, text_scale=1.0}` at startup; "Reduced motion · on". |
| `Tab` into the text input and wait | The caret stays visible and does not blink (screenshots a second apart are identical). |
| "Show toast" | The toast appears at its final place and opacity at once, with no slide. |
| Remove `reduce_motion` | The caret blinks again; toasts slide in. |
| On Windows, Settings › Accessibility › Text size at 150% | Text in the app grows by 1.5; the title bar grows with it; `settings.json` keeps its `ui_font_size`. `"text_scale": "off"` ignores it. |
