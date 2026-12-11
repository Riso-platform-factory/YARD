# spellcheck: the system's spell checker in text inputs

A note or a message is easier to write when misspelled words are underlined and the context menu offers corrections. YARD's text inputs draw their own text, so they get no spelling from the system, and GPUI has none. `spellcheck` adds opt-in spelling to `TextInput`, `TextArea`, and `TextField`, using the system's checker on macOS and Windows.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: no desktop spell checker; `paint_underline` with a wavy style; the input handler and its ranges (Apache-2.0);
- Zed's wavy, theme-coloured diagnostic underline, as design only (GPL);
- YARD's `TextInput`, `TextArea` and its layout, the shared text context menu (`context-menu.md`), `i18n`, and the data store;
- AppKit `NSSpellChecker`, Win32 `ISpellCheckerFactory` and `ISpellChecker`, Enchant, Hunspell, Spellbook, zspell; Electron's spell checker and context menu, WinUI `IsSpellCheckEnabled`.

## Linux waits for a licence decision

Linux has no system spell service. The best reader of the installed Hunspell dictionaries is Spellbook, which is MPL-2.0 (file-level copyleft); Hunspell and Enchant are LGPL or GPL options. Choosing one is the user's decision. Until then, spelling on Linux reports `Unavailable` (`TODO(spellcheck-linux)`: a Linux reader of installed Hunspell dictionaries, unblocked by a licence decision).

## In a field

