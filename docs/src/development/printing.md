# printing: export a document to PDF, and print it

A notes or report application saves a document as a PDF and prints it. GPUI draws with Metal, Direct3D, or Vulkan and has no printing or PDF; Zed has neither. `printing` lays out an extension's rich text on pages, writes a PDF with selectable text, and hands that PDF to the system's print dialog where YARD can.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: shaped glyph runs, `shape_text`, the save dialog, and the raw window handle (Apache-2.0); Zed has no print action;
- YARD's `rich-text` spans, the bundled fonts (IBM Plex Sans and Lilex, SIL OFL 1.1, which allows embedding in documents), `file-dialogs`, and `external-open`;
- `krilla` 0.8 (MIT OR Apache-2.0) over `pdf-writer`, `rustybuzz` (already locked), `objc2-pdf-kit` (macOS), `ashpd`'s Print portal (Linux, already locked), and `lopdf` for tests only;
- AppKit `NSPrintOperation` and PDFKit, Windows `PrintDlgEx` and XPS print packages, the XDG Print portal, GTK's print dialog, CUPS; Electron `print` and `printToPDF`, Qt `QPrinter` and `QPdfWriter`, WinUI `PrintManager`.

## What each system can do in this slice

- **PDF export:** macOS, Windows, and Linux.
- **Print:** macOS (the PDF through PDFKit's print operation, with the system's print panel), and Linux through the Print portal when the desktop has one. Windows print needs its own page drawing for GDI or XPS and is unavailable in this slice (`TODO(printing-windows)`). Without a portal or a window, print is unavailable. YARD never falls back to sending a file to CUPS, a virtual printer, a dialog of its own, or opening a viewer.

## The document and its pages

- An extension passes a `PrintDocument` made from its `RichText` spans (all of the text, not what is scrolled into view or clamped on screen).
- **Paper:** A4 (the default) or US Letter, portrait, 36 pt margins, an optional page number at the foot; no header and no document metadata.
- **Look:** a print style fixed for paper: white page, dark text, 11 pt body, the span styles (bold, italic, code, links underlined without a link annotation), independent of the theme, density, window size, and scroll.
- **Layout:** text is shaped with `rustybuzz` from the exact font bytes that are embedded, wrapped at line breaks (and grapheme boundaries for long words), and packed into pages; blank lines are kept. Text is shaped by whole graphemes across span boundaries, so a base letter and its marks are never split even when a style changes between them. A space at a soft wrap belongs to neither line: it does not count against the line it ends, nor indent the next.
- **Text in the PDF is selectable and copyable:** font subsets are embedded with their Unicode mapping, so ligatures and Vietnamese marks extract correctly: every character code in the PDF maps to the text it stands for, a glyph that stands for different text in different places gets a code for each, and composed and decomposed input both extract.
- **Scripts:** left-to-right text that the bundled fonts cover, including Vietnamese; text they cannot show (CJK, emoji, right-to-left) is refused with a reason, never printed as boxes. Emoji are refused by what they are (default emoji presentation and emoji sequences), even when a bundled font has a plain glyph for one.

## Export and print

- `ext.export_pdf(document, options, destination, window, cx, done)`: `destination` is `Choose` (the save dialog, suggesting `Document.pdf`) or a path the caller owns (created new, never overwritten). The result arrives once: `Saved { pages }`, `Cancelled`, `Unavailable`, `Refused(reason)`, or `Failed(reason)`. The file is written to a temporary file beside it, created exclusively and written through that same handle, and moved into place with a move that never replaces (no copy or link is left behind); a failure leaves what was there before. The system's dialog is used as a path picker only (GPUI returns just a path and may change it): when the returned path names an existing file, YARD asks its own confirmation naming that exact file, and overwrites only that file, the one it saw when asking (checked again just before the move); a name that was free is created new, and a file that appeared meanwhile is not overwritten (`Failed`). The last instant before the move cannot be made atomic with the APIs of the three systems; anyone able to swap a file there can already write that folder. Closing the window races fairly with the move: whichever is first wins, and the result says which. A system without a save dialog (no file chooser portal) is `Unavailable`. The starting folder is found off the UI thread, and the variant passes the dialog nothing whose failure the system or GPUI would log with a path (`TODO(file-dialog-private-log)` for what GPUI may still log on its own).
- `ext.print(document, options, window, cx, done)`: the system's print dialog over the window; `HandedOff` once the system accepted the job (YARD cannot know whether paper came out), `Cancelled` when the system says so, `Incomplete` when it cannot tell, `Unavailable`, or `Failed(reason)`. One print at a time per window: a second request while one is open is refused (`Failed(Busy)`), and other windows are independent; closing the window first drops it and reports `Cancelled` once. Whether printing is available is decided before the document is laid out, so a system that cannot print answers `Unavailable` whatever the document. A refused document logs `refused`; a native failure is a `WARN` with a fixed reason, never the system's text.
- The PDF for printing stays in memory (macOS) or in an unnamed private file (Linux) until the system has it; nothing is kept, and only one copy is held while the dialog is open.
- **Settled once, at the boundary:** whichever happens first, the system accepting or cancelling the job or the window closing, is recorded where it happens and decides the result, delivered once; closing the last window or quitting settles an open print right there (`Cancelled`, logged), even if the application stops in the same step.
- **Linux:** the portal counts as present only when it answers a typed Print capability probe; a bus without it is `Unavailable` before layout. The window's parent identifier is exported without blocking the UI thread and with a deadline, and the display it came from is kept alive until the portal is done with it. Setup and both portal requests have deadlines: a portal that does not answer ends the job as `Incomplete`, closes the descriptor, and frees the window. A dialog that ends in an unspecified way (the portal's response 2, as when it is closed from the window manager) is `Incomplete`; only transport or native failures are `Failed` with a `WARN`.
- The save dialog is used through a variant that does not log the chosen path.

