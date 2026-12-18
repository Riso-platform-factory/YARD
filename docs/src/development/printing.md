# printing: export a document to PDF, and print it

<p><img src="../images/tours/printing_tour.gif" alt="Printing: Export the sample as A4 PDF and read its completion status. A native Print operation next opens a system dialog outside the window." width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Printing</b>: Export the sample as A4 PDF and read its completion status. A native Print operation next opens a system dialog outside the window.</sub></p>

A notes or report application saves a document as a PDF and prints it. GPUI draws with Metal, Direct3D, or Vulkan and has no printing or PDF; Zed has neither. `printing` lays out an extension's rich text on pages, writes a PDF with selectable text, and hands that PDF to the system's print dialog where YARD can.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: shaped glyph runs, `shape_text`, the save dialog, and the raw window handle (Apache-2.0); Zed has no print action;
- YARD's `rich-text` spans, the bundled fonts (IBM Plex Sans and Lilex, SIL OFL 1.1, which allows embedding in documents), `file-dialogs`, and `external-open`;
- `krilla` 0.8 (MIT OR Apache-2.0) over `pdf-writer`, `rustybuzz` (already locked), `objc2-pdf-kit` (macOS), `ashpd`'s Print portal (Linux, already locked), and `lopdf` for tests only;
- AppKit `NSPrintOperation` and PDFKit, Windows `PrintDlgEx` and XPS print packages, the XDG Print portal, GTK's print dialog, CUPS; Electron `print` and `printToPDF`, Qt `QPrinter` and `QPdfWriter`, WinUI `PrintManager`.

## What each system can do in this slice

