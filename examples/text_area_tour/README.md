# Text area tour

This tour exercises `text-area` (#55): `yard_ui::TextArea`, the multi-line text input, `text-area-grow` (#84): a `TextArea` whose height follows its text, and `text-completion` (#85): suggestions while typing after a trigger character.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Text area** tab: open it from the Tours list, or with **Tours: Open Text area** in the command palette. It does nothing until its tab is first selected. `TEXT_AREA_TOUR=<case>` opens its tab on that case at startup. `yard_app/startup` binds the `TextArea` keys.

## Running it

```sh
TEXT_AREA_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev
```

The growing text areas are the case `grow`:

```sh
TEXT_AREA_TOUR=grow YARD_LIFECYCLE=trace cargo run -p yard dev
```

The suggestions while typing are the case `complete`:

```sh
TEXT_AREA_TOUR=complete YARD_LIFECYCLE=trace cargo run -p yard dev
```

To measure the 100 KB samples, use a release build:

```sh
TEXT_AREA_TOUR=1 YARD_LIFECYCLE=debug cargo run --release -p yard dev
```

## The card

- **Notes:** an editable `TextArea`, 6 rows, with the placeholder "Write something…". Under it, the counts of its `Changed` and `Confirmed` events.
- **Read-only sample:** a read-only `TextArea`, 4 rows, holding a few lines and one long wrapped line.
- **The buttons:**
  - "Load 100 KB (lines)": many short lines into Notes;
  - "Load 100 KB (paragraph)": one paragraph with no line break;
  - "Clear": empties Notes.

## Cases

The keys below are macOS's. The contract's key table gives Windows and Linux.

| Case | What to do | What to look for |
|---|---|---|
| Placeholder | Start the tour and click into Notes without typing. | The placeholder stays, muted, while the area is empty and focused. |
| Typing and new lines | Type a few words, press `enter`, then type more. | The text wraps at the area's width. `enter` makes a new line. "Changed" grows by one for each real change. With `YARD_LIFECYCLE=info,yard_ui=trace`, the trace has `text-area-edit{kind=type}` and `{kind=newline}` with byte lengths, and never the text; at the default `info` it has no group per key. |
| Confirm | Press `cmd-enter`. | "Confirmed" grows by one and no line is added. The trace has `text-area-confirm` and `text-area-tour-confirmed`. |
| Movement | Use the arrows, `alt-left`/`alt-right`, `cmd-left`/`cmd-right`, `cmd-up`/`cmd-down`, `pageup`/`pagedown`, and the same with shift. | The caret moves by character, word, row, page, and text. Up and down keep the column across short rows. Up on the first row goes to the start, and down on the last row to the end. `home` and `end` scroll without moving the caret. |
| Pointer | Click, shift-click, double-click a word, and drag past the bottom edge and hold still. | A double-click stops at a line end. A drag past the edge keeps scrolling while the pointer is held still. |
| Clipboard and undo | Select, then `cmd-c`, `cmd-x`, `cmd-v`. Type a sentence, then `cmd-z` several times and `cmd-shift-z`. | A paste is one undo step. Undo removes one word at a time and restores the selection. |
| IME | Switch to a composing input source (for example Vietnamese Telex or Japanese) and type on the second visual row. | The candidate window sits at the caret. Committing adds no extra line and does not confirm. |
| Read-only | Click into the read-only area, select, copy, scroll, then try to type, paste, and cut. | Selection, copy, and scrolling work. Typing, paste, and cut change nothing. |
| Scrolling | Load the lines sample, then scroll with the wheel to the end and keep going. | At the scroll limit, the wheel scrolls the card. Typing after scrolling away brings the caret back into view. |
| 100 KB lines | Press "Load 100 KB (lines)", then scroll, move the caret, and type. In a release build. | Every action responds without a visible delay. The trace has `text-area-tour-load{sample=lines}` with `text_len`, and `text-area-set`. |
| 100 KB paragraph | Press "Load 100 KB (paragraph)", then do the same, near the end too. | The same. Clicks and arrows near the end are as fast as near the start. |
| Narrow width | With a sample loaded, make the window narrow and then wide. | The text reflows and the caret stays on the same character. |
| Clear | Press "Clear". | Notes is empty, the placeholder is back, and the trace has `text-area-tour-clear` and `text-area-set`. |
| Accessibility | Turn on VoiceOver and move into Notes. | It is read as a multi-line text field named "Notes", with its value. The read-only area is announced as read-only. VoiceOver reads by line and word, and its selection follows the caret. |

Switching the input source or turning on VoiceOver changes a system setting. Do it on a machine where that is fine.

## The grow card (`TEXT_AREA_TOUR=grow`)

- **Message:** a `TextArea` with `auto_height(1, Some(6))` and the placeholder "Write a message…", in a field frame. Under it:
  - "Send", which clears it, as the confirm key does;
  - "Fill 10 lines", which puts ten lines in it;
  - "Narrow" and "Wide", which change the card's width;
  - a status line, "Rows: N", or "Rows: 6, scrolling" above the limit.
- **Notes (no limit):** a `TextArea` with `auto_height(2, None)`.

| Case | What to do | What to look for |
|---|---|---|
| Empty | Open the card. | Message is one row tall and Notes two, whatever the placeholder. The status line says "Rows: 1". |
| Growing | Click into Message, type a line, press `enter`, and type again, up to six lines. | Message grows by one row with each line, in the same frame as the key, and the status line follows. Nothing scrolls. The trace has `text-area-height{rows}` at each change, and never the text. |
| Limit | Press `enter` and type past six lines. | Message stays six rows tall and scrolls inside with the caret in view. The status line says "Rows: 6, scrolling" at once. The wheel scrolls Message, then the card at its limit. |
| Fill | Press "Fill 10 lines". | Message is six rows tall and shows the ten lines from the top, as `set_text` does; the wheel scrolls it. The status line says "Rows: 6, scrolling" at once, without moving the pointer. |
| Shrinking | Delete lines back under six. | Message shrinks with each deleted line. The scroll goes back to the top, with no empty gap under the last row. |
| Send | Press "Send", or the confirm key (`cmd-enter`). | Message is empty and one row tall at once. The trace has `text-area-tour-send`. |
| Soft wrap | Type one long line with no `enter`. | Each wrapped row counts: Message grows as the line wraps. |
| Narrow and wide | With a few long lines in Message, press "Narrow", then "Wide". | The text reflows and Message grows or shrinks in the same frame as the width, with no frame at the old height. |
| No limit | Type or paste many lines into Notes. | Notes grows without a limit. The card scrolls, and the wheel over Notes scrolls the card. |
| Accessibility | With VoiceOver on, move into Message and type lines. | Message is read as a multi-line text field named "Message", with its value. Its frame follows its height. |

## The complete card (`TEXT_AREA_TOUR=complete`)

- **Message:** a `TextArea` with `auto_height(1, Some(6))` in a field frame, with suggestions for two triggers:
  - `@` gives people (Ada, Alan, Grace, Linus, Margaret, Barbara, Ken), each with an icon and their role as a muted detail;
  - `#` gives threads (`release-notes`, `login-bug`, `design-review`, `onboarding`) from a source that answers after 300 ms.

  Under the field, a status line shows the last accepted item's id ("Accepted: @grace") and how many items the list shows ("3 items" or "closed").
- **Search:** a `TextInput` with only `#` suggestions.
- **In a dialog:** a button that opens a dialog holding a `TextInput` named "Person" with `@` suggestions.

| Case | What to do | What to look for |
|---|---|---|
| Open | Click into Message and type `@`. | A list opens under the `@`, as a raised surface with the menu's rows: an icon, the name, and the role, muted. The first row is selected. The status line says "7 items". The field keeps the focus and its caret. |
| Filter | Type `a`, then `d`, then press `backspace`. | The list narrows to the names that start with the query first, then those that contain it. `backspace` widens it again. The status line follows the count. |
| Move | Press `down` and `up` past the last and the first row. | The selection moves and wraps at both ends. The caret in the field does not move. |
| Insert | Select Grace and press `enter`; then type `@l` and press `tab`. | `@grace ` replaces `@` and the query, with a space after it, and the caret goes after the space. The status line says "Accepted: @grace" and "closed". `tab` inserts too, and does not move the focus. |
| Undo | After an insert, press `cmd-z`, then `cmd-shift-z`. | One undo brings back the `@` and the query as typed; redo puts the name back. |
| Click | Type `@`, then click a row. | The row is inserted and the field keeps the focus. Moving the pointer over rows highlights them without changing the selected row. |
| Close | Type `@a`, then try each: `escape`, `left` past the `@`, a click elsewhere in the text, a space, deleting the `@`, clicking outside the field. | Each closes the list and leaves the text as it is. After `escape`, typing more of the same query does not reopen it; typing a new `@` does. |
| Not a trigger | Type `mail@host` and `@ ` (with a space). | No list opens. A trigger after `(`, `[`, or `{` opens one. |
| Closed keys | With the list closed, press `enter`, `up`, and `down` in Message, and `tab` in Search. | They do what they did before: a new line and caret moves in Message; `tab` moves the focus. |
| Pending | Type `#` in Message. | Nothing shows for 300 ms, then the threads appear. Typing `l` keeps the previous items until the new ones arrive. An item from an older query never replaces a newer one. |
| Growing | Fill Message to several rows and type `@` on the last row. | The list sits under the `@` row, or above it when there is no room below. Inserting a long name that wraps makes Message one row taller. |
| Window edge | Make the window small, or scroll the card, with the list open. | The list stays inside the window and flips above the trigger near the bottom. It follows the field while the card scrolls and hides while the `@` row is out of view. |
| Search | Type `#` in Search. | The same threads, under the single-line field. `enter` inserts and does not submit. |
| In a dialog | Press "In a dialog", type `@` in Person, then press `escape` twice. | The list is drawn above the dialog. The first `escape` closes the list, the second the dialog. |
| IME | With a composing input source (Vietnamese Telex or Japanese), type `@` and compose. | While text is being composed, no list opens and the arrow and `enter` keys go to the composition. After it is committed, the list follows the new query. |
| Logging | Run with `YARD_LIFECYCLE=trace` and open, filter, accept, and close the list. | A `text-completion{trigger}` group per opening, with `text-completion-items{count}`, `text-completion-accept{index}`, and `text-completion-close{reason}`. No line holds the query, a name, or the inserted text. |
| Accessibility | With VoiceOver on, type `@` in Message and press `down`. | Message is still read as a multi-line text field with its value. VoiceOver reads the selected suggestion and its position ("Alan, 2 of 7") as it moves. |
