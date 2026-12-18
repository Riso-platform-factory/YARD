# Rich text tour

This tour exercises `rich-text` (#60): the code font, `RichText` spans, truncation and line clamping, links that open through YARD's checked `open_url` (part A), and `SelectableRichText` with selection, copy, the context menu, and accessibility (part B).

In `cargo run -p yard dev` it is the **Rich text** tab: open it from the Tours list, or with **Tours: Open Rich text** in the command palette. It does nothing until its tab is first selected. `RICH_TEXT_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Rich text". An unknown case logs a `WARN` and draws nothing.

## Running it

```sh
RICH_TEXT_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-rich`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `spans` | Look at the card in One Dark and One Light, and with a larger UI font. | Bold, italic, bold italic, and struck-through words; code in the code font (Lilex) on a quiet chip; a word in a semantic color; Vietnamese, CJK, and emoji drawn in line. Everything follows the theme. |
| `links` | Click the `https://` link and the `mailto:` link. Then click the refused ones. `tab` to a link and press `enter`. Hover a link. | The allowed links are handed to the system, which opens them in the browser and the mail app; the group's status line says the link was handed off (it cannot confirm that an app opened: with no browser or mail app registered, nothing opens though the status says handed off). `javascript:`, `file:`, and a URL with a password do not open; the status line shows the refusal, and the trace has an `info` refusal inside `external-open`. `tab` shows a focus ring on each link in turn. Hovering shows the hand cursor and a tooltip with the URL. `rich-text-link-open{via}` at `debug`; YARD logs no URL. On Windows, when the system fails to open a link, GPUI itself logs the URL (known: YARD#31). |
| `truncate` | Narrow and widen the window. | The one-line text ends with an ellipsis; the two- and three-line texts wrap and end their last line with an ellipsis, also when the cut falls inside a link or inside code. The ellipsis keeps the plain text style. A link cut away cannot be clicked or reached with `tab`. |
| `selectable` | Drag across the paragraphs, double-click a word, triple-click a line, `shift`-click; press `cmd-a` (`ctrl-a`) and `cmd-c` (`ctrl-c`); right-click inside the selection and on a link; press `shift-f10`; press `escape`. | The selection follows styles and wrapped lines. Copy puts the plain text on the clipboard, and the group's status line shows what was copied. The menu offers Copy, Copy Link (on a link: its URL), and Select All; focus returns to the text after it closes. `escape` clears the selection. `rich-text-copy{kind, via}` at `debug`; no copied text in any log line. |
| Accessibility (with `links` and `selectable`) | Run `RICH_TEXT_TOUR=links`, then `selectable`, and read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | Static text with links is a group of text and links (with their URLs); the selectable text is a read-only document whose text and selection a screen reader can read, with its links. The pinned adapters do not pass every property (see `docs/src/development/text-area.md`). |
