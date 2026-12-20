# text-completion: suggestions while typing in a text field

Row #85 of the [platform roadmap](./platform-roadmap.md), in wave 2c, which gives end-app #1 (crew) what it needs from YARD. It extends [text-area](./text-area.md) (#55), [text-area-grow](./text-area-grow.md) (#84), and the `TextInput` of [form-controls](./form-controls.md), and uses the menu row of [context-menu](./context-menu.md) (#57).

## The problem

A chat composer mentions people, bots, and threads: the user types `@le`, a list of matching names appears at the caret, and `enter` puts `@leonard ` in the text. YARD's `TextInput` and `TextArea` have no such list, and an application cannot build one well from outside: it would need the caret's position, the IME composition state, the keys before the field binds them, and the screen reader's active option, all of which are inside the field.

Zed's editor has this as its completions menu (`CompletionsMenu`, `CompletionProvider`); its agent panel uses it for `@`-mentions. GitHub's and Slack's mention pickers behave the same way: a trigger character at the start of a word, a list that filters as the user types, `up`/`down` to choose, `enter` or `tab` to insert, `escape` to close.

## The contract

### 1. The builder

```rust
let message = cx.new(|cx| {
    yard_ui::TextArea::new(window, cx)
        .label("Message")
        .auto_height(1, Some(8))
        .completions(Rc::new(Mentions::new(store.clone())))
});

impl yard_ui::CompletionProvider for Mentions {
    fn triggers(&self) -> &[char] { &['@', '#'] }
    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        // query.trigger is '@' or '#', query.text is what follows it ("le").
        CompletionResult::Ready(self.matching(query, cx))
    }
    fn accepted(&self, item: &CompletionItem, cx: &mut App) { /* optional */ }
}
```

