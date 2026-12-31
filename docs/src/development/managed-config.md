# managed-config: settings locked by the organization

<p><img src="../images/tours/managed_config_tour.gif" alt="Managed configuration tour: Inspect the locked policy values and open Settings to see the managed fields" width="960" /></p>
<p><sub><code>MANAGED_CONFIG_TOUR=locked cargo run -p yard dev</code>: Inspect the locked policy values and open Settings to see the managed fields.</sub></p>

An organization that deploys an application sets some of its settings for everyone (the proxy, automatic updates, the theme) and keeps users from changing them. Chrome, Edge, Firefox, and VS Code read such policies from MDM on macOS, the registry on Windows, and a root-owned JSON file on Linux. YARD has only the user's `settings.json`. `managed-config` adds a read-only policy layer that overrides and locks a declared list of settings, and shows the lock in the settings editor.

The research behind this contract is kept by the lead. Its sources:
- YARD's `yard_settings` (sections, the watcher, writes and resets, the schema), the settings editor, `theme`, `network.proxy` and the HTTP client, the updater, and `yard_product` (identifier and file name);
- Zed's settings layers and its organization-locked edit-prediction setting, as design only (GPL);
- Chrome, Edge, Firefox, and VS Code enterprise policies; macOS `CFPreferencesCopyAppValue` and `CFPreferencesAppValueIsForced` with configuration profiles; Windows policy keys and ADMX/ADML; Linux `policies.json` conventions.

## This slice

A first, partial delivery of the roadmap row: three settings, read at start, with a lock in the editor. A locked update channel waits for the release channels (#5, #6) and a telemetry policy for telemetry (#16); live refresh of policies waits for a later slice.

## The policies

| Policy name | Setting | Value |
|---|---|---|
| `ThemeMode` | `theme.mode` | `system`, `dark`, or `light` |
| `ProxyUrl` | `network.proxy` | a proxy URL valid for the HTTP client, without user name or password. No exception applies to it, neither `network.no_proxy` nor `NO_PROXY` |
| `AutomaticUpdates` | `updates.automatic` (new, default on) | a boolean; off stops the updater from starting; on cannot enable updates where the build or the system has none |

- Only these names are read; an unknown name or an invalid value is refused on its own, without affecting the others. Arrays, objects, extension settings, and arbitrary keys cannot be locked.
- **Order:** defaults, then the user's valid value, then the policy. A broken user file or section never removes a policy. When the policy is gone at the next start, the user's own choice shows again. The user's saved value of a locked field, even an invalid one, never affects the other fields of that section: they still follow the user's file, and they can still be written and reset; the policy value is never written into the user's file.

## Where policies are read

The locations come from the product's identifier and file name, never from a hard-coded name.

- **macOS:** forced values from configuration profiles (MDM), through `CFPreferencesAppValueIsForced` and `CFPreferencesCopyAppValue` for the bundle identifier; YARD does not read the private `/Library/Managed Preferences` layout.
- **Windows:** `HKLM\SOFTWARE\Policies\<vendor>\<product>` from the identifier (`vn.risotech.yard` → `vn.risotech\yard`), machine only, in the 64-bit view; strings as `REG_SZ` without expansion, booleans as `REG_DWORD` 0 or 1; values of bounded size.
- **Linux:** `/etc/<file name>/policies.json`, a JSON object `{ "policies": { … } }`, read only if the file and its folder are owned by root and not writable by others, without following symlinks, with a size limit.
- A missing source is normal; an unreadable one is a `WARN`, and the application starts with ordinary settings.
- **At start only:** the policies are read once, before the first setting is used; the user's file still reloads live under them.
- An operator page (`docs/src/building/managed-config.md`) gives an example for each system. An ADMX template is left for later.

## In the application

- `yard_settings::is_managed(cx, section, field)`; the settings editor's sections carry the lock.
- Writes and resets of a locked field are refused (`WriteRefusal::Managed`) before the file is touched, from the editor, theme pickers, and any caller. An outside edit of the user's file changes the saved choice, not the value in effect.
- The editor shows the value in effect, read-only, with "Managed by your organization" (localized and read by screen readers), and no edit or reset for that row; the rest stay editable. The value reads as the editor's own words for it (a switch as On or Off, a choice as its option label), not as stored text. For assistive technology the row is a group named by the field, described "Managed by your organization", holding one text node with the value, so every system reads the value (a group's own value is not read on Linux).

