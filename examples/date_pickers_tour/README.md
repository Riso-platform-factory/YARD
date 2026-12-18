# Date pickers tour

This tour exercises `date-pickers` (#75): the date picker (part A), the time picker (part B), and the range picker (part C).

In `cargo run -p yard dev` it is the **Date pickers** tab: open it from the Tours list, or with **Tours: Open Date pickers** in the command palette. It does nothing until its tab is first selected. `DATE_PICKERS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Date pickers". An unknown case logs a `WARN` and draws nothing.

Its English and Tiếng Việt buttons change only the application's language setting in the fresh `YARD_HOME`. It never touches the system's clock, zone, or language.

## Running it

```sh
DATE_PICKERS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `date` | Open the first picker (bounded to 1–28 February 2028) and move with the arrow keys, `home`, `end`, `pageup`, `pagedown`; try a day past the bounds; choose one. Open the second (no weekends) and try a Saturday. Press Tiếng Việt and open again. | The calendar opens on the value; keys move as the contract says; days out of bounds and weekends explain themselves and cannot be chosen; the month buttons stop at the bounds; the status line shows the chosen date. In Vietnamese the week starts on Monday and the names change. `picker-open`, `picker-commit`, `picker-refuse` with fixed kinds; no date in any line. |
| `time` | Step the hour and minute with `up` and `down`, type digits, step past 23:59 or the bounds, switch AM and PM. Press Tiếng Việt. | English shows a 12-hour clock with AM/PM; Vietnamese a 24-hour clock. Steps past an end are refused with a message, never wrapped. `picker-commit{kind=time}`; no time in any line. |
| `range` | Choose a start, then an end across the disabled day (refused), then a valid end; press Apply. Start another and press `escape`. | The span is previewed while moving, the disabled day explains the refusal, Apply is enabled only for a valid range and commits once; `escape` discards the draft. The status line shows the applied range. |