- `.spellcheck(Spellcheck::AppLanguage)` (follows the application's language), `.spellcheck(Spellcheck::Language(tag))`, or `Spellcheck::Off` (the default); `set_spellcheck(option, cx)` changes it live. Setting a mode (disabled, read-only, masked) to the value it already has changes nothing: the marks stay. A field's status is `Off`, `Checking`, `Available { language }`, or `Unavailable { reason }`; the installed languages are listed for a selector. `Checking` lasts only until the language is resolved; checks of the text that run later do not change the status: a check that fails is logged and leaves no marks for that text.
- **Language:** an exact match first; a bare language may use a regional dictionary the system prefers. A Vietnamese field never falls back to English; an unavailable language says so. On Windows, which lists its dictionaries in no order, a bare language uses its only installed region, or the one in the user's preferred languages; with several and none preferred it is unavailable (no language).
- **Never checked:** password, number, disabled, and read-only fields report `Off` whatever their option, and check again when they stop being one. A field is a number field from the moment it is made, so its editor reports `Off` before it is ever drawn. A placeholder's text and text being composed by an input method are never checked either, but the field itself keeps its status (composing hides the marks and checks nothing, and committing checks again without asking for the language again) (an empty field showing its placeholder is still `Available`).
- **The underline:** wavy, in the theme's warning colour, under the misspelled word as it is drawn (from the shaped glyphs in visual order, so a word in a right-to-left run is underlined where it appears), for visible text only; spelling never reshapes the text, and input-method marks keep their own look.

## The context menu

- When the pointer or the caret is on a misspelled word, the text menu starts with up to five suggestions (in the system's order), then **Ignore** and **Learn in this app**; "No suggestions" when there are none. Suggestions load off the UI thread; the menu shows a loading row and updates in place while it is still open. Updating keeps each row's identity with its action, so a press that started on one row never activates another, and keeps the selected row (or an open submenu's parent) in view. A suggestion the field could not take (longer than its length limit allows) is left out.
- Choosing a suggestion replaces only that word, if the text has not changed since, as one undoable edit.
- Every action (a suggestion, Ignore, Learn) carries its target: the field's text revision, the word's range, and the language. It is checked again when chosen and does nothing if any of them changed, including a language that changed and changed back.
- **Ignore** accepts that word in that field and language until the field goes away.
- **Learn in this app** adds it to the application's own word list for that language, in its data folder, written atomically under a lock file held from reading to replacing, so two processes learning at once never lose a word; it never changes the system's dictionary. Words learned are accepted, not suggested. When the list cannot be written, the word is not accepted and the application shows an error toast that names no word (`yard_ui` reports it through a hook that startup connects to the shell's toasts, as it does for opening links).

## Work and privacy

- Checks run 250 ms after typing or scrolling stops (with a maximum wait during long activity), on whole words in the visible lines only, "visible" meaning inside every clip that applies, the field's and its parents' (a word cut by the edge of the visible text is read whole or skipped, never sent in part), off the UI thread, one at a time per field, newest first; late results for older text are dropped. A range the system returns is kept only when it is exactly one whole word of the text sent; ranges that cross a word boundary, cover part of a word, or overlap are dropped. Each field keeps the results of its last 8 checked texts, so scrolling back does not ask the system again.
- **macOS:** `NSSpellChecker`, first used on the main thread at startup (never from a field on the UI thread), also when the application installed the system backend itself before startup, then on one worker (verified on each supported version; otherwise its asynchronous call); each field has its own spell document tag, closed on the worker when the field goes away. **Windows:** `ISpellChecker` on one COM thread, from Windows 8; reading its errors stops at the end marker (`S_FALSE`) and after a bounded number of records, valid or not.
- Text goes only to the system's local spell checker. YARD sends nothing over the network and downloads no dictionary.

## Logging

| Group | When |
|---|---|
| `spellcheck-discover{backend}` | the languages are listed |
| `spellcheck-check{backend}` | a check runs; counts only |
| `spellcheck-suggest{backend}` | suggestions are asked for |
| `spellcheck-word{action}` | Ignore or Learn |

A group opens only for work that runs: a request dropped before the worker reaches it logs at `trace` only. Waiting, cache hits, and dropped results log at `trace`; an unavailable language is an `info`. No text, word, suggestion, or learned word appears in any line.

## Tests

- **Backends and languages:** tag resolution, no English fallback for Vietnamese, each unavailable reason; UTF-16 and UTF-8 ranges with emoji and composed and decomposed Vietnamese; bad ranges from the system; a fake backend for everything else; on real runners, a smoke test of each system checker.
- **Fields:** the underline in `TextInput` and `TextArea` (wrapping, clipping, scrolling), the fields never checked, turning it off, an input method composing, late results dropped.
- **Menu:** suggestions from the pointer and from the keyboard, loading and in-place update, no suggestions, replacing one word as one undo step after the text changed or not, Ignore, Learn writing the app's list (and failing to), focus and selection kept.
- **Logging,** in a file of its own, run 20 times, with planted text, suggestions, and learned words that must not appear.

### The test extension

`examples/spellcheck_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. Without `SPELLCHECK_TOUR` it does nothing. Each run uses a fresh `YARD_HOME`, so **Learn in this app** writes only there; the tour never touches the system's dictionary.

| Case | What it shows |
|---|---|
| `fields` | A text area with misspelled English and Vietnamese words, an English field and a Vietnamese field, a password field (never checked), and a switch to turn spelling off; on Linux, the unavailable status. |
| `menu` | Right-click and the keyboard menu: suggestions, replace, Ignore, Learn in this app. |

## Stages

Done on macOS and Windows. `yard_ui/spellcheck` and `yard_shell/spellcheck` are production (promoted `a26aee7`): the backends and the service (part A, `ab6bb92`), the underline in fields with startup (part B, `84d6840`), and the menu, Ignore, and Learn (part C, `36546a8`). Production parts changed and stamped after review: `yard_ui/text_input`, `text_area`, `text_field`, `number_field`, `menu`, `text_menu`, `yard_app/startup`, `yard_test/harness`, `yard_ui`'s `Cargo.toml` features, and the `yard_ui` locales. The tour is `ebccfe5` and stays in `app/yard/src/dev/review.rs`. Linux stays unavailable until the licence decision (`TODO(spellcheck-linux)`).

## Parts

- **A:** the backends and the service.
- **B:** the underline in fields.
- **C:** the menu, Ignore, and Learn.
- **D:** the tour.

## Not in this slice

- Linux (until the licence decision), grammar, automatic correction, and spelling while composing.
- Changing the system's dictionary, downloading dictionaries, and syncing learned words.
- Spelling in text that is not a YARD input (rich text, labels).
