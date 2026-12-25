# date-pickers: date, time, and range pickers

<p><img src="../images/tours/date_pickers_tour.gif" alt="Date pickers: Open the bounded date picker, move to the next date and select it." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Date pickers</b>: Open the bounded date picker, move to the next date and select it.</sub></p>

A booking form asks for a date, a reminder for a time, a report for a range of days. YARD has text, number, and choice fields, but no picker, and a date typed as free text is ambiguous across languages. `date-pickers` adds `DatePicker`, `TimePicker`, and `DateRangePicker` to `yard_ui`, drawn by YARD the same way on every system and localized with `locale-formats`.

The research behind this contract is kept by the lead. Its sources:
- Zed at the pin, which has no picker (only timestamp display), and its popovers and icons, as design only (GPL);
- YARD's `TextField`, `NumberField` (spin button semantics), `Popover`, `Dropdown`, the focus ring, keyboard navigation, `ui-design-rules.md`, and `locale-formats` (ICU4X, the resolved language, civil `chrono` values);
- ICU4X 2.4 `WeekInformation` (first weekday and weekend) and date-time parts; CLDR week data and hour cycles;
- the WAI-ARIA date picker dialog and grid patterns, WinUI `CalendarDatePicker`, `CalendarView`, and `TimePicker`, AppKit `NSDatePicker`, Flutter and Compose pickers, HTML `input type=date` and `time`, Qt `QCalendarWidget`.

## The components

