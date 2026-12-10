# Icon set tour

This tour exercises `icon-set` (#64): Lucide's icons as built-in `yard.*` icons beside Zed's.

Without `ICON_SET_TOUR` it does nothing. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Built-in icons". An unknown case logs a `WARN` and draws nothing.

It touches no file and changes no setting.

## Running it

```sh
ICON_SET_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

Switch the theme between One Dark and One Light in the settings to see both.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `compare` | Look at each row, in the light and the dark theme. | Each row pairs a Zed icon with a Lucide icon (Plus beside Calendar, Check beside Search, Close beside Folder, Info beside Settings, Warning beside Database, Person beside Bell) at 12, 16, and 48 px and in the default, muted, accent, and warning colors. Lucide's strokes are as thin as Zed's and its shapes the same size; none looks heavier, larger, or blurred. |
| `gallery` | Type in the search field (for example `arrow`, `clock`, `zzz`), change the size and the color, scroll, and click an icon. | All 2,159 built-in icons in a grid that scrolls smoothly; the status line says how many match ("12 of 2,159"); clicking one shows its id (`yard.clock_4`) and `IconName` (`Clock4`). A search with no match says so. `icon-set-tour-filter` logs the number of matches, never the search text. |
