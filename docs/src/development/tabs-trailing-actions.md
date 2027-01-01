# tabs-trailing-actions: items at the end of a tabs container's bar

Row #82 of the [platform roadmap](./platform-roadmap.md), the first of wave 2c, which gives end-app #1 (crew) what it needs from YARD. It needs the item bars of [window-bars](./window-bars.md) and the tabs of the [layout](../layout.md#splits-and-tabs).

## The problem

An application's root is a layout tree, and a `yard.tabs` container in it shows its tab bar. The only control an extension can put on that bar is the `+` of item tabs (`ext.item_tabs`). An application that shows a few views as tabs, such as a discussion, its runs, and its evidence, has actions that belong to that group of tabs: a button that opens a context popup, or one that runs a command on the selected tab. Today it can draw them only inside a tab's view, under the bar, or in a bar of the window that is far from the tabs.

Zed solves this in its pane: the tab bar's end holds the pane's buttons (new, split, zoom), and the owner of the pane supplies them with `Pane::set_render_tab_bar_buttons` (`crates/workspace/src/pane.rs`, `render_tab_bar`).

## The contract

### 1. A new place for an item

A tabs container's bar takes **items**, the same `Item` as the title bar, the status bar, and the Activity Bar ([Bar Items](../layout.md#bar-items)): an icon, a short text, a tooltip, an order, and a click that runs an action or opens a popup.

```rust
ext.register_item(cx, Item::new("crew.bot_context")
    .at(Bar::tabs("thread_tabs"))
    .icon(IconId::parse("crew.bot")?)
    .tooltip("Bot context")
    .on_click(Click::popup(|window, cx| cx.new(|cx| BotContext::new(window, cx)).into())));
```

- `Bar::tabs(node)` names the node by its id. `Bar` becomes `Clone` instead of `Copy`, since this place holds the id.
- `ext.update_item` and `ext.set_item_hidden` work on these items as on the others. An update may move an item between a tabs bar and a window bar.
- The rules of every item hold: an item needs an icon or a non-empty text, its id is its extension's alone, and a refused item logs an `ERROR`. A blank node id is refused the same way.

### 2. Where it shows

- The item shows in the bar of every `yard.tabs` node with exactly that id, in every window, as long as the node is in the tree and shown.
- A node id that is not in a window's tree, or names a node of another component, shows nothing there and is not an error: the node may be placed, moved, removed, or come back later (a user layer, a named layout). The item shows again when the node does.
- An item-slot copy has its own id (`<template>@<key>`), and an item names one copy by it.
- A zoomed node inside the tabs keeps its tab bar's items while the bar is shown.

### 3. How it is drawn

- At the end of the bar, outside the area that scrolls, as Zed's pane buttons: first the `+` of item tabs when the container has one, then the items, a lower `order` first and ties by id.
- Each item is drawn as the shell draws items in the other bars: an icon-only item is an icon button with its tooltip; an item with text is a small button with its icon and text. The sizes and spacing are those of the bar's `+`, from the scale ([UI design rules](./ui-design-rules.md)).
- The tabs keep the room that is left. When the tabs do not fit, they scroll, and the items stay where they are.
- A drag of a tab onto the items' area drops it at the end of the bar, as a drop on the bar's empty space does. The area is the items, the gaps between them, and the bar's padding after the last one; it shows the `drop_target` color while a tab is over it. The `+` and the tabs keep their own behaviour: a drop on the `+` does nothing, and a drop on a tab puts the dragged tab at that tab's place.
- On Windows, the items in a tabs bar do not block the mouse as the title bar's items do (there is no caption under them), so a drop on an item reaches the area.

### 4. Clicks, popups, keys

- **`Click::action`** dispatches the action from the item, so a handler on the tabs node or its ancestors gets it.
- **`Click::popup`** opens the popup under the item, lined up with the item's right edge, and flipped above it or moved inward when the window has no room. One popup per window, shared with the other bars; it closes as the other bars' popups close (Escape, a click outside or on its item, the focus leaving it, `DismissEvent`, the item losing its popup, moving to another bar, or hidden, a modal opening), and the focus goes back to the item.
- Each item is a button for screen readers, named by its text, else its tooltip, else its id. `Tab` reaches the items after the tabs and the `+` of the same bar; `enter` and `space` activate the focused one.
- A popup open on an item whose tabs node is removed or hidden closes.

### 5. Logging

The groups of the other items are used: `item-register` (with `bar = "tabs"` and `side` the node id), `item-update`, `item-click`, and `item-popup`. Nothing new is logged per frame.

## The test extension

`layout_tour` gets one case, `LAYOUT_TOUR=tab-actions`, run in its own window: a `yard.tabs` root `tabs` with the cards `a`, `b`, and `c`, and three items:
- **Count** (icon only, order 0): its action adds one to a count shown on card `a`.
- **Options** (icon and text, order 1): opens a popup with a **Hide Count** / **Show Count** button, which hides or shows the Count item.
- **Nowhere** (text): placed on the node `nowhere`, which is not in the tree, so it never shows.

## Not in this slice

- Items on the page tabs in the title bar. That strip belongs to the shell, and a page's own actions go in its view or in the status bar it claims.
- Items that change with the selected tab. The extension updates its items when its model changes.
- A menu of overflowing items. The items are few and the tabs give up their room first.
