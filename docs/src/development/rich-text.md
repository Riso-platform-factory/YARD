# rich-text: styled text, links, and selectable text

<p><img src="../images/tours/rich_text_tour.gif" alt="Rich text tour: Focus the selectable rich text and select its contents" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Rich text</b>: Focus the selectable rich text and select its contents.</sub></p>

An application shows more than plain labels: a sentence with a **bold** word, a `command`, a link to its help page, a release note the user wants to copy. YARD's `Label` draws one style. `rich-text` adds styled inline text to `yard_ui`, links that open through YARD's checked `open_url`, truncation and line clamping, and read-only text that can be selected and copied.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `StyledText`, `TextRun`, `HighlightStyle`, `InteractiveText`, `TextLayout`, and the text system's shaping (Apache-2.0);
- Zed's `markdown` crate and `ui::HighlightedLabel`, as design only (GPL);
- YARD's `TextArea` (selection, copy, accessibility runs), `external-open` (URL checks), and `context-menu`;
- Qt `QLabel` rich text, WinUI `RichTextBlock`/`Hyperlink`, Flutter `SelectableText.rich`, and egui `RichText`/`LayoutJob`.

GPUI has no selection in read-only text, and its `InteractiveText` exposes one flat label with no links to assistive technology. YARD builds both in `yard_ui`.

## The code font