- `.completions(provider)` and `set_completions(Option<provider>, cx)` on both `TextInput` and `TextArea`. Without a provider the field is exactly as today.
- `CompletionProvider` has `triggers()`, `complete(query, cx)`, and two optional hooks (default: nothing): `accepted(item, cx)`, called after the text is inserted, and `shown(items: Option<usize>, cx)`, called when the list opens, when the number of items it shows changes, and with `None` when it closes, so an application can follow it (the tour's status line does).
- `CompletionQuery`: the trigger character and the text typed after it (never with the trigger).
- `CompletionResult` is `Ready(Vec<CompletionItem>)`, or `Pending(Task<Vec<CompletionItem>>)` for a source that has to look things up. A pending task that ends without a value (cancelled or dropped by its executor) counts as failed: no items, and a `WARN`. The provider filters and orders the items; YARD shows them in that order.
- `CompletionItem`: an `id` the application chooses (given back in `accepted`), a `label` (what the list shows), an optional `detail` (a muted second text in the row's end slot), an optional icon (`IconName` or a registered icon id), and the `insert` text (by default the trigger followed by the label: `@leonard`).
- `StaticCompletions::new(trigger, items)` is a ready provider for a fixed list: it keeps the items whose label contains the query, case-insensitively, those that start with it first, in their given order otherwise.

### 2. When the list opens and closes

- **Opens** when the user types a trigger character at the start of the text, after whitespace, or after `(`, `[`, or `{`, and the provider returns at least one item. A trigger inside a word (`a@b.com`) opens nothing. Only an edit opens it (typing, deleting back into a query, a committed composition): focusing the field, a click, moving the caret onto text after an existing trigger, undo, redo, a paste, `set_text`, or a value set by a screen reader opens nothing.
- **The query** is the text from after the trigger to the caret. Whitespace ends it: typing a space, or a trigger followed directly by a space, closes the list. The trigger is the nearest one before the caret, in the same word, that is a valid start (a trigger inside the query, as in `@a@b`, is part of the query). A query is at most 256 characters: the field looks no further back than that, so a longer word has no query and closes the list (reason `long`). Each change of the query asks the provider again, once per edit.
- **Closes** without changing the text on: `escape`; the caret leaving the query (a click elsewhere, `left` past the trigger, `home`/`end`, a selection, select all); deleting the trigger; `set_text`; the field becoming read-only; the field losing focus; no items for the query; a window or page change that removes the field. After `escape`, typing more of the same query does not reopen it, until the caret leaves that query or a new trigger is typed, also where it replaces the old one (select all, then type the trigger again).
- **Scrolling** the field or its parent does not close it: the list follows the trigger, and is hidden while the trigger is out of view, vertically or horizontally (a single-line field scrolled past it). A hidden list takes no key: the keys go to the field as when it is closed. This holds from the first frame the list is shown or hidden: no key is eaten, and none reaches the field while the list is shown.
- **IME:** while a composition is in progress (marked text), the list does not open, is not asked again, and takes no key; an open list closes when a composition starts, and the query is read again when the composition is committed (by any path, including unmarking the text), which counts as an edit.
- **Pending results:** while a `Pending` task runs, the list keeps the previous items (or stays closed if it had none). A result for an older query, or one that arrives after the list closed or the field lost focus, is dropped; starting a new query drops the older task, so it stops running.

### 3. Keys

The field keeps the focus the whole time; the list never takes it. While the list is open, and no composition is in progress:

| Key | Action |
|---|---|
| `down`, `up` | The next or previous item, wrapping at the ends; the list scrolls to keep it in view. |
| `enter`, `tab` | Insert the selected item (see 4). |
| `escape` | Close the list. The text is unchanged. |
| a click on an item | Insert it, without the field losing focus. |
| the pointer over an item | Highlights it; does not change the selected item. |

These are key bindings in the keymap, in the `TextCompletion` key context that the field has while the list is open (`text_completion::Previous`, `Next`, `Accept` on `enter`, `Complete` on `tab`, `Close`), so a user keymap can rebind them. While a pending lookup runs and no list is shown, the field has the `TextCompletionPending` context, where `escape` (`Close`) drops the lookup and still reaches a dialog; nothing reads the keys around the keymap. Any other key goes to the field as usual and changes the query. While the list is closed, `up`, `down`, `enter`, `tab`, and `escape` do what they do today (in a `TextArea`, `enter` makes a new line; `tab` moves the focus; `escape` reaches a dialog). The first item is selected when the list opens and after each new set of items.

### 4. Inserting

- The trigger and the query are replaced by the item's `insert` text, followed by a space unless the next character is already whitespace. The caret goes after it.
- This is one undo step: undo brings back the trigger and the query as they were typed.
- It goes through the field's own edit path: a `TextInputEvent::Changed`, the text area's height (#84), spellcheck, a `TextInput`'s maximum length (an item that does not fit is not inserted, the list stays open so a shorter item can be chosen, and a `WARN` is logged once per field), the screen reader's value.
- The inserted text is plain text: backspace deletes it one character at a time. Then `accepted(item)` is called.

### 5. The list

- A raised surface (`raised_frame`, level 2) drawn over the window, not clipped by the field's parents, with the context menu's row metrics (density and UI font) and `ListItem` rows as the menu draws them: inset hover and selection, a leading slot kept for the icon on every row when any item has one (so labels line up), the label, the optional muted detail. The selected item uses the selected-row tokens. A click anywhere on the surface never reaches the field or what is under it.
- It is placed under the trigger's row, its left edge at the trigger; when there is not room enough below in the window and more room above, it opens above the row (a composer at the bottom of the window). It never covers the trigger's row: when the chosen side has room for fewer than 8 rows, the list is that much shorter and scrolls. It moves left to stay inside the window.
- It shows at most 8 rows and scrolls past that; its width follows its widest row between the menu's minimum width and a bounded maximum, and long labels are truncated.
- It is drawn inside a dialog or a popover the same way, above it, and closing the list never closes the dialog or popover.

### 6. Accessibility

- The field keeps its role (`TextInput`, `MultilineTextInput`), its value, and its text runs.
- While the list is open, the field's active descendant is the selected item, so the screen reader reads the item ("leonard, 1 of 3") while the focus and typing stay in the field. The list is a `ListBox` and each item a `ListBoxOption` with its position and the set's size; the field controls the list and is marked expanded where the platform shows it.
- When the list closes, the active descendant is cleared and the screen reader is back on the field.

## Logging

- A `text-completion` group surrounds each opening of the list until it closes, with `trigger` (the character) as a field: `debug` steps `text-completion-items{count}` when items arrive, `text-completion-accept{index}`, and `text-completion-close{reason}` (`escape`, `left`, `blur`, `read-only`, `empty`, `whitespace`, `long`, `set-text`, `composition`). A stale `Pending` result dropped is logged at `debug` with its reason.
- Each query change is a `trace` line with the number of items, never the query.
- No query, label, detail, or inserted text in any line. A provider that panics is not caught; a `Pending` task that fails returns no items and is logged as a `WARN`.

## The test extension

`text_area_tour` gets one case, `TEXT_AREA_TOUR=complete`, a composer as in a chat:
- **Message:** a `TextArea` with `.auto_height(1, Some(6))` and completions for `@` (people: Ada, Alan, Grace, Linus, Margaret, Barbara, Ken, each with a role as its detail) and `#` (threads, from a source that answers after 300 ms, to show a pending result: `#release-notes`, `#login-bug`, `#design-review`, `#onboarding`).
- **Search:** a `TextInput` with only `#` completions, the same threads.
- A status line shows the last accepted item's id and trigger ("Accepted: @grace"), and how many items the list shows ("3 items" or "closed").
- **In a dialog:** a button opens a dialog holding a `TextInput` with `@` completions, to see the list above the dialog and `escape` closing the list first, then the dialog.

## Tests

- **Opening:** each trigger at the start, after a space, after `(`; not inside a word; not when followed by a space; not while composing; nothing when the provider returns no items.
- **Query:** typing filters (the provider is asked with the new query); backspace widens; deleting the trigger closes; a space closes; `StaticCompletions` order (prefix first, then contains, case-insensitive).
- **Keys:** `down`/`up` wrap; `enter` and `tab` insert; `escape` closes and the same query does not reopen; with the list closed the keys do what they did (a `TextArea` new line, focus moves with `tab`, `escape` reaches a dialog); a click inserts and the field keeps focus.
- **Inserting:** replaces trigger and query, adds a space unless whitespace follows, one undo step, `Changed` emitted, `accepted` called once with the item, a `TextInput`'s maximum length respected, the height of a growing text area follows.
- **Closing:** caret leaves the query by click, `left`, `home`; blur; `set_text`; composition start; and reopening after a new trigger.
- **Pending:** results shown when ready; an older query's late result dropped; a result after close or blur dropped; a newer query drops the older task.
- **Placement:** below the trigger's row with room, above without (a field at the window's bottom); kept inside the window's right edge; above a dialog; follows the field when it scrolls; hidden while the trigger's row is scrolled out of view; 8 rows at most, then scrolling to keep the selected item in view.
- **Accessibility:** active descendant on the selected item, list and options with positions and size, cleared on close; the field's role and value unchanged.
- **Logging,** in a file of its own, run 20 times: the group and its steps with their fields; no query, label, or inserted text in any line.
- **Fields without a provider** are unchanged (existing `TextInput` and `TextArea` tests), and do no completion work: no keystroke observer, no subscription.

## Stages

`yard_ui/text_input` (production) and `yard_ui/text_area` (production) change and are stamped again after review; the completion code is a submodule of `text_input` that both fields use, as they already share its editing code. `yard_ui/menu` (production) changes only to share its row specification and to count the list as part of an open menu surface for outside clicks. `yard_ui/list` (production) gains only a crate-internal row height on `ListItem`, so completion rows fill the shared row height. `yard_ui/theming` changes if the keys are bound there.

## Not in this slice

- Atomic mention tokens (a chip deleted as one unit, with an id kept in the text). The text area has no inline objects; an application keeps the ids it got in `accepted`.
- Opening the list by a shortcut without a trigger (`ctrl-space` is the input-source shortcut on macOS).
- Queries with spaces (`@Jane Doe`).
- Completion of ordinary words from the text, and inline ghost text.
- Highlighting the matched characters in a label.
- A documentation pane beside the list.
