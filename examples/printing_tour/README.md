# Printing tour

This tour exercises `printing` (#79): laying out rich text on pages, exporting a PDF with selectable text, and handing it to the system's print dialog.

In `cargo run -p yard dev` it is the **Printing** tab: open it from the Tours list, or with **Tours: Open Printing** in the command palette. It does nothing until its tab is first selected. `PRINTING_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Printing". An unknown case logs a `WARN` and draws nothing.

It exports only into a fresh temporary folder it creates for the run, opens nothing by itself, and opens the print dialog only when you press **Print**. It never prints on its own.

## Running it

```sh
PRINTING_TOUR=<case> YARD_LIFECYCLE=debug YARD_HOME=$(mktemp -d) cargo run -p yard dev
```

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `export` | Press **Export A4**, then **Export Letter**. Open the two PDFs from the folder the card names, select and copy some text. | The card shows a fixed sample (English and Vietnamese, bold, italic, code, a link, a long paragraph) and, after each export, "Saved, N pages" and the file's name in the run's folder. Each PDF has white pages with dark text, 36 pt margins, page numbers, the right paper size; copied text (Vietnamese included) matches the sample. Exporting again does not replace the earlier file. `pdf-export{destination=given}` ending with `result=saved` and `pages`; no text, file name, or path in any line. |
| `print` | Press **Print**. Cancel the system dialog. Press **Print** again and print or save to PDF from the system dialog if you have a printer or a PDF option. | macOS: the system print panel opens as a sheet on the window; cancelling shows "Cancelled"; printing shows "Handed off". Linux with a print portal: the portal's dialog opens. Windows: the system print dialog opens over the window; cancelling shows "Cancelled"; printing shows "Handed off". Linux without a portal: "Unavailable" and no dialog. Pressing **Print** while a dialog is open does nothing new. `print{backend}` ending with `result` and `pages`; no text or printer name in any line. |
| `refused` | Press **Export A4** and **Print**. | The sample contains an emoji; both are refused with the reason shown on the card, no file is written, and no dialog opens. The refusal is an `info`; no text in any line. |
| `quit` | Press **Export a long document** (the sample repeated to 9 pages, a few seconds in a dev build), then quit (Cmd+Q / Ctrl+Q) while it runs. Answer **Keep Open**; quit again and answer **Cancel Jobs and Quit**. Run again, export, quit, and answer **Wait and Quit**. | While exporting, the jobs list shows "Export PDF" without a fraction. Quitting asks "Background jobs are still running". Keep Open keeps the export going and the card then shows "Saved, 9 pages". Cancel Jobs and Quit quits with no PDF and no `.yard-pdf-` folder in the run's folder. Wait and Quit quits once the PDF is saved. `job-submit`, `job-run`, `job-cancel` and `job-quit-check` around `pdf-export`; one line per step, no path or file name in any line. |
