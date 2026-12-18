# Spellcheck tour

This tour exercises `spellcheck` (#78): spelling in YARD's text inputs, using the system's checker on macOS and Windows.

In `cargo run -p yard dev` it is the **Spellcheck** tab: open it from the Tours list, or with **Tours: Open Spellcheck** in the command palette. It does nothing until its tab is first selected. `SPELLCHECK_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Spellcheck". An unknown case logs a `WARN` and draws nothing.

Run it with a fresh `YARD_HOME`: **Learn in this app** writes only to that folder's word list. The tour never changes the system's dictionary.

## Running it

```sh
SPELLCHECK_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `fields` | Look at the text area (English and Vietnamese sentences with a few misspelled words), the English field, the Vietnamese field, and the password field. Scroll the text area. Type a new misspelled word and pause. Turn **Spelling** off, then on. | Wavy underlines in the theme's warning colour under exactly the misspelled words, only where text is visible, appearing about a quarter of a second after typing stops. The Vietnamese field underlines Vietnamese misspellings when a Vietnamese dictionary is installed, and otherwise shows "unavailable" (it never checks Vietnamese as English). The password field is never underlined. Turning spelling off removes every underline. Each field's status line shows its language or why it is unavailable. On Linux, YARD reads the installed Hunspell dictionaries (install `hunspell-en-us` and `hunspell-vi` on Debian or Ubuntu): the same underlines; without a dictionary, each field shows "Unavailable (dictionary missing)". `spellcheck-discover`, `spellcheck-load{backend=linux}` once per language on Linux, and `spellcheck-check{backend}` with counts only; no text, word, or dictionary path in any line. |
| `menu` | Right-click a misspelled word, choose a suggestion, then undo. Right-click another and choose **Ignore**. Right-click a third and choose **Learn in this app**, then restart the tour with the same `YARD_HOME`. Put the caret in a misspelled word and open the menu from the keyboard (`shift-f10`, or the menu key). | The menu starts with up to five suggestions, then **Ignore** and **Learn in this app**, then the usual items; a loading row first if suggestions are slow. A suggestion replaces only that word, and one undo brings it back. Ignore removes that word's underline in that field only. A learned word is no longer underlined, also after the restart, and is in `YARD_HOME`'s word list, not the system's. The keyboard menu matches the pointer's. `spellcheck-suggest` and `spellcheck-word{action}`; no word or suggestion in any line. |
