# settings_tour

A test extension for the settings engine, `yard_settings`. When `app/yard/src/dev/review.rs` lists it as `("settings_tour", settings_tour::init)` among the extensions it passes to the startup, and `app/yard/Cargo.toml` depends on it as an optional dependency turned on by `dev`, `cargo run dev` loads it into the running app. Every feature it covers is in production. It is loaded by `app/yard/src/dev/review.rs` with the other tours. Its second extension, `settings_guest`, is listed as `("settings_guest", settings_tour::guest_init)`.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Settings** tab: open it from the Tours list, or with **Tours: Open Settings** in the command palette. It does nothing until its tab is first selected. `SETTINGS_TOUR=<case>` opens its tab on that case at startup. With a case, it declares a section of its own through its handle and places one card that shows the section's values, read from the engine while the card draws.

Its section:

| Key | Value | Default |
|---|---|---|
| `settings_tour` | `greeting` | `hello` |
| | `size` | `14` |
| | `enabled` | `true` |

Use a fresh home, so that the user's real files are never touched: `YARD_HOME=/tmp/yard-settings`.

## Feature 1: sections

| Command | What to look for |
|---|---|
| `cargo run dev` | Nothing from the tour. `settings-init` inside `app-init`, with `store created`. |
| `SETTINGS_TOUR=card cargo run dev` | One card: `settings_tour`, then `greeting: hello`, `size: 14`, `enabled: true`. In the trace, `settings-register{section=settings_tour}` inside `extension-init{extension=settings_tour}`, with `registered`. |
| `SETTINGS_TOUR=twice cargo run dev` | The second `settings-register{section=settings_tour}` fails (✗) with `section settings_tour is already registered`. The card still shows the defaults. |
| `SETTINGS_TOUR=other cargo run dev` | A `WARN` that the case is unknown, and an empty window. |

## Feature 2: user-file

The tour writes no file: write `config/settings.json` under the fresh home yourself, then start the tour.

| File `config/settings.json` | `SETTINGS_TOUR=card cargo run dev` shows |
|---|---|
| none | The defaults. `no settings file` in `settings-load{path}`, and `registered {from=defaults}`. |
| `{"settings_tour": {"greeting": "hi", "size": 20}}` | `greeting: hi`, `size: 20`, `enabled: true`. `loaded {sections=1}` and `registered {from=file}`. |
| `{"settings_tour": {"size": "big"}}` | The defaults. A `WARN` `section settings_tour cannot be read: …` inside `settings-register{section=settings_tour}`. |
| `not json` | The defaults. A `WARN` `the settings file cannot be read: …` inside `settings-load`. |
| `{"other": 1, "settings_tour": {"enabled": false}}` | `enabled: false`, and nothing about `other`. |

For example: `mkdir -p /tmp/yard-settings/config && echo '{"settings_tour": {"greeting": "hi", "size": 20}}' > /tmp/yard-settings/config/settings.json`.

## Feature 3: live-reload

The card observes its section, and draws again when the engine says it changed. Start `SETTINGS_TOUR=card cargo run dev` with no file, then edit `config/settings.json` under the fresh home while it runs:

| Edit | What to look for |
|---|---|
| Write `{"settings_tour": {"greeting": "hi"}}` | Within a second, `greeting: hi`. `changed {section=settings_tour}` in `settings-reload`, inside `settings-watch`. |
| Change it to `{"settings_tour": {"greeting": "hi"}, "other": 1}` | Nothing changes on the card. `reloaded {changed=0}`. |
| Write `not json` | The card keeps `hi`. One `WARN` that the file cannot be read. |
| Write `{"settings_tour": {"greeting": "hi", "size": "big"}}`, then change `other` in it twice | The card keeps its values. The `WARN` that the section cannot be read appears once. |
| Delete the file | The defaults. `changed {section=settings_tour}`. |

The trace gets no line for the checks themselves; they are at `trace`.

## Removing it

