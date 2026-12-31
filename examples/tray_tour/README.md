# Tray tour

From the repository root, run `TRAY_TOUR=1 cargo run dev`. In PowerShell, run `$env:TRAY_TOUR = '1'; cargo run dev`.

In `cargo run -p yard dev` it is the **System tray** tab: open it from the Tours list, or with **Tours: Open System tray** in the command palette. It does nothing until its tab is first selected. `TRAY_TOUR=<case>` opens its tab on that case at startup.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

| Action | Expected result |
| --- | --- |
| Click **Show tray** | A diamond appears in the system tray, and the card shows **Tray shown**. Hover to see **YARD tray tour** when the desktop supports tooltips. |
| Choose **Say hello**, then **More → Inner** | Each selection increments its counter and updates the result line. Try with another app focused as well. |
| Click **Change menu** | The tooltip becomes **YARD tray tour updated**. Select **Again** and look for it on the result line. |
| Choose **New Window** | YARD opens another window. |
| Click **Invalid icon** while the tray is showing | The result displays **InvalidIcon · tray icon is not a valid PNG** and the existing tray stays usable. |
| Click **Remove tray**, then **Show tray** | The icon disappears, then returns with the original menu. |
| Choose **Quit** while the icon is visible | The app quits and removes the icon. |

## System checks

- **macOS** · Try both light and dark menu bars. The diamond uses the system's template colour at 18 points high. Clicking opens the menu.
- **Windows** · Left-click to increment **Activations** and right-click to open the menu. Restart Windows Explorer while the icon is showing and check that the icon and menu return. Check the icon at different display scaling settings.
- **Linux** · On KDE and on GNOME with the AppIndicator extension enabled, open the tray context menu and exercise the actions. A primary activation request increments **Activations**. On GNOME without AppIndicator, the card shows **Waiting for a tray**; enable the extension, and the diamond appears and the card shows **Tray shown**. Restart the panel and check that the icon comes back with the menu set last.

The lifecycle trace includes `tray-tour-init` when the tour is enabled, along with the tray groups for each attempted operation.