- **PDF export:** macOS, Windows, and Linux.
- **Print:** macOS (the PDF through PDFKit's print operation, with the system's print panel), and Linux through the Print portal when the desktop has one. Windows prints through the system print dialog and GDI (below, [YARD#69](https://github.com/Riso-platform-factory/YARD/issues/69)). Without a portal or a window, print is unavailable. YARD never falls back to sending a file to CUPS, a virtual printer, a dialog of its own, or opening a viewer.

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

## Print on Windows

Windows has no system call that prints a PDF. YARD draws the same laid-out pages it writes to the PDF, through GDI, onto the printer the user picks in the system print dialog.

- **Dialog:**
  - `PrintDlgExW`, owned by the window, with page ranges, selection, and current page turned off (`PD_NOPAGENUMS`, `PD_NOSELECTION`, `PD_NOCURRENTPAGE`).
  - The driver handles copies and collation (`PD_USEDEVMODECOPIESANDCOLLATE`).
  - The dialog starts with the document's paper (`DMPAPER_A4` or `DMPAPER_LETTER`) and portrait orientation.
  - It runs on a dedicated worker thread initialised for COM (single-threaded apartment), never on the UI thread, and that thread also does the drawing. GPUI's own file dialogs use the same pattern.
  - Cancel (`PD_RESULT_CANCEL`) is `Cancelled`. `PD_RESULT_APPLY` is treated as cancel.
- **Drawing:**
  - The pages are the `print_layout` pages the PDF uses, laid out once.
  - On the printer's device context: `StartDocW`, then per page `StartPage`, glyph runs, `EndPage`, then `EndDoc`.
  - Glyphs are drawn by glyph index (`ExtTextOutW` with `ETO_GLYPH_INDEX`) with the positions from the layout. They use the bundled fonts, loaded privately into the process with `AddFontMemResourceEx` and removed once the job ends. Glyph ids therefore match the shaping exactly. No system font stands in, and no text is re-shaped by GDI.
  - Underlines are drawn as filled rectangles at the layout's positions.
  - **Units:** points become device pixels with the context's `LOGPIXELSX` and `LOGPIXELSY`. Positions are measured from the paper's corner, minus the printer's unprintable offset (`PHYSICALOFFSETX`, `PHYSICALOFFSETY`).
  - **Paper:** if the user picks other paper, the page is drawn at its own size from the corner, not scaled.
  - The job's name is the product's name, never the document's text.
- **Result:**
  - `HandedOff` once `EndDoc` succeeded.
  - `Cancelled` when the dialog is cancelled, or when the window closes before `StartDocW`. Closing during drawing aborts the job (`AbortDoc`) and settles `Cancelled` once.
  - `Failed(reason)` with one `WARN` and a fixed reason when a GDI call fails. The job is aborted, and the fonts are removed in every case.
  - One print per window, settled once, and quit settling an open print: all as on the other systems.
- **Nothing kept:** no PDF or temporary file is written for printing. What reaches the spooler is the system's affair.
- **Features:** `windows` crate features `Win32_UI_Controls_Dialogs` and `Win32_Storage_Xps` (for `StartDocW`), added to `yard_shell`. No new crate.
- **The product name** reaches printing through `yard_shell::set_print_product_name`, which `yard_app` startup calls with the product's name. The engine hardcodes none, and the window title is never used.
- **Cleanup always finishes:** COM, the printer's device context, `AbortDoc`, the private fonts, and every logical font are released by guards, on success, failure, cancellation, and unwinding.

## Logging

| Group | When |
|---|---|
| `pdf-export{destination}` | a PDF is laid out and written (`destination` is `chosen` or `given`); it ends with a `debug` line carrying `result` and `pages` (a group's fields are fixed when it opens, before the pages are known) |
| `print{backend}` (`backend` is `macos`, `portal`, or `windows`) | a print is asked for; it ends with a `debug` line carrying `result` and `pages` |

Layout and pages log at `trace` with counts. No text, file name, path, printer name, or native error text appears in any line.

## Tests

- **Layout:** span styles, line breaks, the screen clamp ignored, the theme and density not mattering, blank, exact, and overflowing pages, A4 and Letter, margins, page numbers, long words, ligatures and combining marks, Vietnamese, refused scripts, impossible sizes.
- **PDF:** reopened with `lopdf`: pages, sizes, text operators, embedded fonts and their Unicode map, the extracted text in order, no metadata or link annotations; the same file under the dark and light themes; a new file, an approved overwrite, cancel, and a failed write leaving the old file.
- **Export and print,** with recording chooser, writer, and print seams: unavailable systems, cancel, one result only, no print adapter on export, nothing submitted on cancel, a closed window, and no native call in headless runs.
- **Windows drawing** (on the Windows runner), into an enhanced metafile device context (`CreateEnhMetaFileW`) that stands in for the printer:
  - the records hold one `StartPage` per page;
  - `EXTTEXTOUTW` records carry glyph indices that equal the layout's glyph ids at the layout's positions in device units;
  - underline rectangles are present;
  - no text appears in the job name;
  - the fonts are removed after the job, after a failure, and after an abort.

  The dialog seam records its flags and paper and answers cancel, OK, or failure. A window closed before and during drawing gives `Cancelled` once. When the runner has the "Microsoft Print to PDF" printer, one test prints to a file through it (`DOCINFOW.lpszOutput`) and checks the page count and size with `lopdf`. Without that printer, the test reports it as not run, and the runner marks it BLOCKED.
- **Logging,** in a file of its own, run 20 times, with scoped capture (no process-wide subscriber), every print line at `trace`, and only the allowed count fields.
- **Sizes** a test fixture passes are checked as the encoder can represent them: anything else is refused, never a panic.

### The test extension

`examples/printing_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Printing** tab, opened from the Tours list or with **Tours: Open Printing**; it does nothing until the tab is first selected, and `PRINTING_TOUR=<case>` opens the tab on that case at startup. It exports only into a fresh temporary folder, opens nothing by itself, and opens the print dialog only when the person presses **Print**; it never prints on its own.

| Case | What it shows |
|---|---|
| `export` | A fixed rich-text sample (English and Vietnamese, styles, a long paragraph) exported to A4 and Letter in the temporary folder; the page count in the status line. |
| `print` | **Print** opens the system dialog (macOS, Windows, Linux with a portal); unavailable without a portal. |
| `refused` | A sample with emoji: refused with its reason. |

## Stages

Done. Windows print (YARD#69) uses the system print dialog and GDI; its suites run on the YARD-testing Windows runner, and a printed page is checked by a person. `yard_ui/print_layout` and `yard_shell/printing` are production (promoted `16b1202`): the pages and the PDF (part A, `35b628e`), export through the save dialog (part B, `bf00180`), and print on macOS and Linux (part C, `6a0b079`, with the macOS print sheet fix `0d82308`), and print on Windows (YARD#69). Production parts changed and stamped after review: `yard_ui/rich_text` (a read-only span snapshot), `yard_shell/file_dialog` (the save dialog variant that does not log paths), and the `Cargo.toml` files (`krilla`, `rustybuzz`, `objc2-pdf-kit` on macOS, `ashpd`'s `print` feature and the already-locked `wayland-client`, `wayland-backend`, and `wayland-protocols` on Linux; `lopdf` for tests). The tour is `dba3fad` and stays in `app/yard/src/dev/review.rs`.

## Parts

- **A:** the pages and the PDF.
- **B:** export through the save dialog.
- **C:** print on macOS and Linux.
- **D:** the tour.

## Not in this slice

- Printing a view as it is drawn on screen, and a Windows print preview of YARD's own.
- CJK, emoji, right-to-left text, other fonts, headers, metadata, and landscape.
- Print preview of its own, page ranges and scaling beyond what the system dialog does, and opening the PDF afterwards.
