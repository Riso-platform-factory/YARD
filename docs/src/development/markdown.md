# markdown: a Markdown view

<p><img src="../images/tours/markdown_tour.gif" alt="Markdown tour: Select and copy a report with headings, lists, code, and a table" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Markdown</b>: Read a Markdown report and select text across its blocks.</sub></p>

Row #86 of the [platform roadmap](./platform-roadmap.md), in wave 2c, which gives end-app #1 (crew) what it needs from YARD. It builds on [rich-text](./rich-text.md) (#60): its spans, its code font, its links, and its selectable text.

## The problem

A chat bot answers in Markdown, and the answer grows while it is written. A report has headings, lists, quotes, and a table of open questions. A review packet lists commands with their output in code blocks.

YARD's `RichText` draws styled inline text from spans and never parses markup, and its `SelectableRichText` selects inside one block only. An application that wants Markdown would have to:
- parse it;
- lay out blocks of different heights;
- carry one selection across them;
- tell a screen reader what is a heading, a list, or a table.

Zed's `markdown` crate does this for its agent panel and its preview: one source string, parsed with `pulldown-cmark`, a selection in the source's coordinates that crosses blocks, code blocks with a copy button, and tables in a grid. It parses the whole text again on each appended chunk, in the background, and gives screen readers nothing.

YARD takes its design (GPL, design only) and adds two things: blocks that are not laid out again while text is appended, and the document's structure for screen readers.

The research behind this contract, with a source for each fact, is kept by the lead: Zed's `markdown`, `markdown_preview`, `acp_thread` and `agent_ui` at the pin; `pulldown-cmark`; the pinned AccessKit adapters; and how chat apps stream.

## The contract

### 1. The view

```rust
let reply = cx.new(|cx| yard_ui::Markdown::new("", window, cx).label("Reply"));
// later, while the bot writes:
reply.update(cx, |reply, cx| reply.append(chunk, cx));
// or all at once:
reply.update(cx, |reply, cx| reply.set_text(report, cx));
```

- `Markdown` is an entity, like `SelectableRichText`. It holds Markdown source and draws it read-only.
  - `new(text, window, cx)`, `set_text(text, cx)`, `append(text, cx)`, `text()` (the source), and `plain_text()` (what is shown, as copy gives it).
  - `.label(..)` names it for screen readers.
  - `.on_link(..)`, `.context_menu(bool)` and `.extend_context_menu(..)` work as in `SelectableRichText`.