## Logging

| Group | When |
|---|---|
| `managed-config-load{source}` | the policies are read at start; counts and fixed outcomes; a missing source at `debug`; an unreadable source or refused entries one `WARN` line, logged once to the diagnostic log and shown in the lifecycle group, with counts and fixed outcomes only |

A refused write is an `info`. Known policy names may appear; values, unknown names, paths, user and machine names, proxy hosts, and raw errors never do. `http-configure` and `theme-apply` stop logging values that come from a policy.

## Tests

- **Policies:** each name and value, invalid values and unknown names refused alone, the order of layers, a broken user file, removal at the next start, `updates.automatic` keeping the updater from starting.
- **Readers,** with fakes and fixtures (no test writes to `/Library`, `HKLM`, or `/etc`): CFPreferences values and the forced flag, registry types and sizes, Linux ownership and modes through a fake root, symlinks, a FIFO, a large file; on the system runners, one real read of each.
- **Editor:** the lock shown and read, edit and reset gone, a refused write from another caller, other rows still editable.
- **Logging,** run 20 times, with a planted proxy URL that must not appear.

### The test extension

`examples/managed_config_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Managed configuration** tab, with a **Run in its own window** button per case; with `MANAGED_CONFIG_TOUR` set it runs as below. It never writes to the system's policy locations.

Policies are read at start, before any extension runs, so the tour's policies come in through the startup: in a `dev` build only, `<NAME>_POLICY_FILE` (named from the product, as `<NAME>_HOME` is) points at a JSON file of the Linux shape (`{ "policies": { … } }`), read as a source of its own (`managed-config-load{source=file}`) instead of the system's, without the ownership checks, which are the system reader's. A production build has no such source. The tour ships one file per case in `examples/managed_config_tour/policies/`, and its README runs each case with `YARD_POLICY_FILE=examples/managed_config_tour/policies/<case>.json MANAGED_CONFIG_TOUR=<case>` and a fresh `YARD_HOME`.

| Case | What it shows |
|---|---|
| `locked` | A locked theme and proxy, the settings editor's managed rows, and a refused change. |
| `invalid` | An invalid value and an unknown name refused, the rest applied. |
| `updates` | `AutomaticUpdates` off: the updater does not start. |

## Stages

- **New part,** in production: `yard_settings/policy` (the list, the layer, the readers). The `<NAME>_POLICY_FILE` source stays in `yard_app`'s `dev/`.
- **Production parts changed:** `yard_settings/sections` and `yard_settings/write` (the overlay and the refusal), `yard_settings/schema` (a refused reset of a locked field logs at `info`), `settings_editor/editor` (the managed row, values read as the editor's words), `yard_ui/modal_layer` (`ModalView::on_hide`), `yard_update/check` (`updates.automatic`), `yard_http/client` and `yard_ui/theme_setting` (not logging policy values), `yard_app/startup` (reading at start), and the locales.

## Parts

- **A:** the list, the layer, and the refusals, with a fake source.
- **B:** the three readers, and reading them at start (`yard_app/startup`, the HTTP client and `UpdateSettings` wired).
- **C:** the editor's locked rows, the `dev` policy file, and the tour.

## Not in this slice

- Live refresh, recommended (unlocked) defaults, more policies, the update channel, telemetry, and ADMX templates.
- Policies per user on Windows, and reading MDM files directly.