- `DatePicker::new(id, label, value: Option<NaiveDate>, constraints)`, `TimePicker::new(id, label, value: Option<NaiveTime>, constraints)`, `DateRangePicker::new(id, label, value: Option<DateRange>, constraints)`; each with `.disabled`, `.help`, and `.on_change`. They are controlled: the application owns the value.
- **Values are civil:** a Gregorian date (years 1 to 9999), a time to the minute, an inclusive range of dates; no time zone or instant is involved. An application may pass a "today" to mark it.
- **Constraints:** an inclusive minimum and maximum, a set of disabled dates, and "no weekends" (the language's weekend, from CLDR); for a time, an inclusive minimum and maximum, and "no weekends" only with the date it applies to. Reversed bounds or a value outside them is shown as invalid with its reason, never silently changed; a domain with nothing to choose says so.

## How they work

- **Date:** a field of segments in the language's order (day, month, year), and a button that opens a month calendar in a `Popover`. Choosing an enabled day commits it. Arrows move by day and week (also onto disabled days, which explain themselves but cannot be chosen), `home`/`end` to the week's first and last day, `pageup`/`pagedown` by month (with `shift`, by year), the day number kept within the month; previous and next month buttons stop at the bounds. **Clear** sets no value.
- **Time:** hour, minute, and AM/PM where the language uses a 12-hour clock; `up`/`down` step, `left`/`right` move between segments, digits type, `enter` commits, `escape` cancels. Impossible or out-of-bounds times are refused with a message, never wrapped or rounded. A step past a segment's end (`up` at minute 59) is refused like any bound, never clamped, and `enter` afterwards commits nothing new. The hour follows the language's own cycle from ICU, including 0–11 with AM/PM (h11) and 0–23 (h23). Clearing with the keyboard leaves focus on the first segment. Choosing AM or PM with the pointer (or the accessibility click) commits at once; changing it with the keys is a draft until `enter`. The AM/PM choice is a `ToggleButtonGroup` ([form controls](./form-controls.md)) with `arrows(false)`: it is drawn and announced as the group, and its keys stay the picker's segment keys. A time whose date falls on an excluded weekend is refused like any other bound (message, no commit, Clear still works), not disabled.
- **Range:** the first choice is the start, the second (on or after it) the end, with the span highlighted while moving; an earlier choice starts over. **Apply** is enabled only for a valid range: a range containing a disabled day (or a weekend, when excluded) is refused with its reason. When the chosen end is itself allowed and the refusal comes from a day between the ends, the reason names the range, never the day: "The range includes an unavailable date." / "Khoảng ngày có ngày không thể chọn." for a disabled day, "The range includes a weekend date." / "Khoảng ngày có ngày cuối tuần." for an excluded weekend; a chosen end that is not allowed keeps its own day's reason. The same range reason is shown when an invalid controlled value is opened. Apply makes one change; `escape`, clicking away, and leaving the calendar with `tab` discard the draft. The draft starts from the current value, and Apply is enabled only for a valid range that differs from it; when enabled, Apply is the calendar's second tab stop after the active day, so `tab` reaches it before leaving. `DateRange::new(start, end)` takes any pair; a reversed one is shown invalid, never swapped. Relaxing a constraint after a refusal keeps the chosen start but never completes the range by itself: the end must be chosen again. After an end is refused, the next choice starts a new range from that day, so a refusal never traps the user behind a blocked day. While moving, the candidate end and span are a preview: painted and named differently from a chosen range (never `selected`), with the chosen start still marked. Opening announces the current range (or its reason when invalid) together with the first hint.
- **Leaving the field commits:** when focus leaves a date or time field's segments (`tab`, a click elsewhere), a valid draft is committed as `enter` would commit it, with one `on_change`. An invalid draft is refused as `enter` would refuse it: it stays in the field with its reason shown and on the segment's accessible description, and the focus still goes where it was moved, never back to the field. `escape` still cancels. Moving between segments of the same field commits nothing. Three exceptions: opening the calendar discards the draft and commits nothing; after a step past a segment's end is refused, leaving commits nothing, as `enter` would; and an AM/PM changed with the keys is a draft like any other segment, so leaving commits it. The range picker's calendar draft is unchanged: clicking away or leaving with `tab` discards it.
- **Typing in segments:** digits only (ASCII and the language's own digits), each segment on its own; there is no parsing of a whole typed date.
- **Focus:** one tab stop in the calendar (two in the range picker when Apply is enabled); committing or `escape` returns focus to the field; the calendar is not modal, so `tab` leaves it for the next control after the picker (`shift-tab` the one before it), never a day of the closed calendar. A language change closes an open calendar.
- **Short windows:** the month header and the status stay in view; only the grid scrolls, and the active day is always revealed on opening and after each move.
- **Feedback stays true:** a refusal's message is recomputed against the current constraints (relaxing them clears it, without calling `on_change`); a refused segment keeps focus and carries the reason as its accessible description, announced politely once.
- **Localization:** month and weekday names, field order, hour cycle, the first day of the week, and the weekend come from ICU4X through `yard_i18n`, for the application's language (English starts on Sunday, Vietnamese on Monday).
- **Look:** YARD components and the raised frame, spacing and type from the scale, colours from the theme; today, selected, range ends and interior, disabled, hover, and focus all look different, and the selected mark stays under hover, press, and disabled; weekday names never cut to bytes, and the column headers use the language's short weekday names when the abbreviated ones would not fit a cell (Vietnamese `T2`…`CN` instead of `Thứ 2`); the full names stay the headers' accessible names. A left chevron is added to the icon set from Zed's.

## Accessibility

- The calendar is a named, non-modal dialog; the grid has rows, column headers with full weekday names, and cells named by their full date, with selected and disabled states and a reason for a disabled day. Focus is on the active day.
- A disabled button (Apply) carries its disabled state on its own accessibility node and offers no click action.
- Segments are spin buttons with their value, bounds, and increment, decrement, and set actions; AM/PM is a two-choice control.
- A polite status announces a new month, the first keyboard hint, and the range's state, with its text as both name and value (as toasts do).

## Logging

The components log as other `yard_ui` controls do: opening, committing, and refusing at `debug` with fixed kinds; navigation at `trace`. No date, time, or label appears in any line. Their tooltips use the private-label form, so no tooltip line names a day or button.

## Tests

- **Locale:** `en`, `vi`, and `fa-IR` (Saturday first, Friday weekend): order, names, first day, weekend, hour cycle, digits.
- **Date:** opening on the value, today, or the first allowed day; every key; month bounds; disabled days; clear; invalid constraints.
- **Time:** stepping, typing, the 12 and 24-hour clocks, noon and midnight, bounds, refusals, weekend with and without its date.
- **Leaving:** a valid draft commits on `tab` and on a click elsewhere, for date and time; an invalid one is refused there without taking the focus back; moving between segments, opening the calendar, and leaving after a refused step commit nothing; an AM/PM changed with the keys commits on leaving.
- **Range:** start, end, one-day range, restart, a blocked interior day and weekend, Apply, and every way of discarding.
- **Accessibility:** roles, names, values, states, actions, the status; focus return. The picker keeps a record of its accessibility tree only for tests: the record and the test hooks `debug_a11y_snapshot` and `dispatch_a11y_action` exist only with `yard_ui`'s `test-support` feature, so an application's frames do no work for them.
- **Look:** dark and light, narrow width, large UI font.

### The test extension

`examples/date_pickers_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Date pickers** tab, opened from the Tours list or with **Tours: Open Date pickers**; it does nothing until the tab is first selected, and `DATE_PICKERS_TOUR=<case>` opens the tab on that case at startup. Its language buttons change only the application's language in a fresh `YARD_HOME`.

| Case | What it shows |
|---|---|
| `date` | A date picker with a minimum and maximum, and one with no weekends; the value in a status line. |
| `time` | A time picker with bounds, in English (12-hour) and Vietnamese (24-hour). |
| `range` | A range picker with a disabled day inside the month and no weekends. |

## Stages

Done. `yard_ui/date_pickers` is production (promoted `5efdfd9`): the date picker and the calendar (part A, `0d4af73`), the time picker (part B, `e392807`), and the range picker (part C, `602096a`), with the fixes from running the tour (`941bf74`: a choice after a refused end starts a new range, short weekday headers; `978a501`: a refusal from a day between the ends names the range). Production parts changed and stamped after review: `yard_i18n/formats` (week information, field parts, and the compact weekday width), `yard_ui/icon` (Zed's left chevron), `yard_ui/button` (every disabled `Button` carries its disabled state on its own accessibility node, which also settles that part's old accessibility TODO), `yard_ui/popover` (an opt-in layout in which the content scrolls its own body and keeps its header in view), and the `yard_ui` locales. The tour is `7fc41a5` and stays in `app/yard/src/dev/review.rs`.

## Parts

- **A:** the date picker and the calendar.
- **B:** the time picker.
- **C:** the range picker.
- **D:** the tour.

## Not in this slice

- Other calendars, time zones, seconds, and ranges of times or across midnight.
- Parsing a whole typed date, several months shown at once, and year or decade views.
- A native picker of the system.
