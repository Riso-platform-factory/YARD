# list-row-controls: controls inside the rows of a virtual list

Row #83 of the [platform roadmap](./platform-roadmap.md), in wave 2c, which gives end-app #1 (crew) what it needs from YARD. It extends [virtual-list](./virtual-list.md) (#61).

## The problem

`VirtualList` rows hold no controls: the list is one tab stop, and a row is one item of it. A chat or a feed has actions on its messages: choose an option in a question, approve or reject a review, open the evidence of a reply, retry a refresh. Today an application can draw a button in a row, but the keyboard cannot reach it, the screen reader does not know it is there, and a click on it also activates the row.

Zed has no keyboard path into its list rows' buttons: its pickers act on the selected row through actions, and buttons in `ListItem`'s end slot are for the mouse. The model here is the ARIA feed and grid patterns ([APG feed](https://www.w3.org/WAI/ARIA/apg/patterns/feed/), [APG grid](https://www.w3.org/WAI/ARIA/apg/patterns/grid/)) and Slack's messages: the arrows move between rows, `tab` goes into the current row's actions, and `escape` comes back to the row.

## The contract

### 1. What a row may hold

- A row's content may hold YARD's focusable controls: `Button`, `IconButton`, `Checkbox`, `Switch`, `RadioGroup`, and a control the application writes with `CustomControl` ([keyboard-navigation](./keyboard-navigation.md)). They are the same controls as anywhere else, with their looks, states, and focus rings ([ui-design-rules](./ui-design-rules.md)).
- Each control has an id unique in the list. The application derives it from the row's id (for example `(row_id, "approve")`). Two controls with one id share their state, as two rows do; the list logs it as it logs duplicate row ids.
- Text inputs in rows are not in this slice.
- Nothing changes for a row without controls.

### 2. The keyboard

The list is still one tab stop from outside, and the arrows still move the active row.

| Where the focus is | Key | What happens |
|---|---|---|
| The list (a row is active) | `tab` | The first control of the active row takes the focus. A row without controls: the focus leaves the list, as before. |
| The list | `shift-tab` | The focus leaves the list backwards, as before. |
| A control | `tab` | The next control of the same row. After the last one, the focus leaves the list forwards. |
| A control | `shift-tab` | The previous control of the same row. Before the first one, the focus goes back to the list on that row. |
| A control | `escape` | The focus goes back to the list on that row. |
| A control | `up`, `down` | The focus goes back to the list, and the active row moves up or down, as if pressed on the list. A `RadioGroup` keeps its own arrows (they choose its option); `escape` leaves it. |
| A control | `enter`, `space` | The control acts as it does anywhere. The row is not activated. |
| Outside, after leaving from a control | `shift-tab` back into the list | The list, on its active row (not the control). |

- The control order is the order the controls appear in the row's content, as reading goes.
- Disabled controls are skipped, as everywhere.
- A `RadioGroup` is one stop, as everywhere: `tab` enters it on its selected option (or its first, when none is), and leaves it for the next control, wherever the arrows moved the focus inside it.
- A control that takes the focus is scrolled into view: its row is shown, and within a row taller than the view, the control itself.
- Keeping to the bottom: a control taking the focus counts as the user moving, so a list that follows its end stops following, as when the active row moves up.

### 3. The mouse

- A click on a control acts on the control only: it does not activate the row. Its row becomes the active row, and the control takes the focus.
- A click elsewhere in the row activates the row, as before.

### 4. When the row changes

- **The row is removed** while one of its controls has the focus: the focus goes back to the list, and the nearest row becomes active, as when the active row is removed.
- **The row leaves the built range** (the user scrolls it far away with the wheel or the scrollbar) while one of its controls has the focus: the focus goes back to the list, and the active row stays that row. `tab` brings the user back to its first control after the list scrolls it into view.
- **The row is rebuilt** (remeasured, its content changed) and its focused control is still there with the same id: the control keeps the focus.
- **The control disappears** from a row that stays: the focus goes back to the list on that row.
- In each case, the list takes the focus back only when the control still had it. When the focus has already moved elsewhere (the control's own action opened a dialog and focused it), the list leaves it there.
- A control inside a cached view of the row (a view GPUI draws again without rendering it) is still one of the row's controls, in its place.

### 5. Accessibility

- The row stays a `ListItem` with its label and position. Its controls are its children in the accessibility tree, each with its own role (button, checkbox, switch, radio group and radios) and name.
- While a control has the focus, the focus is on that control (not the list's active descendant), so a screen reader reads the control, then where it is ("Approve, button, Item 5 of 40").
- The active row's description (its position) is still given when the focus comes back to the list.
- Headless tests check this on the list's accessibility snapshot, since GPUI's test platform builds no real accessibility tree. The real tree is checked by the Linux (AT-SPI) and Windows (UI Automation) runner cases, and with a screen reader by hand.

### 6. Logging

- `virtual-list-control-focus{index, via}` when a control of a row takes the focus from the keyboard (`via` is `tab`, `shift-tab`) or the mouse (`click`), and `virtual-list-control-leave{index, reason}` when the focus goes back to the list (`escape`, `arrow`, `shift-tab` from the first control, `removed`, `scrolled-away`, `gone`). Both at `debug`.
- No control id, label, or row text in any line, as for the rest of the list.

## The test extension

`virtual_list_tour` gets one case, `VIRTUAL_LIST_TOUR=controls`: a list of 200 rows of mixed heights, in which:
- every 3rd row is a **question** with a `RadioGroup` of three options and a **Send** button (enabled once an option is chosen);
- every 5th row is a **review** with **Approve**, **Hold**, and **Reject** buttons, and **Reject** disabled on the even ones;
- every 7th row has an **Open evidence** `IconButton` and a **Pin** `Switch`;
- a row that falls in more than one group (0, 15, 21, 35, 105, …) has all of them, in this order: question, review, evidence;
- the rest have no controls.

A status line shows the active row, the last control used, and what it did ("Row 15: Approve"). Above the list, **Remove active row in 2 s** and **Rebuild active row in 2 s** wait two seconds, so the user can put the focus on one of that row's controls first, then remove the row or change its content (its text grows, its controls stay).

## Not in this slice

- Text inputs inside rows (a reply box in a message). Crew writes its reply outside the list.
- A row's controls reachable with `left` and `right` as in a grid. `tab` goes through them.
- Controls in `DataTable` cells and in `tree-view` rows.
- Keeping a focused control alive when its row is scrolled far away. GPUI builds only the rows in range, and a control's focus lives with its element.
