# Translations

YARD shows every string in the user's language: the one chosen in settings (`language.locale`), or the system's. An extension ships a catalog per language; the application ships one for its menus.

## An Extension's Strings

```rust
use gpui::{App, SharedString};
use yard_shell::Extension;

fn init(cx: &mut App, ext: &Extension) { // registered as "notes"
    ext.register_strings(cx, "en", include_str!("../locales/en.json")).expect("English catalog");
    ext.register_strings(cx, "vi", include_str!("../locales/vi.json")).expect("Vietnamese catalog");
}

fn title(cx: &App) -> SharedString {
    yard_i18n::t(cx, "notes.title")
}
```

- A catalog is JSON: names to strings, or to plural objects (`one`, `other`, …; `other` is required). Look strings up with the extension's name as prefix.
- `t(cx, key)`, `t_with(cx, key, &[("name", value)])` for `{name}` parameters, and `t_count(cx, key, n)` for plurals and `{count}`.
- **Fallback:** the language, then its parent (`vi-VN` → `vi`), then English, then the key itself; a missing translation is a `WARN`.
- Registering a language again replaces it; a malformed catalog is refused and the old one stays. Duplicate keys, a plural without `other`, and a bad language tag are errors.

## Menus

The application's menus are built by its menus function with its own catalog (namespace `app`), passed to `yard_app::run_with_catalogs(app, extensions, menus, catalogs)`.

## Changing Language

Translate when you draw (in `render` and the menus function), not once in `init`: a change of `language.locale` redraws windows and rebuilds menus. `yard_i18n::locale(cx)` gives the language in effect and `on_locale_change` tells you when it changes.

## Logging

`catalog-register{namespace, locale, keys}` and `locale-apply`. Look-ups log at `trace`. The contract is [`i18n.md`](../development/i18n.md).
