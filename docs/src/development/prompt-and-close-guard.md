# prompt-and-close-guard: the prompt's default answer, guards that see changes, and exports at quit

Building Pocket Tasks (#76) found two gaps in the close guard ([close-guard](./close-guard.md)), and YARD-testing found a third ([YARD#40](https://github.com/Riso-platform-factory/YARD/issues/40)):

- **The default answer.** A caller cannot choose which answer `return` takes. On macOS, Pocket Tasks' "Keep draft / Discard" prompt discards on `return`.
- **A stale allowance.** While quitting with several windows, a window whose guard already allowed is not asked again when its work changes while another window's prompt is open, so the change is lost.
- **An export at quit.** A PDF export still writing when the application quits is not waited for: the destination is never half written (the writer stages and renames), but the result may never be reported, and staging files may stay behind.

The research for this slice read the pinned GPUI prompt code on all three systems, Zed's quit path (`prepare_windows_to_quit`, `save_all_internal`), and YARD's close guard, background jobs, and export path; the sources are in the proposal.

## What GPUI gives

- `Window::prompt(level, message, detail, answers)` takes answers in order, each a `PromptButton` with a role (`Ok`, `Cancel`, `Other`), and returns the index of the answer chosen. It has no default or focus parameter.
- **macOS** (`NSAlert`): the first button is the default (`return`); a `Cancel`-role button gets `escape`, which replaces `return` if that button is first.
- **Windows** (`TaskDialogIndirect`): the first button is the default; `escape` chooses the `Cancel`-role answer, and does nothing when there is none.
- **Linux:** YARD draws the prompt (`yard_shell/prompt`); it focuses the first answer, `return` takes the focused one, `escape` takes the `Cancel`-role answer or dismisses.
  - The panel is never larger than the window less its margins. The message and the detail wrap and scroll together, and the answers stay visible under them. The answers take at most half of the panel's height; when they need more they scroll in their own area, and the answer that gets the focus is scrolled into view. An answer wider than the panel ends with an ellipsis and keeps its full accessible name.
  - The dim layer covers the window and not its transparent shadow, with the window's rounded corners (`yard_ui::client_backdrop`).
  - The detail is plain text that can be selected and copied. It has no context menu, since a prompt is above the menu layer.
  - On an answer, the right and down arrows go to the next one and the left and up arrows to the previous one, wrapping as `tab` does; `home` and `end` go to the first and the last. While the detail has the focus these keys act on the text, `tab` goes to the first answer, and `return` takes the default. Only `shift-tab` has a modifier: a key pressed with any other does nothing here. `return`, `space`, and `escape` do nothing while held down, so the key that opened the prompt does not answer it.

So the first answer is the default everywhere, unless it has the cancel role on macOS. GPUI cannot make a cancel-role answer the default on macOS without a patch.

## The prompt's default answer

```rust
Prompt::new(PromptLevel::Warning, "Keep your draft?", &["Keep Draft", "Discard"])
    .default_answer(0)
```

- **`Prompt::default_answer(index)`** names the answer `return` takes before the user moves the focus. Without it, the default is answer 0, as today.
- YARD shows the default answer first, where each system puts its default (on macOS the rightmost button), and gives the extension the index it passed, not the position shown.
- **The default cannot be the cancel-role answer.** That is refused before the prompt is shown, with an `ERROR` (a caller's mistake), and the prompt is not shown: on macOS the cancel role takes `escape` from the button, so `return` would go elsewhere. A prompt whose safe choice is "keep" makes "keep" the default with the `Ok` or `Other` role; `escape` then does nothing on macOS and Windows, and dismisses (no answer) in YARD's Linux prompt. Both keep the work. `// TODO(prompt-cancel-default): a cancel-role default answer. Unblocked by a GPUI prompt that takes its default separately from its cancel button.`
- An index out of range is refused the same way.
- **One answer per role.** GPUI gives every `Ok`-role answer the same native id on Windows (and every `Cancel`-role answer another), so two answers of one role cannot be told apart once the order changes. A second `Ok` or `Cancel` answer is shown with the `Other` role; the first of each keeps its role.
- Pocket Tasks' draft prompt becomes "Keep Draft" (default) and "Discard", and `return` keeps the draft on every system.

## Guards that see changes

```rust
ext.on_close_request_with_revision(
    cx,
    move |window, cx| draft_revision(window, cx), // u64, any value that changes when the work changes
    move |intent, window, cx| { /* as on_close_request */ },
);
```

- **A guard may give a revision:** a function that reads, for a window, a value that changes whenever the work the guard protects changes. `Extension::on_close_request` keeps working as today, with no revision.
- **An allowance is for a revision.** When a guard allows a window, YARD keeps the revision it saw. Before quitting, and again after every prompt or wait ends, YARD reads the revision of every allowed window: a window whose revision changed is asked again, on its own, with the same rules. A revision read before a `Prompt` or `Wait` is the one the answer stands for, so a change made while the prompt is open is asked about again.
- **A Discard does not ask twice:** an answer that allows keeps the revision read when it was given, so an unchanged window is not asked again even if its draft is still there.
- The pass repeats until no window has a changed revision, within the existing limit of 8 rounds; after that the quit is cancelled with an `info` `windows keep changing`.
- A guard without a revision behaves as today: once allowed, it is not asked again in that pass.
- **Closing one window** reads the revision before the window is removed; a change during its prompt asks again, within the same limit of 8 rounds (then the close is cancelled with the same `info`). Its rounds count from 1, as a quit's do.
- Pocket Tasks gives its draft revision, and its `TODO(close-guard-revalidate)` is removed.

## Exports at quit

- **A PDF export is a background job** ([background-jobs](./background-jobs.md)) from the moment its destination is known (after the save dialog, or at once for a path the caller gives) until its result is delivered; the check that refuses text before the dialog opens stays outside the job: it shows in the jobs list as "Export PDF" with no progress fraction, and quitting with an export running asks the jobs prompt (**Keep Open**, **Cancel Jobs and Quit**, **Wait and Quit**).
- **Cancel** before the file is published ends the export as `Cancelled`, with its staging files removed and no file at the destination. The export checks for cancel between paragraphs while it lays out the pages, and again before it publishes, so a cancel ends it within one paragraph's layout; a long paragraph is also checked while it is wrapped and shaped. The checks that refuse a document before layout (scripts, control characters, emoji) still come first; a glyph missing from the fonts is found only when layout reaches its paragraph, so a cancel before that ends the export as `Cancelled`. Once publishing has begun, cancel waits for it, and the real result (`Saved` or `Failed`) is delivered.
- While a quit asks about jobs, a new export is refused as `Unavailable` (the jobs' `Quitting`), as other new jobs are.
- The save dialog is not part of the job: an export still waiting for the user to choose a path is not counted, and closing its window cancels it as today.
- A failed export ends its job as failed in the jobs list, and the failure is logged once, as printing logs it today; the job adds no second `ERROR`.
- Print is unchanged: quitting already settles an open print as `Cancelled`.

## Logging

- Prompts: the existing `prompt` group gains `default` (the index); a refused default logs an `ERROR` with the reason (`cancel-default`, `out-of-range`). The answer chosen is logged as its index only: no line carries a prompt's message, detail, or answer text, since a caller may put a document name in them.
- Close guard: a `debug` `revision changed` with the window and extension (never the revision's meaning), and the round; the existing groups otherwise.
- Export: the job's lines as for every job (`job{kind=export}`), with no path or file name.

## Tests

Written first by a worker that does not write the code, with GPUI's test platform (`simulate_prompt_answer`, `simulate_close`):

- **Prompt:** the default shown first and the original index returned for each answer; the cancel-role default and an out-of-range index refused with no prompt; no default keeps today's order; Linux's drawn prompt focuses the default; the native adapters' button order (recording seam).
- **Revision:** a window allowed, its revision changed while another window's prompt is open, asked again; an unchanged window not asked again after Discard; a change during its own prompt asked again; a guard without a revision as today; a window closed during the pass; the 8-round limit; closing a single window.
- **Export at quit:** an export running shows as a job; quit asks; Cancel Jobs and Quit before publication leaves no file and no staging folder; a cancel while laying out a long document stops the layout before its end and ends as `Cancelled`; after publication starts, the file is saved and `Saved` delivered; Wait and Quit; a new export refused while asking; the save dialog not counted.
- **Logging,** in files of their own, run 20 times.

## Stages

- **Production parts changed,** stamped after review: `yard_shell/prompt` (the default answer), `yard_shell/close_guard` (revisions), `yard_shell/printing` (exports as jobs), `yard_shell/background_jobs` only if the export's job needs a change there, `yard_ui/print_layout` (a layout that stops when asked, YARD#45), and Pocket Tasks (no stage).

## Parts

- **A:** the prompt's default answer, and Pocket Tasks' prompt.
- **B:** guards that see changes, and Pocket Tasks' revision.
- **C:** exports at quit.

There is no tour of its own: `examples/pocket_tasks` shows A and B, and `printing_tour` shows C (its README gains a case for quitting during an export).

## Not in this slice

- A cancel-role default on macOS (GPUI).
- Waiting for exports or jobs at a system logout or a forced quit.
- Revisions for the documents engine, which already re-checks its own state.