Remove it from the list of extensions in `app/yard/src/dev/review.rs` and from the dependencies and the `dev` feature in `app/yard/Cargo.toml`, and the app runs as it should without it.

## Feature 4: extension-sections

The tour declares its section with `ext.register_settings`, whose key must be the extension's name. A second extension of the tour, `settings_guest`, declares the same section type through its own handle when `SETTINGS_TOUR=guest`.

| Command | What to look for |
|---|---|
| `SETTINGS_TOUR=card cargo run dev` | The card with the three defaults, as before. `settings-register{section=settings_tour}` inside `extension-init{extension=settings_tour}`. |
| `SETTINGS_TOUR=guest cargo run dev` | The card, as with `card`. Inside `extension-init{extension=settings_guest}`, the `ERROR` `extension settings_guest cannot declare the section settings_tour`, and no second `settings-register`. |
| `SETTINGS_TOUR=twice cargo run dev` | As before: the second `settings-register{section=settings_tour}` fails with `section settings_tour is already registered`. |

## Feature 5: write

`SETTINGS_TOUR=write` shows the card as in `card`, with `size +1` under the values and `wrong type` in its own group, "Invalid write": `size +1` writes `size` as the shown value plus one, and `wrong type` writes `size` as the text `"big"`.

| Command and action | What to look for |
|---|---|
| `SETTINGS_TOUR=write cargo run dev`, click `size +1` | `size: 15` at once. `config/settings.json` is created with only `{"settings_tour": {"size": 15}}`. `settings-write{section=settings_tour, field=size}`, `written`, then `settings-reload` with `changed`. |
| Add `"theme": {"mode": "light"}` and a key `"x": 1` to the file by hand, then click `size +1` | `size: 16`. The file keeps `theme` and `x`, in their places. |
| Click `wrong type` | Nothing changes. The `ERROR` `section settings_tour cannot take size: …`. |
| Break the file by hand (delete a brace), then click `size +1` | The file is left as broken. The `WARN` `the settings file is not written: …`. The card keeps the last good value. |

## Feature 6: broken-file

`SETTINGS_TOUR=broken` shows the card as in `card`, with **Break settings.json** in its own group, "Broken settings file". The button writes `{`, a line `"a": ?`, and `}` to the tour's real `config/settings.json`: an error at line 2, column 8. Use a fresh home each time, for example `YARD_HOME=.temp/yard-settings-broken`.

| Command and action | What to look for |
|---|---|
| Write `not json` to `config/settings.json`, then `SETTINGS_TOUR=broken cargo run dev` | As soon as the window opens, one warning toast: `settings.json has an error at line 1, column 1. Your settings are not applied.`, with **Open file**. The card shows the defaults. The `WARN` `the settings file cannot be read: …` inside `settings-load`. |
| Start with no file, then click **Break settings.json** | Within a second, the toast `settings.json has an error at line 2, column 8. …`. |
| Click **Open file** on the toast | The file opens in the system's app for `.json` files. `external-open{kind=open}` with `handed off`. |
| Open Settings (Cmd+, or Ctrl+,) | At the top of every section, a warning: `settings.json has an error`, `Line 2, column 8. Your settings are not applied, and changes made here are not saved until the file is fixed.`, with **Open file**, and **Reset file** under it. |
| Change any setting on the page | It is refused with `Could not read settings.json.`; the file is unchanged. |
| Click **Reset file**, then **Cancel** | **Confirm reset**, **Cancel**, and `The current file is kept as a backup beside it.` appear, then go. Nothing changes on disk, and focus returns to **Reset file**. |
| Click **Reset file**, then **Confirm reset** | The warning and the toast go. `settings.json` holds `{}`, `settings.json.bak` holds the broken bytes, and a message says `settings.json was reset. The old file was kept as settings.json.bak.` Focus is on the section's entry in the Settings navigation. `settings-repair{kind=file}` with `backup written` and `written`; no line of it names a path or a file. |
| Click **Break settings.json** again, then reset again | The new backup is `settings.json.bak.2`; `settings.json.bak` is unchanged. |
| Break the file, fix it by hand in an editor, and save | Within a second, the warning and the toast go, and the file's values apply. |
| Break the file, click **Reset file**, fix the file by hand, then click **Confirm reset** | `settings.json no longer has an error. Nothing was changed.` No backup is written, and the file keeps what you wrote. |
| Make the folder read-only (`chmod 555 config`), break the file by hand first, then **Reset file** and **Confirm reset** (macOS and Linux) | `Could not reset settings.json.` The file is unchanged, no backup is left, focus stays on **Reset file**, and one `WARN` `the settings file could not be reset: …`. Restore the folder with `chmod 755 config`. |
| Choose Tiếng Việt as the language in Settings, then click **Break settings.json** | The app stays in Vietnamese (a broken file keeps the values in use), and the toast and the warning are in Vietnamese: `settings.json có lỗi ở dòng 2, cột 8. …`. |

