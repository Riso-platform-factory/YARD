# locale-formats: numbers, dates, times, relative times, and lists in the user's language

<p><img src="../images/tours/locale_formats_tour.gif" alt="Locale formats: Switch the number, date and currency examples to Vietnamese and back to English." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Locale formats</b>: Switch the number, date and currency examples to Vietnamese and back to English.</sub></p>

An application shows `1.234.567` to a Vietnamese user and `1,234,567` to an English one, writes dates in the order its language expects, says "3 phút trước", and joins "A, B và C". YARD translates strings, but a number, a date, or a list is still formatted by hand. `locale-formats` adds formatters to `yard_i18n` with ICU4X, and a language list with endonyms to the settings editor.

The research behind this contract is kept by the lead. Its sources:
- YARD's `yard_i18n` (catalogs, `t`, the resolved language, plurals with `icu_plurals`), the settings editor's Language section, and `i18n.md`;
- Zed at the pin, which formats with `chrono` and has no locale formatting, as design only (GPL);
- ICU4X 2.4 (`icu_decimal`, `icu_datetime`, `icu_calendar`, `icu_list`, `icu_locale_core`, `icu_plurals`, `fixed_decimal`, and `icu_experimental` for relative times; Unicode-3.0), its compiled data and blob providers; `chrono` 0.4 (already locked) for the local time zone;
- ECMA-402 `Intl`, Flutter `intl`, Qt `QLocale`, .NET `CultureInfo`.

## Which language formats

The application's resolved language, the same one `t` uses: what the user chose in settings, or the system's language. The system's regional formats, a separate region setting, and the time zone are not changed or read for this beyond the local time zone below. A separate regional format setting is left for later.

## The formatters

Each takes `cx` (to read the resolved language) and returns a `SharedString`; a pure form takes an explicit locale for tests and code outside the UI.

| Formatter | What it does |
|---|---|
| `format_number(cx, value)` | integers and fixed-scale decimals, with the language's grouping and decimal separator; no currency, unit, parsing, or rounding policy |
| `format_date(cx, date, length)` | a Gregorian date, `Short`, `Medium`, or `Long` |
| `format_time(cx, time, length)` | `Short` (hours and minutes) or `Medium` (with seconds); the language chooses the 12 or 24 hour clock |
| `format_date_time(cx, value, length)` | date and time together, in the three lengths |
| `format_relative(cx, target, reference)` | "3 minutes ago", "in 2 hours": the largest whole unit among seconds, minutes, hours, days, and weeks; "now" under one second |
| `format_relative_amount(cx, amount, unit)` | the same for months and years when the caller knows the calendar amount |
| `format_list(cx, items)` | "A, B, and C" with the language's conjunction; empty and single lists as they are |

