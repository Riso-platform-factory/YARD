# Markdown tour

This tour exercises `markdown` (#86): `yard_ui::Markdown`, a read-only view that parses CommonMark with tables, strikethrough, and task lists. It draws every block with YARD's components, selects and copies across blocks, opens links through YARD's checked `open_url`, and appends text as it streams in.

In `cargo run -p yard dev` it is the **Markdown** tab: open it from the Tours list, or with **Tours: Open Markdown** in the command palette. It does nothing until its tab is first selected. `MARKDOWN_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Markdown", with the view in a bounded column. The card scrolls. An unknown case logs a `WARN` and draws nothing.

## Running it

```sh
MARKDOWN_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-markdown`) so your real files are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `1` | Look at the card in One Dark and One Light, and with a larger UI font. Drag across several blocks, double-click a word, triple-click a block, `shift`-click, press `cmd-a` (`ctrl-a`) and `cmd-c` (`ctrl-c`). Right-click a link and a code block. Hover the code block and click its copy button; `tab` to it and press `enter`. Scroll the code block and the table sideways. Click the links. | The sample document is drawn as follows:<br>• **Headings:** six levels, from a large headline down to body bold; the sixth is muted.<br>• **Inline styles:** bold, italic, struck-through, and inline code.<br>• **Lists:** nested lists with •◦▪ markers, a numbered list, and read-only task checkboxes.<br>• **Quote:** a nested quote with its bar.<br>• **Code block:** in the code font, unwrapped, with its language label and a copy button on hover or focus, scrolling sideways.<br>• **Table:** a header row and aligned columns, scrolling sideways.<br>• **Other blocks:** a divider; inline HTML shown as literal text; an image shown as its alt text; a bare URL shown as a link.<br><br>Copy gives plain text:<br>• a blank line between blocks;<br>• one line per list item, table row, and code line;<br>• tabs between cells;<br>• no list markers.<br><br>The context menu offers Copy, Copy Link (on a link), Select All, and Copy Code (on a code block). Allowed links are handed to the system; a refused link logs an `info` refusal. No document text or URL appears in any log line. |
| `stream` | Press **Stream a reply**. | The reply arrives in small chunks on a timer. An open code fence grows line by line, and the table appears as its rows arrive. The status line shows the bytes received, which only grow, and the blocks laid out for the last chunk, which stay small: earlier blocks are not laid out again. A selection made while it streams is kept. |
| `large` | Press **Load 100 KB**. Select all, copy, and scroll. Use the keyboard only, and narrow the window. | A long report loads without a visible pause. Select All and Copy take the whole report as plain text. The card scrolls; the code blocks and tables keep their own horizontal scroll. |
| Accessibility (with `1`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | The view is a read-only document, holding:<br>• headings with their levels;<br>• paragraphs;<br>• lists and list items with their positions;<br>• the quote;<br>• the code, with a "Copy code" button;<br>• the table, with rows, column headers, and cells;<br>• task checkboxes;<br>• links with their URLs.<br><br>A screen reader can read the text and the selection. The pinned adapters do not pass every property (see `docs/src/development/markdown.md`). |