## Feature 7: renamed-field

`size` was once called `text_size`: the tour's section lists `("text_size", "size")` in `Settings::FIELD_ALIASES` ([Renamed Fields](../../docs/src/settings.md#renamed-fields)). Use a fresh home each time, for example `YARD_HOME=.temp/yard-settings-renamed`, and write `config/settings.json` under it before you start:

```jsonc
{
  "settings_tour": {
    // the size of the card's text
    "text_size": 20,
    "greeting": "hi"
  }
}
```

| Command and action | What to look for |
|---|---|
| `SETTINGS_TOUR=write cargo run dev` | `greeting: hi`, `size: 20`. The file is unchanged. One `WARN` `section settings_tour field text_size was renamed to size` in the diagnostic log, and a `WARN` `deprecated settings field` inside `settings-register{section=settings_tour}` in the trace; no line shows `20`. |
| Click `size +1` | `size: 21`. In the file, `"text_size": 20` became `"size": 21` on the same line; the comment above it and `greeting` are kept. |
| Add `"text_size": 5` back to the section by hand, beside `"size": 21` | The card keeps `size: 21`: the current name wins. The trace has the `WARN` again; the diagnostic log has no second one. |

## Theme feature 6: user-themes

The tour carries Zed's Ayu theme file in `fixtures/ayu.json`, with its license and `NOTICE`, for the user to copy into the themes folder.

| Command and action | What to look for |
|---|---|
| Copy `fixtures/ayu.json` to `$YARD_HOME/config/themes/`, write `{"theme": {"mode": "dark", "dark": "Ayu Dark"}}`, `SETTINGS_TOUR=card cargo run dev` | The window in Ayu Dark from the first frame. `themes-load` with `theme file loaded {file=ayu.json, themes=3}`, `user themes loaded {count=3}`. |
| Change the setting to `{"theme": {"mode": "light", "light": "Ayu Light"}}` while it runs | The window switches. |
| Put a broken copy beside it, `broken.json`, and start again | The `WARN` names `broken.json`; Ayu still loads. |
| Remove the folder and start | `no themes folder`; One Dark, with the `WARN` that the named theme is not registered. |

## Theme feature 7: theme-list

`SETTINGS_TOUR=themes` shows the registered themes as a list: a header `Themes`, one item per theme with its appearance at the end, dark themes first, the active theme selected. A click chooses the theme, as Zed's theme selector does.

| Command and action | What to look for |
|---|---|
| `SETTINGS_TOUR=themes cargo run dev` | The list, dark themes first: One Dark selected. |
| Click `One Light` | The window turns light at once, and `One Light` is selected. `settings.json` holds `"light": "One Light"` and `"mode": "light"`. `theme-choose{name=One Light}` with `settings-write` inside it. |
| Copy `fixtures/ayu.json` to `config/themes/`, start again, click `Ayu Mirage` | The Ayu themes are in the list; the window turns Ayu Mirage; the file holds `"dark": "Ayu Mirage"` and `"mode": "dark"`. |
| Set `"mode": "system"` by hand, then click a theme of the system's appearance | `mode` stays `system`. |