- **Time:** dates and times are civil values (`chrono`'s `NaiveDate`, `NaiveTime`, `NaiveDateTime`); converting an instant to local time uses `chrono::Local` at that instant, at the application's edge, so summer and winter offsets are right. Relative times compare instants.
- **Data:** ICU4X's compiled data, linked into the binary; the size it adds is measured in review on a stripped release build. Relative times use `icu_experimental` behind a private wrapper, so the public API does not change if it does.
- **Caching:** formatters are built on first use for the resolved language and kept per kind and length, in a cache that `yard_i18n::init` installs in the `App` (the formatters take `&App`, like `t`; before `init` they still format, building each time, with the warning still once per language and kind); a change of language replaces them. Values and results are never cached. The pure forms with an explicit locale build each time and keep their own once-per-language-and-kind warning.
- **Range:** every date `chrono` can hold is formatted by ICU (converted through its day number), including years beyond ±9999; the plain form is only for a formatter that cannot be built.
- **Fallback:** ICU's own locale fallback first; if a formatter cannot be built, the language's parents and English; if even that fails, a plain form (digits, ISO date and time, a number with a unit, items joined by commas) and one `WARN`.

## The language list in settings

- The Language section's dropdown lists **Follow system** (localized) and each language that has a catalog, by its own name (**English**, **Tiếng Việt**), sorted by that name. Applications give endonyms for their own languages, in their catalog under the reserved key `"@language"` (for example `"@language": "Tiếng Việt"`); a language without one shows its tag. A catalog registered while the list is open appears the next time it opens. The application's own catalog (`app`) gives the name first, then YARD's, then other extensions' in namespace order. Names are sorted case- and accent-insensitively (`Éwé` before `Zulu`), ties by tag. Two languages with the same name show their tags (`English (en-GB)`, `English (en-US)`) in the row and its accessible name.
- **Follow system** always resets `language.locale`, even when it already looks selected (an explicit `null` is removed). A blank or whitespace configured tag is kept and shown as "Empty language tag" with the English fallback note.
- The Language choice uses the settings row layout: the label and help on the leading side and the dropdown on the trailing side, stacked at narrow widths.
- A configured tag that is not in the list still shows as selected (with a note when it falls back to English); opening the editor never rewrites it.
- Choosing writes `language.locale` as today; **Follow system** resets it.

## Logging

| Group | When |
|---|---|
| `locale-formatter-init{kind, style}` | a formatter is built on a cache miss; a fallback is one `WARN` per language and kind |
| `settings-editor-change{section, field}` | the language is changed (as today) |

Formatting itself logs at `trace` with the kind and whether the cache was hit. No value, date, time, zone, list item, result, or configured tag appears in any line; the existing `locale-apply` group stops logging the raw configured tag and logs the resolution's fixed status instead.

## Tests

- **Formatters:** fixed `en`, `en-GB`, and `vi`: signed and large numbers, trailing zeros, every length, 12 and 24 hour clocks, a leap day, a UTC instant on another local day, lists of zero to three items, relative times past, future, zero, and at each unit boundary; a fixed clock and a fixed offset; one build per kind and length, rebuilt after a language change; the fallback and the plain form through an injected failing provider.
- **Settings:** with `TestApp`, fixture catalogs, and a temporary settings file: the list and its order, choosing each language and Follow system from the keyboard, the bytes written, a custom tag kept, a catalog registered late, labels and formatted values redrawn.
- **Logging,** in a file of its own, run 20 times, with planted values and tags that must not appear, including through `locale-apply`.

### The test extension

`examples/locale_formats_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Locale formats** tab, opened from the Tours list or with **Tours: Open Locale formats**; it does nothing until the tab is first selected, and `LOCALE_FORMATS_TOUR=<case>` opens the tab on that case at startup. Its buttons change only the application's language setting in a fresh `YARD_HOME`, never the system's language, region, or time zone.

| Case | What it shows |
|---|---|
| `formats` | `1234567`, `1234567.50`, a date in three lengths, a time in two, date and time in three, three relative times, and the list A, B, C, with buttons for English and Tiếng Việt that redraw everything in place. |
| `settings` | The settings editor's Language list with its endonyms and Follow system. |

## Stages

Done. `yard_i18n/formats` (the formatters, their cache, and the fallback) was written in `src/dev/` and promoted (`ac923d8`); its ICU crates are normal dependencies of `yard_i18n`. The production parts it changed were stamped after review: `yard_i18n/catalog` (endonyms under `"@language"`, the `locale-apply` status, lookups that never name the active language), `settings_editor/editor` (the Language dropdown), and the `yard_i18n` and `settings_editor` locales. The tour found a `yard_settings` watcher bug, fixed in `7943a8d`.

## Parts

- **A:** the formatters and their cache.
- **B:** the Language list.
- **C:** the tour.

## Not in this slice

- Currency, percent, units, compact numbers, custom patterns, and parsing.
- Date pickers (#75), other calendars, named time zones, and a regional format setting separate from the language.
- Names for arbitrary languages beyond those with catalogs.