- It takes the width its parent gives it and is as tall as its content. It does not scroll vertically: its parent scrolls it (a `CardScroll`, a `ScrollArea`, or a `VirtualList` row).
- **The parser** is `pulldown-cmark` 0.13.6 or later (MIT), with CommonMark plus three options only: tables, strikethrough, and task lists. Bare `http://`, `https://` and `mailto:` URLs in text become links, found with `linkify` (MIT or Apache-2.0) outside code, outside links, and outside raw HTML, as Zed does. Schemes match without regard to case (`HTTPS://`).
- **Raw HTML** is never rendered. An HTML block or inline HTML shows as its literal text, so `Vec<String>` or `<path>` in prose is never lost. HTML comments show too. A URL inside raw HTML is text, not a link. References (`&amp;`) in raw HTML and in autolinks (`<https://..>`) are shown as written, never decoded.
- **Hostile input** never panics, hangs, or overflows the stack. Containers (quotes and lists) nest at most 32 levels deep in what is drawn and published: the 32nd container is whole (a list keeps its items, markers and tasks), and deeper content is drawn inside it, with nothing lost. A table row with fewer cells than the header gets empty cells. Mapping text back to its source is linear: an `&` is tried as an entity or character reference only when a `;` follows within the longest HTML5 reference, and everything between is a name (letters and digits) or a number (`#` and digits, `#x` and hex digits). Otherwise the `&` is plain text and maps to itself, so a line of a million `&` characters parses in linear time. A backslash escape is part of the character it escapes: `\&amp;` shows `&amp;` as written, never decoded, and each shown character maps to its own source, wherever the escape is (at a block's start, or after emphasis, code, a link, or a line break). A `\r` followed by `\n` is one line break, as `RichText` shows it, also when either comes from a reference (`&#13;&#10;`) or a hard line break follows `&#13;`; it maps to all of its source. A paragraph of many links parses in linear time too. Nesting costs linear time as well: 40,000 levels of `>` or of `- ` parse in time linear in the input, as `pulldown-cmark` alone does, never quadratic. A line break inside a code span shows as a space and maps to that line break (both characters of a CRLF, and the container prefixes of the next line, such as `> `); the backticks and the edge spaces the parser drops map to nothing, and a code span of 100,000 lines maps in linear time.

### 2. What it draws

Everything follows `ui-design-rules.md`: the type scale, the spacing steps, and theme tokens by role. Nothing uses raw pixels or literal colors.

| Markdown | Drawn as |
|---|---|
| Paragraph | Body text (14 px UI font), wrapped; 8 px between blocks |
| Emphasis, strong, strikethrough, inline code, link | `RichText`'s spans: italic, bold, strikethrough, the code font on its quiet chip, and a link in `text_accent` |
| Heading 1–6 | `Headline` sizes: H1 large, H2 medium, H3 small, H4 extra small; H5 and H6 are body-size bold, H6 muted. 16 px above, 8 px below |
| List, ordered and unordered, nested | Markers (`•`, `◦`, `▪` by depth; `1.` keeps its start number) in a column of their own, 16 px per level; markers are not copied |
| Task list item | A read-only check mark drawn as `Checkbox` draws it, in the marker column, checked or not. It is not a tab stop and is not focusable |
| Block quote, nested | A 2 px `border` bar on the left, 12 px inset, text in `text_muted` |
| Code block, fenced or indented | The code font, unwrapped, on the `content_background` surface with a 1 px `border_variant` edge and a 8 px inset. It scrolls horizontally inside itself, with YARD's horizontal scroll bar, which stays inside the block's frame while its thumb moves; a vertical wheel over it scrolls the page, not the block. A copy `IconButton` (`Copy`, with a tooltip and an accessible label) sits at its top right while the block is hovered or focused, and copies the block's code. It is always a tab stop, shows a focus ring when focused from the keyboard, and `enter` or `space` activates it. The language name, when given, is a small muted label in the block's top-left. No syntax colour (#88) |
| Table | A grid with a header row in bold on `surface_background`, 1 px `border_variant` lines (one line between two cells, never two), each column aligned as its delimiter row says, and each column as wide as its content up to a bounded width, past which its cells wrap. A cell no wider than its column's natural width never wraps: the widest cell of a column stays on one line. A table wider than the view scrolls horizontally inside itself, with YARD's horizontal scroll bar, which stays inside the table's frame while its thumb moves, as for a code block |
| Thematic break | A `Divider` |
| Image | Its alt text, as a link to its URL when it has one. No image is fetched |
| Hard line break | A new line in the same block |

### 3. Appending

- `append(text, cx)` adds to the end of the source at once (`text()` has it), and the view parses the whole source again, as Zed does: **the result is always what `set_text` of the whole source gives**, the same blocks, the same text, the same links, whatever the chunks were and wherever they were split, even inside a character or a CRLF. Nothing is parsed piece by piece, so no rule about which earlier text an append can change is needed.
- Blocks the new text did not change (the same source and the same kind) are not shaped or laid out again. A shaped block is shaped again when anything that styles its text changes: the width, the theme (including the accent, the code chip, and the appearance), the UI font, or the code font. This holds under any parent: a column, a row (`h_flex`, as in a chat row with an avatar), or an absolutely placed parent of content width. A parent that measures the view at more than one width in a frame (its natural width, then its final width) gets the layouts it asked for without shaping again, so a frame where nothing changed shapes no block, and an append shapes only the blocks it changed. They keep their layout, their selection, and their accessibility node ids.
- An append's parse runs in the background, never on the UI thread, and at most one runs at a time. An `append` while a parse runs starts none: when the parse ends, one more parse takes all the text appended meanwhile, however many chunks it came in. Until a parse ends, the view draws, selects, copies, and publishes to accessibility the last parse that ended. `set_text` and `new` parse in the same way: `text()` is the new source at once, and a parse of the source before it is dropped, so it never replaces a newer one. The view goes on showing the document before it until the new one is ready, so it never flashes empty. Only an empty source is shown at once, because it needs no parse.
- On the UI thread, a finished parse is swapped in: the selection is placed again, and the blocks that changed are shaped. Matching old blocks to new ones, by their source and their kind, happens in the background with the parse. Swapping in may visit each block once, as drawing a frame does (Zed walks its whole parse on every frame); it never parses, and never shapes a block that did not change. A selection end in a block that did not change stays where it is without its text being segmented again, exactly, also inside a reference that shows several characters (`&fjlig;`): it keeps its offset in its block and moves only by the block's new start. Swapping in costs at most linear time in the number of blocks. Every parse that ends is swapped in, also while the view is not drawn: what is drawn after several parses is always the last one, never a block of an older one.
- An unfinished tail shows as CommonMark parses it, with nothing guessed:
  - an open code fence is a code block that grows;
  - a table shows as a paragraph until its delimiter row is complete;
  - an unclosed `**` shows as text until it closes.
- `set_text` replaces everything: it clears the selection at once, and the state of every block (its layout, its scroll position, its accessibility node) when the new document is swapped in. `append` keeps the selection, held in source positions, and places it again when its parse is swapped in, also when it is in the last block: its ends stay on the same source text when the tail's markup completes (selecting `word` in `**word`, then appending `**`, still selects `word`), and selecting `eacute` in `&eacute`, then appending `;`, selects `é`). The ends always fall on character boundaries. An end that an append leaves inside a character (markup between the two halves of a flag disappears, or the rest of a character arrives) moves outward, so the selection keeps the whole character: the start moves to the character's start, and the end of a non-empty selection to the character's end. A caret moves to the character's start.
  - When a completed reference expands to several characters (`&NotEqualTilde;` to two code points, `&fjlig;` to `fj`), an end inside its expansion moves out to the whole expansion, so a selection of the whole reference selects the whole expansion, forwards, backwards, or collapsed.
  - Each end keeps its side: the start stays before its character's source, the end after it. Markup that appears between two characters after an append (a reference that is no longer defined shows its brackets) never widens the selection: selecting `b` in `a[b]` with `[b]` defined, then appending text that ends the definition, still selects `b`. Blocks nested in a tight list item (a code block, a heading, a thematic break) and the text after them keep their order, so a selection or caret in one never moves to the next. Markup that disappears at the start of a block never pulls the selection into the block before it: selecting `**word` in `aaa\n\n**word`, then appending `**`, selects `word`. This holds for both ends and for a collapsed caret: a caret at the start of `**word` stays at the start of `word`. A selection lying wholly in markup that disappears (selecting `*` there, forwards or backwards) becomes a caret where that markup was, in its own block (at the block's start when the markup began the block), also when the append turns that block into another kind (a paragraph into a table or a setext heading, a tight list into a loose one); a table row's leading `|` belongs to its first cell; when the markup's whole block vanishes (a reference definition, an unfinished thematic break), the caret goes to the start of the block after it, or to the end of the block before it when none follows. All of this holds for a collapsed caret as for a selection, and a caret never moves into a block before its own. An empty code block (an open fence with no code yet) shows no text and holds no selection end: a caret or end at the end of the block before it stays there when code arrives, and the selection published to accessibility names the block with the text; it never selects the separator between two blocks (`\n\n`, `\n`, or a cell's `\t`), in any block kind: paragraphs, headings, list items, table cells, links, images, and reference definitions.
- A `#[doc(hidden)]` counter of the parses that ran lets tests check that appends made while a parse runs cause one more parse, not one each. Drawing a frame still visits every mounted block, as all GPUI drawing does; the blocks are not virtualized (section 7).
- A `#[doc(hidden)]` counter of the blocks laid out counts each time a block's text is actually shaped, so tests can check that blocks an append did not change are not shaped again. A width change shapes every block again, and is counted.

### 4. Selection and copy

- **One selection for the whole view.** It crosses paragraphs, headings, list items, quotes, code blocks and table cells, in reading order.
- **Pointer:**
  - drag selects;
  - double-click selects a word (at a word's edge, the word rather than the space or punctuation beside it), triple-click a block (a paragraph, a heading, a list item's paragraph, a code line, a table cell); a drag after a double or triple click goes on by words or blocks and keeps the first one;
  - `shift`-click extends;
  - a click elsewhere clears.

  A drag past the view's edge scrolls the nearest scrolling parent, as in `TextArea`. A drag inside a code block or a wide table also scrolls it horizontally.
- **Keys:** `SelectableRichText`'s keys, with its key context: `cmd-a`/`ctrl-a`, `cmd-c`/`ctrl-c`, `escape`, `shift` with the arrows and with word, line and document movement, and `tab` through the links and the code blocks' copy buttons.
- **Copy** gives plain text, never Markdown or rich formats:
  - `\n\n` between blocks that have text, also between the paragraphs of one list item; a break or an empty block adds nothing;
  - `\n` between list items, table rows and code lines;
  - a tab between table cells;
  - no list markers;
  - the code exactly as written, without the line break that ends its last line (the one before the closing fence); a blank last line stays. Copy Code gives the same text.
- **Context menu:** Copy, Copy Link (on a link), and Select All, as in `SelectableRichText`. When the pointer is on a code block, or a code block's copy button has focus, it also has Copy Code, disabled when the code is empty. Focus goes back to where it was when the menu closes.
- Without focus, the selection has half its opacity, as in `SelectableRichText`. Focus on a link or a copy button inside the view counts as focus.
- `escape` clears the selection. With no selection, it is not handled, so a dialog or popover around the view gets it.

### 5. Links

As in `rich-text`:
- they open through `open_url`, with `external-open`'s checks, unless `.on_link(..)` handles them;
- a drag past the threshold selects instead;
- they have the hand cursor and a tooltip with the URL;
- each visible link is a tab stop with a focus ring, and `enter` opens it; a link that has focus keeps it while its block grows or changes around it (matched by its place among the block's links), as a growing code block's copy button does;
- a link holding styled text, code, or a line break is still one link, one tab stop, and one `Link` node; an image inside a link keeps the link's URL;
- a link or an image whose URL is empty (`[x]()`, or a reference defined as `<>`) is no link, and nothing inside it becomes one: no bare URL is found in its text, and an image inside it does not lend its URL;
- an image is one link to its URL; a link inside its alt text is a link of its own, and the alt text after it is not part of that link;
- two links side by side are two links, even with the same URL, and each bare URL is a link of its own, also right after a link or another bare URL with only emphasis markers between them; a line break at the end of a link belongs to that link.

A relative link or an anchor (`#heading`) goes to `.on_link(..)` when it is set. Without it, it is refused with an `info` line, since there is no base to open it from.

### 6. Accessibility

- **The tree.** The view is a `Document` (read-only) named by its label. Each block is a node of its own:
  - `Heading` with its level (1–6);
  - `Paragraph`;
  - `List` and `ListItem` with their positions and the set's size;
  - `Blockquote`;
  - `Code` for a code block;
  - `Table`, `Row`, `Cell` and `ColumnHeader` with their row and column indices and counts;
  - `CheckBox` (read-only) for a task;
  - `Splitter` for a break.
- **Text.** The text of each block is published as `TextRun`s under its node, as `SelectableRichText` does. A screen reader can read the whole document as text, and the selection is the document's text selection both ways. The text reaches every adapter, Linux included: AccessKit's AT-SPI adapter exposes text only through a node that supports text ranges (a `Document`, a `Label`, or a text input, with its text runs) or as a node's name, so the document exposes its whole text as AT-SPI text and every block's words can be read there, without a screen reader on macOS or Windows reading a block twice. Nothing drawn changes.
- **Links** are `Link` nodes with their URL.
- **Copy buttons** are buttons named "Copy code", localized.
- **Adapter gaps.** The pinned AccessKit adapters drop some of this: macOS has no heading level, and no adapter gives table navigation. YARD publishes the right roles and properties and records these gaps, as `data-table` and `rich-text` do. It does not patch AccessKit.

### 7. Not in this slice

- Syntax colour in code blocks: #88 `code-view`. The code block keeps one place where #88 can colour it.
- Images, raw HTML, footnotes, math, diagrams, front matter, wiki links, superscript, definition lists, and GFM alerts.
- Copy as Markdown, and rich clipboard formats.
- Editing, and toggling tasks.
- Selection across several `Markdown` views (each message of a chat is its own view).
- Virtualizing the blocks of a very long document: every block is mounted.
- Right-to-left pointer selection (#40).

## Logging

- A `markdown-parse` group surrounds each parse, with the fields `blocks` (the number parsed) and `bytes`.
- `append` logs at `trace`, with the byte count and whether a parse was already running (`parse_running`). The parse runs inside the caller's span. A `debug` step gives the reason for each parse (`set-text`, `append`).
- Never any text of the document, a URL, or the selection.
- Copy, link opening, and the context menu log as `SelectableRichText` and `rich-text` do.

## The test extension

`examples/markdown_tour`, `MARKDOWN_TOUR=<case>`, a tab in the dev tour list with its card:

| Case | What it shows |
|---|---|
| `1` | A sample document with every block of section 2: headings, nested lists, a task list, a nested quote, a code block wider than the card, a table with aligned columns, a link, a bare URL, inline HTML text, and an image's alt text |
| `stream` | "Stream a reply" appends a long reply in small chunks on a timer, with an open code fence and a table arriving row by row. A status line shows the bytes received and the parses run by the current stream (counted from its start, so a second stream starts again from 0), and the blocks laid out for the last parse |
| `large` | "Load 100 KB": a long report, to select all, copy, and scroll |

The card follows the tour card template. The view sits in a bounded column, and the card scrolls. An unknown case logs a `WARN` and draws nothing. Closing the tab stops a stream that is running.

The sample document also has a refused link and a table wider than the card; the 100 KB report has code blocks and tables among its sections.

## Tests

- **Parsing and drawing:** every row of section 2's table, in both appearances, and at a larger UI font.
  - Raw HTML shows as text.
  - Bare URLs are links, except in code.
  - The options are only the three.
- **Appending:**
  - for any chunking, the view after the last parse equals `set_text` of the whole source (blocks, text, links, accessibility);
  - no parse runs on the UI thread, and appends during a parse cause one more parse (the parse counter);
  - until a parse ends, the last parse is drawn, selected, and copied;
  - `set_text` while a parse runs: the older parse never replaces the newer source;
  - blocks the append did not change are not laid out again (the shaping counter);
  - an open fence, a half table, and an open `**` at the end;
  - the selection and the accessibility ids are kept;
  - under a row parent (`h_flex`) as under a column: a frame with no change shapes no block, and an append shapes only what it changed; a code font change shapes again;
  - a focused link keeps its focus while its block grows.
- **Selection:**
  - drag across every kind of block;
  - word, block, and all;
  - `shift`-click;
  - the keys;
  - copy's separators;
  - the context menu;
  - drag-scroll inside a code block.
- **Links:** click, drag past the threshold, keyboard, refusal of a relative link without `.on_link`.
- **Code blocks:** horizontal scroll, the copy button (pointer and keyboard), and Copy Code.
- **Accessibility:**
  - the node tree for the sample document;
  - heading levels, list positions, table indices;
  - the text runs and the text selection both ways;
  - no update refers to a missing node, also while appending;
  - the text as the Linux adapter exposes it (through `accesskit_consumer`, as the pinned `accesskit_atspi_common` reads it): the document's text, and each block's words.
- **Logging,** in a file of its own, run 20 times: the groups and their fields; no text of the document or URL in any line.

## Stages

A new part, `yard_ui/markdown`, written in `src/dev/` and listed in `UNDER_REVIEW`, then promoted after review. Production parts change only as they must for it:
- `yard_ui/rich_text`, to share its span runs, link handling, selection keys and context menu;
- `yard_ui/checkbox`, only if a read-only, unfocusable check mark needs it;
- `yard_ui/button`, so an `IconButton` publishes its focus as `Button` does, from its focus handle and nothing more; a disabled `IconButton` publishes the same actions as a disabled `Button`;
- `yard_ui/scroll`, only if a horizontal `ScrollArea` cannot hold the table's and the code block's scroll with their roles;
- `yard_ui/a11y_producer`, to find a repeated node id in linear time, for tables with many cells;
- `yard_ui/theming`, if the keys are bound there.

Each is stamped again after review.