YARD bundles Zed's code font, Lilex (SIL Open Font License 1.1), regular, italic, bold, and bold italic, with its licence file, and exposes it as the theme's buffer font. Code spans use it. This closes `TODO(code-font)`. Since `c6-code-font` (#166) the user may choose another family, and fallback fonts for it ([Code Font and Fallback Fonts](../themes.md#code-font-and-fallback-fonts)).

## Rich text

`RichText` is built from spans, never parsed from markup or HTML:

```rust
RichText::new()
    .text("Run ")
    .code("cargo xtask update")
    .text(" and read the ")
    .span(Span::new("upgrade guide").bold().link("https://example.com/guide"))
    .text(".")
```

- **Span styles:** bold, italic, bold italic, strikethrough, code (the code font on a quiet chip from the theme), a semantic text color, and a link. A span may combine them.
- **Text:** empty spans are dropped; line breaks are normalized to `\n` as in `TextArea`.
- **Plain text:** `plain_text()` gives the text without styles, for copy, accessibility, and tests.
- **Look:** it follows `ui-design-rules.md`: the label sizes and colors, links in `text_accent` with an underline on hover and a focus ring from `border_focused`.

## Truncation and line clamp

- `.truncate()` keeps one line and ends it with an ellipsis; `.max_lines(n)` wraps and ends line `n` with an ellipsis.
- The cut is measured on the shaped runs, so mixed fonts and code spans fit; the ellipsis has the base style, never a link's or a code chip's.
- A link cut by the ellipsis keeps only its visible part clickable; a link past the cut is gone, also from the tab order and the accessibility tree.
- Selectable text never truncates, so selecting all copies everything.

## Links

- **Opening:** a click, or `enter` on a focused link, opens its URL through YARD's `open_url`, with `external-open`'s checks (allowed schemes, refusals logged). An application can pass `.on_link(..)` to handle links itself.
- **Click or drag:** a press on a link that moves past a small distance from the scale becomes a text selection (in selectable text) and does not open the link.
- **Keyboard:** each visible link is a tab stop inside the text; `enter` opens it. A rich text without an id takes the place in the code where it was built as its identity (under its parent's), so a focused link keeps its focus when the layout moves; rich text built in a loop needs an id.
- **Visible means whole rows:** when the text is cut by its own height, only rows wholly inside it are interactive: a row cut even by one pixel has no clickable link, no tab stop, and no accessible text, though it is still painted (clipped).
- **Pointer:** the hand cursor over a link, and a tooltip with its URL.

## Selectable text

`SelectableRichText` is an entity, like `TextArea`, holding rich text the user can select and copy but not edit.

- **Pointer:** drag selects across lines and styles; double-click selects a word (at a word's edge, the word rather than the space or punctuation beside it), triple-click a line; a drag after a double or triple click goes on by words or lines and keeps the first one; `shift`-click extends; a click elsewhere clears.
- **Keys:** `cmd-a`/`ctrl-a` selects all; `cmd-c`/`ctrl-c` copies the selected plain text (nothing when empty); `escape` clears; `shift` with arrows, word and line movement, and `home`/`end` extend the selection, with `TextArea`'s keys on each system; `tab` moves through the links.
- **Context menu:** Copy (when something is selected), Copy Link (on a link: its URL), and Select All, localized; right-click inside the selection keeps it; `shift-f10` opens it; focus returns after it closes. The application can turn it off or add items, as with `TextArea`.
- It shares `TextArea`'s layout, selection, and word boundary code, so both behave alike.
- The selection has half its opacity without focus, as in `TextArea`. Focus on a link inside the text counts as focus, since the text's keys and Copy still act on the selection.
- Its accessible text follows the same rule as static rich text: only rows wholly inside its own height are exposed, while selection and copy by keyboard still cover the whole text. Replacing the content clears the selection and refuses actions aimed at the old content.

## Accessibility

- Static rich text with an id is a `Label` with its plain text, or, when it has links, an unnamed group with no value holding, in source order, a `Label` for each run of visible text between links and a `Link` per visible link (name, URL, the click and focus actions). Every visible word reaches every adapter (Linux included, where AccessKit names a `Label` by its value) and is read once: no word is in both a group name and a link.
- Selectable text is a read-only `Document` with text runs and the selection, as `TextArea` exposes them, and its `Link`s.
- The pinned adapters do not pass everything (`TextArea` notes the same gaps); they are recorded and do not block the feature.

## Logging

| Group | When |
|---|---|
| `rich-text-link-open{via}` | a link is activated (`via` is `click`, `key`, or `a11y`); a refusal is an `info` with its reason, inside `external-open` |
| `rich-text-copy{kind, via}` | the selection (`kind=selection`) or a link (`kind=link`) is copied (`via` is `key` or `menu`) |

Layout, truncation, hover, drag, and paint log at `trace`. No text, link label, URL, or clipboard content appears in any log line.

## Tests

- **Spans:** flattening into runs, combined styles, empty spans, line breaks, the code font.
- **Truncation:** one line and `max_lines`, cuts inside a link and inside code, the ellipsis style, Unicode, CJK, and emoji, at narrow and wide widths, every density, and a larger UI font; links past the cut are gone from tab order and accessibility.
- **Links:** click, drag that does not open, `tab` and `enter`, refusals through `external-open`, `.on_link`.
- **Selection:** drag across styles and wrapped lines, double and triple click, `shift`-click, select all, copy, keyboard extension, escape; the context menu and its items; focus return.
- **Accessibility:** roles, names, links with URLs and actions, document runs and selection.
- **Logging,** in a file of its own, run 20 times.
- **`TextArea` and `TextInput`:** every existing test still passes after the shared code moves.

### The test extension

`examples/rich_text_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Rich text** tab, opened from the Tours list or with **Tours: Open Rich text**; it does nothing until the tab is first selected, and `RICH_TEXT_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `spans` | Every style, code in the code font, colors, Vietnamese, CJK, and emoji. |
| `links` | `https://` and `mailto:` links, and refused ones (`javascript:`, `file:`, a URL with credentials), with the result in a status line; keyboard and hover. |
| `truncate` | One line and two or three lines, cut inside a link and inside code. |
| `selectable` | Several paragraphs with code and links: drag, double and triple click, keys, and the context menu, with what was copied in a status line. |

## Stages

Done. `yard_ui/rich_text` and `yard_shell/rich_text` (the link opener) were written in `src/dev/` and promoted (`9dbd13b`). The production parts they changed were stamped after review: `yard_ui/theming` (the code font, the keys), `yard_ui/tooltip` (the link tooltip), `yard_ui/text_area` and `yard_ui/text_input` (the shared layout and selection code), and `yard_shell/shell` (wiring the link opener).

## Parts

- **A:** the code font, `RichText` spans, truncation and line clamp, links, and static accessibility.
- **B:** the shared layout and selection code, `SelectableRichText`, copy, the context menu, and document accessibility.
- **C:** the tour.

## Not in this slice

- Markdown blocks (headings, lists, code blocks, tables, quotes), and any markup or HTML parsing: done in [markdown](./markdown.md) (#86), `yard_ui::Markdown`.
- Rich clipboard formats; copy is plain text.
- Syntax highlighting.
- Selection across separate blocks of text: done for Markdown in [markdown](./markdown.md) (#86).
- Images or controls inside text (#63 `images`).
- Right-to-left selection (#40 `bidi-rtl`). Until then, a link on a row that is not left-to-right opens only from the keyboard or assistive technology, never by pointer, so a click never opens the wrong link.
