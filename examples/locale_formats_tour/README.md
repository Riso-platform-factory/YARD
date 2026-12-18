# Locale formats tour

This tour exercises `locale-formats` (#74): the formatters (part A) and the language list in settings (part B).

In `cargo run -p yard dev` it is the **Locale formats** tab: open it from the Tours list, or with **Tours: Open Locale formats** in the command palette. It does nothing until its tab is first selected. `LOCALE_FORMATS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Locale formats". An unknown case logs a `WARN` and draws nothing.

Its buttons change only the application's language setting in the fresh `YARD_HOME`; it never changes the system's language, region, or time zone.

## Running it

```sh
LOCALE_FORMATS_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `formats` | Look at the card, then press "English" and "Tiếng Việt" a few times. | `1234567` and `1234567.50` with the language's grouping and decimal separator (`1,234,567.50` and `1.234.567,50`); a fixed date (29 February 2028) in short, medium, and long; a time in short and medium (12-hour in English, 24-hour in Vietnamese); date and time in three lengths; three relative times (3 minutes ago, in 2 hours, now); the list A, B, C ("A, B, and C" and "A, B và C"). Everything redraws in place. `locale-formatter-init` once per kind and length after each change; no value, date, or list item in any line. |
| `settings` | Open Settings → Language. Choose Tiếng Việt, then English, then Follow system, with the mouse and with the keyboard. | The dropdown lists Follow system first, then English and Tiếng Việt by their own names; the interface changes language at once; Follow system removes the setting from `settings.json`. `settings-editor-change{section, field}`; the configured tag in no line. |