## Logging

| Group | When |
|---|---|
| `pdf-export{destination}` | a PDF is laid out and written (`destination` is `chosen` or `given`); it ends with a `debug` line carrying `result` and `pages` (a group's fields are fixed when it opens, before the pages are known) |
| `print{backend}` | a print is asked for; it ends with a `debug` line carrying `result` and `pages` |

Layout and pages log at `trace` with counts. No text, file name, path, printer name, or native error text appears in any line.

## Tests

- **Layout:** span styles, line breaks, the screen clamp ignored, the theme and density not mattering, blank, exact, and overflowing pages, A4 and Letter, margins, page numbers, long words, ligatures and combining marks, Vietnamese, refused scripts, impossible sizes.
- **PDF:** reopened with `lopdf`: pages, sizes, text operators, embedded fonts and their Unicode map, the extracted text in order, no metadata or link annotations; the same file under the dark and light themes; a new file, an approved overwrite, cancel, and a failed write leaving the old file.
- **Export and print,** with recording chooser, writer, and print seams: unavailable systems, cancel, one result only, no print adapter on export, nothing submitted on cancel, a closed window, and no native call in headless runs.
- **Logging,** in a file of its own, run 20 times, with scoped capture (no process-wide subscriber), every print line at `trace`, and only the allowed count fields.
- **Sizes** a test fixture passes are checked as the encoder can represent them: anything else is refused, never a panic.

### The test extension

`examples/printing_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. Without `PRINTING_TOUR` it does nothing. It exports only into a fresh temporary folder, opens nothing by itself, and opens the print dialog only when the person presses **Print**; it never prints on its own.

| Case | What it shows |
|---|---|
| `export` | A fixed rich-text sample (English and Vietnamese, styles, a long paragraph) exported to A4 and Letter in the temporary folder; the page count in the status line. |
| `print` | **Print** opens the system dialog (macOS, Linux with a portal); unavailable on Windows and without a portal. |
| `refused` | A sample with emoji: refused with its reason. |

## Stages

Done; printing on Windows is unavailable (`TODO(printing-windows)`). `yard_ui/print_layout` and `yard_shell/printing` are production (promoted `16b1202`): the pages and the PDF (part A, `35b628e`), export through the save dialog (part B, `bf00180`), and print on macOS and Linux (part C, `6a0b079`, with the macOS print sheet fix `0d82308`). Production parts changed and stamped after review: `yard_ui/rich_text` (a read-only span snapshot), `yard_shell/file_dialog` (the save dialog variant that does not log paths), and the `Cargo.toml` files (`krilla`, `rustybuzz`, `objc2-pdf-kit` on macOS, `ashpd`'s `print` feature and the already-locked `wayland-client`, `wayland-backend`, and `wayland-protocols` on Linux; `lopdf` for tests). The tour is `dba3fad` and stays in `app/yard/src/dev/review.rs`.

## Parts

- **A:** the pages and the PDF.
- **B:** export through the save dialog.
- **C:** print on macOS and Linux.
- **D:** the tour.

## Not in this slice

- Printing on Windows, and printing a view as it is drawn on screen.
- CJK, emoji, right-to-left text, other fonts, headers, metadata, and landscape.
- Print preview of its own, page ranges and scaling beyond what the system dialog does, and opening the PDF afterwards.
