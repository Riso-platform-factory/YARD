# Managed configuration tour

This tour exercises `managed-config` (#36): settings that an organization locks for everyone, read once at start.

In `cargo run -p yard dev` it is the **Managed configuration** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `MANAGED_CONFIG_TOUR` set, it runs as below, and the tour list does not claim the root. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Managed configuration". An unknown case logs a `WARN` and draws nothing.

Policies are read before any extension runs, so the tour cannot set them itself. In a `dev` build, `YARD_POLICY_FILE` points the startup at one of the files in `policies/` instead of the system's policy source. The tour never writes to the system's policy locations, and a production build ignores the variable.

## Running it

From the repository root:

```sh
YARD_POLICY_FILE=examples/managed_config_tour/policies/<case>.json MANAGED_CONFIG_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `locked` | Look at the card. Press **Open settings** and find the Theme and Network sections. Try to change the theme mode there, then press the card's **Change theme mode** button. Edit `settings.json` in `YARD_HOME/config` to set `theme.mode` to `light` and save. | The window is dark whatever the system appearance. The card lists the theme mode and the proxy as locked. In the settings editor, the Theme mode and Proxy rows show their value with "Managed by your organization", have no control to edit and no reset, and a screen reader reads that they are managed; the other rows in those sections can still be edited. The card's change is refused with "Managed by your organization". Editing the file does not change the theme. `managed-config-load{source=file}` with counts; the refused write is an `info`; no proxy host or value in any line. |
| `invalid` | Look at the card. | The card shows that `ThemeMode` was refused (an invalid value) and that one unknown policy name was refused, without its name, and that the proxy and automatic updates were applied. One `WARN` in `managed-config-load` with counts, in the lifecycle trace and in `<Name>.log`; no value or unknown name in any line. |
| `updates` | Look at the card. | The card shows automatic updates off by policy and that the updater did not start; the settings editor shows the Automatic updates row as managed. No `update-check` group in the lifecycle trace. |
