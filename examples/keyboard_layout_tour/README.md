# Keyboard layout tour

This tour exercises `keyboard-layouts` (#35): default shortcuts written for the US layout and mapped to the current one, and a rebuild when the layout changes.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Keyboard layout** tab: open it from the Tours list, or with **Tours: Open Keyboard layout** in the command palette. It does nothing until its tab is first selected. `KEYBOARD_LAYOUT_TOUR=<case>` opens its tab on that case at startup.

## Running it

```sh
KEYBOARD_LAYOUT_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

It binds three shortcuts with `ext.bind_keys` in the `Shell` context:

| macOS | Windows and Linux | Action |
|---|---|---|
| `cmd-[` | `ctrl-[` | `keyboard_layout_tour::Bracket` |
| `cmd-shift-z` | `ctrl-shift-z` | `keyboard_layout_tour::ShiftZ` |
| `` ctrl-` `` | `` ctrl-` `` | `keyboard_layout_tour::Backtick` |

**The card shows:**
- the layout's id and name;
- the number of live bindings;
- the three shortcuts;
- the last action fired.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| US layout | Start the tour and press each shortcut. | "Last action" names it. Each press logs `keyboard-layout-tour-action{action}`. At startup the trace has `keyboard-layout{layout}` with the id, for example `com.apple.keylayout.US`. |
| Switch layout (macOS) | While it runs, switch the input source to German or French in the menu bar. | The card shows the new id and name. The trace has `keyboard-layout-change{layout}` and `bindings rebuilt{count}`, then `keyboard-layout-tour-layout{layout}`. The menus show their shortcuts as the new layout labels them. The shortcuts fire from the keys macOS assigns to them on that layout, which for punctuation is the layout's own key equivalent, for example `ö` for `[` on German. |
| Switch layout (Windows) | Switch with Win+Space. | The same groups. `ctrl-[` and `` ctrl-` `` fire from the keys at their US positions. `ctrl-shift-z` follows the layout's own `Z`, because GPUI maps only digits and punctuation to US positions. |
| Switch layout (Linux) | Switch layouts. | GPUI at the pinned revision has no Linux mapper, so the shortcuts match the typed character and no rebuild is logged. This is a known limit (`TODO(keyboard-layouts)`). |
| Back to US | Switch back. | On macOS and Windows, one more `keyboard-layout-change`, and the card shows the US layout again. On Linux, no change group fires. |
| Same layout | Select the layout already active. | No rebuild. The callback logs only at `trace`. |

Switching the layout changes a system setting. Do it on a machine where that is fine.
