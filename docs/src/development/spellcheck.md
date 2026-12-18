# spellcheck: the system's spell checker in text inputs

<p><img src="../images/tours/spellcheck_tour.gif" alt="Spellcheck: Turn spelling marks off and back on in the seeded fields." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Spellcheck</b>: Turn spelling marks off and back on in the seeded fields.</sub></p>

A note or a message is easier to write when misspelled words are underlined and the context menu offers corrections. YARD's text inputs draw their own text, so they get no spelling from the system, and GPUI has none. `spellcheck` adds opt-in spelling to `TextInput`, `TextArea`, and `TextField`, using the system's checker on macOS and Windows and the installed Hunspell dictionaries on Linux.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: no desktop spell checker; `paint_underline` with a wavy style; the input handler and its ranges (Apache-2.0);
- Zed's wavy, theme-coloured diagnostic underline, as design only (GPL);
- YARD's `TextInput`, `TextArea` and its layout, the shared text context menu (`context-menu.md`), `i18n`, and the data store;
- AppKit `NSSpellChecker`, Win32 `ISpellCheckerFactory` and `ISpellChecker`, Enchant, Hunspell, Spellbook, zspell; Electron's spell checker and context menu, WinUI `IsSpellCheckEnabled`.

## Linux: Spellbook

Linux has no system spell service. YARD reads the Hunspell dictionaries the distribution installed with Spellbook (`spellbook` 0.4.2, MPL-2.0, compatible with YARD's GPL-3.0-or-later; chosen by the user 2026-12-12) and bundles no dictionary. The research for this slice read Spellbook at 0.4.2, Hunspell, Nuspell, Enchant, Firefox, LibreOffice, Flatpak, and the Debian, Ubuntu, and Fedora packages; the lead keeps it.

- **Where dictionaries are found,** in this order, the first pair of a name winning: each folder in `DICPATH`; `$XDG_DATA_HOME/hunspell` (`~/.local/share/hunspell`); then `hunspell`, `myspell`, and `myspell/dicts` in each folder of `$XDG_DATA_DIRS` (`/usr/local/share:/usr/share` when unset). Relative folders are ignored. This also finds a Flatpak's `/app/share` and its runtime, and a Snap's `DICPATH`.
- **A dictionary** is a `<name>.aff` and a `<name>.dic` in the same folder, following links. Only names that are a plain language tag count: a language of 2 or 3 letters, then an optional 4-letter script, then an optional 2-letter or 3-digit region, joined by `_` (`en_US`, `vi_VN`, `sr_Latn_RS`). Others (`en_US-large`, `de_DE_frami`, `hyph_en_US`) are skipped, so a bare language is never made ambiguous by a variant file.
- **Listing** reads names only, never a file's contents, sorted by name. Linux lists in no order, so a bare language follows the Windows rule: its only installed region, or the one in the user's preferred languages (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`, without `C` and `POSIX`); with several and none preferred it is unavailable (no language). With no dictionary installed, every language is unavailable (no language).
- **Loading** happens when a field first needs that language, on the spelling worker, never on the UI thread; the field shows `Checking` meanwhile. A dictionary is read once and kept for the run. The `.aff`'s `SET` names the encoding of both files (UTF-8 when absent), decoded before Spellbook reads them. A dictionary that cannot be used (a file larger than 64 MiB, an encoding YARD does not know, bytes invalid in that encoding, or one Spellbook refuses) makes that language unavailable (failed) for the run, with one `WARN` naming the language and the reason, never a path or a word; other languages are not affected, and YARD does not look for another copy of it.
- **Checking** splits the text into words (Unicode word boundaries, as the service does), composes each word (NFC) before Spellbook sees it, so decomposed Vietnamese is read like composed, and returns ranges in the text as it was sent. A word longer than Spellbook's limit (360 bytes) is skipped, not marked.
- **Suggestions** are Spellbook's, in its order, under the service's limit of five.
- **Ignore and Learn** stay in YARD's service, as on macOS and Windows: Spellbook's dictionary is never changed, so a learned word is accepted and never suggested.
- **The reader** is compiled on Linux, and on every system with `test-support`, so its tests run on every system with small dictionaries written for the tests (no distribution dictionary is copied into the repository).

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
| `spellcheck-discover{backend}` | the languages are listed (`backend` is `macos`, `windows`, or `linux`) |
| `spellcheck-load{backend}` | Linux reads a dictionary; its result and the time it took |
| `spellcheck-check{backend}` | a check runs; counts only |
| `spellcheck-suggest{backend}` | suggestions are asked for |
| `spellcheck-word{action}` | Ignore or Learn |

A group opens only for work that runs: a request dropped before the worker reaches it logs at `trace` only. Waiting, cache hits, and dropped results log at `trace`; an unavailable language is an `info`. No text, word, suggestion, or learned word appears in any line.

## Tests

- **Backends and languages:** tag resolution, no English fallback for Vietnamese, each unavailable reason; UTF-16 and UTF-8 ranges with emoji and composed and decomposed Vietnamese; bad ranges from the system; a fake backend for everything else; on real runners, a smoke test of each system checker.
- **Fields:** the underline in `TextInput` and `TextArea` (wrapping, clipping, scrolling), the fields never checked, turning it off, an input method composing, late results dropped.
- **Menu:** suggestions from the pointer and from the keyboard, loading and in-place update, no suggestions, replacing one word as one undo step after the text changed or not, Ignore, Learn writing the app's list (and failing to), focus and selection kept.
- **Logging,** in a file of its own, run 20 times, with planted text, suggestions, and learned words that must not appear.
- **Linux reader,** with test dictionaries in temporary folders: the search order and the first pair winning, relative folders ignored, names skipped, a missing `.aff` or `.dic`, sorting, the preferred languages from the environment without `C`/`POSIX`, a bare language with one and with several regions, nothing installed; loading only when needed and once, `SET` UTF-8, ISO-8859-1 and none, an unknown encoding, invalid bytes, a file too large, a dictionary Spellbook refuses (each failing only its language, with one `WARN`); words with apostrophes, numbers, emoji, composed and decomposed Vietnamese, a word over 360 bytes; suggestions; a learned word accepted and not suggested.

### The test extension

`examples/spellcheck_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Spellcheck** tab, opened from the Tours list or with **Tours: Open Spellcheck**; it does nothing until the tab is first selected, and `SPELLCHECK_TOUR=<case>` opens the tab on that case at startup. Each run uses a fresh `YARD_HOME`, so **Learn in this app** writes only there; the tour never touches the system's dictionary.

| Case | What it shows |
|---|---|
| `fields` | A text area with misspelled English and Vietnamese words, an English field and a Vietnamese field, a password field (never checked), and a switch to turn spelling off. On Linux, with `hunspell-en-us` and `hunspell-vi` installed, the same marks; without a dictionary, each field's unavailable status. |
| `menu` | Right-click and the keyboard menu: suggestions, replace, Ignore, Learn in this app. |

## Stages

Done on macOS, Windows, and Linux. `yard_ui/spellcheck` and `yard_shell/spellcheck` are production (promoted `a26aee7`): the backends and the service (part A, `ab6bb92`), the underline in fields with startup (part B, `84d6840`), and the menu, Ignore, and Learn (part C, `36546a8`). Production parts changed and stamped after review: `yard_ui/text_input`, `text_area`, `text_field`, `number_field`, `menu`, `text_menu`, `yard_app/startup`, `yard_test/harness`, `yard_ui`'s `Cargo.toml` features, and the `yard_ui` locales. The tour is `ebccfe5` and stays in `app/yard/src/dev/review.rs`. Linux (part E, `d6f85ef`): `yard_ui/spellcheck` changed and stamped after review; checked on Ubuntu 24.04 by YARD-testing with `hunspell-en-us` and `hunspell-vi` (fields, menu, and no dictionary).

## Parts

- **A:** the backends and the service.
- **B:** the underline in fields.
- **C:** the menu, Ignore, and Learn.
- **D:** the tour.
- **E:** Linux with Spellbook (`yard_ui/spellcheck` changed, stamped after review; the tour's README).

## Not in this slice

- Grammar, automatic correction, and spelling while composing.
- On Linux: Enchant, other spell engines, Chromium's `.bdic` files, choosing among several copies of one dictionary, and a dictionary that changes while YARD runs.
- Changing the system's dictionary, downloading dictionaries, and syncing learned words.
- Spelling in text that is not a YARD input (rich text, labels).
