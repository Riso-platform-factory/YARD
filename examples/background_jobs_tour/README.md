# Background jobs tour

This tour exercises `background-jobs` (#67): jobs on the extension handle (part A), the status bar item and the list of jobs (part B), and the quit check (part C).

In `cargo run -p yard dev` it is the **Background jobs** tab: open it from the Tours list, or with **Tours: Open Background jobs** in the command palette. It does nothing until its tab is first selected. `BACKGROUND_JOBS_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Background jobs". An unknown case logs a `WARN` and draws nothing.

Its jobs wait on timers and count in memory, and the failing one tries to read `report.txt` in a temporary folder that does not exist: they write no files, start no processes, and reach no network.

## Running it

```sh
BACKGROUND_JOBS_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-jobs`).

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `progress` | Press "Start known progress" and "Start unknown progress". Open the list from the status bar item, and with **Show Background Jobs** in the command palette. | The item shows the title and a percentage, then "2 jobs" with a spinner. The list shows a progress bar for the first, with "Completed 3 of …" after its state, and a spinner with its state for the second; both end as succeeded. With reduced motion, nothing moves. Screen readers hear each end once while the list is open. `job-submit`, `job-run` with a `debug` result. |
| `many` | Press "Start ten jobs". Cancel one waiting job and one running job from the list. | Four run (two per extension: the tour uses two), the rest wait. The cancelled waiting job never runs: its Cancel button goes away and it moves to the finished rows as cancelled. The running one shows "Cancelling" for a moment, then cancelled. Focus moves to the next row's button. "Clear finished" empties the finished rows. |
| `failure` | With the list closed and the window active, double-click "Start a failing job" (both failures must land within the same 150 ms to be one burst). | Both rows end as failed and say "Could not find report.txt. Check the file name and try again."; **Copy message** beside it copies those words and shows a check mark for a moment. One toast says jobs failed, with **Show Jobs** (with the list open, the list announces them instead and no toast shows). No title, message, or error text in the log. |
| `quit` | Start "a short job" (8 s) and "a slow-to-cancel job" (5 s) one right after the other, then quit while both run: `cmd-q` on macOS or `ctrl-q` on Windows and Linux, or Quit in the application's menu (the menu named after the product). Try each answer on separate runs. Then, in the separate "Timeout" group, start "a job that never stops", quit, and choose Wait and Quit. | The prompt warns how many jobs are running, with Keep Open, Cancel Jobs and Quit, Wait and Quit. Keep Open (or `escape`) keeps the app open. Wait and Quit quits when both jobs have finished; Cancel Jobs and Quit quits once the slow job has stopped (a moment after the answer). With the never-ending job, after 10 seconds the app stays open and a toast says so. Closing one of two windows never asks. |
