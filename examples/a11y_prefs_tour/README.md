# a11y_prefs_tour

A test extension for `a11y-preferences`. When `app/yard/src/dev/review.rs` lists it as `("a11y_prefs_tour", a11y_prefs_tour::init)`, `cargo run -p yard dev` loads it into the running app.

Without `A11Y_PREFS_TOUR` it does nothing, so a plain `cargo run -p yard dev` shows only what the app really does. With `A11Y_PREFS_TOUR=on`, it shows the effective theme and preferences as text, muted and placeholder text, a text input, and a button that shows a toast, inside a bordered panel.

Use a fresh home: `YARD_HOME=/tmp/yard-a11y`. `YARD_LIFECYCLE=info,yard_ui=debug` shows `a11y-preferences{source}` with the detected values, and `a11y-apply`.

## Part A: high contrast

| Settings or action | What to look for |
|---|---|
| `{"theme": {"mode": "dark"}}` | One Dark, "High contrast · off" (on macOS with Increase Contrast off). The log shows the detected values: `high_contrast: Some(false)`, and `text_scale` unsupported. |
| Add `"accessibility": {"high_contrast": "on"}` | "Dark High Contrast": a black background, white borders, readable muted and placeholder text. One `color-snapshot`. `settings.json` is unchanged by the app. |
| Then `"mode": "light"` | "Light High Contrast"; the macOS title bar turns light (explicit mode). |
| Remove `accessibility` | Back to One Dark. |
| System Settings › Accessibility › Display › Increase Contrast, with `"high_contrast": "system"` | The same switch follows the system while the app runs. |
