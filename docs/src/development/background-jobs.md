# background-jobs: named jobs with progress, cancel, and quit

<p><img src="../images/tours/background_jobs_tour.gif" alt="Background jobs tour: Advance a background job and inspect its progress" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Background jobs</b>: Advance a background job and inspect its progress.</sub></p>

Applications do work that takes a while: indexing, a sync, an export. The user should see that it is running, how far it is, be able to cancel it, and not lose it by quitting. YARD spawns work in many places, but an extension has no named job, no shared place to show it, and quit does not know about it. `background-jobs` adds jobs on the extension handle, a status bar item with a list of jobs, and a quit check.

The research behind this contract is kept by the lead. Its sources:
- GPUI at the pin: `Task` (dropping cancels), `background_spawn`, `spawn`, timers, `on_app_quit` and its 200 ms budget (Apache-2.0);
- Zed's activity indicator (one summary, "+ N more", the popover with cancel), its file-system and Git jobs, LSP work-done progress and its 100 ms throttle, and its quit path, as design only (GPL);
- YARD's extension handle, `window-bars` (status items and popups), `close-guard`, `feedback` (`ProgressBar`, `Spinner`, the toast queue), the image loader and tree loads (queues with a few running), the database's panic guard, and the lifecycle trace;
- VS Code `window.withProgress` and its cancellation token, Qt `QFuture`/`QFutureWatcher`/`QProgressDialog`, WinRT `IAsyncOperationWithProgress`, `NSProgress`, GNOME Files' operations and KDE `KJob`.

## Jobs on the handle

- `ext.start_job(cx, JobSpec::new(operation, title), |job| async move { … })` starts a job and returns a `Job<T>` at once: `id()`, `cancel()`, `handle()` (a cloneable `JobHandle` with `id()` and `cancel()`), and `result(self)`, which consumes the `Job` and resolves to `Ok(T)`, `Cancelled`, `Failed(error)`, or `Panicked`. There is one result and one consumer of it. `operation` is a fixed key from the code (for example `rebuild-index`); `title` is the localized text the user sees.
- The job's future and its result are `Send + 'static` and run on GPUI's background executor, never on the UI thread. To change the UI, the job's owner awaits `result()` on the foreground or uses a weak handle.
- **Ownership:** jobs belong to the application, not to whoever started them: dropping a `Job<T>` or its result future does not cancel the job, and it stays in the list until it ends. A result nobody waits for any more is dropped on the background executor, never on the UI thread.
- **States:** queued, running, cancelling, then exactly one of succeeded, failed, cancelled. A job ends once: its result resolves once, its slot is freed once, and progress after the end is ignored. A success that lands while a cancel is in flight stays a success. The outcome is decided where the job's future returns or panics; whether anyone still waits for the result never changes it, and a panic while dropping a result nobody took is a `WARN` that leaves the outcome as it was.
- **Progress:** `job.progress(Progress::Determinate { completed, total })` or `Indeterminate` (the start). Values are clamped; a zero, missing, or invalid total is indeterminate. Only the latest value is kept; the list redraws at most every 100 ms, while state changes show at once.
- **Status:** `job.status(text)` says in one line what the job does now ("Uploading 3 of 12"). It is redrawn with the progress, under the same limit; only the latest is kept, and an empty text removes it. It goes when the job ends.
- **Why it failed:** `job.failure_message(text)` sets the words to show if the job fails. The job sets them before it returns `JobResult::Failed`, or beforehand for a panic; the last ones count, and an empty text removes them. A job that succeeds or is cancelled never shows them, and without them the row says "Failed" alone. YARD never shows the error itself: it may hold a path, a name, or a token, so the extension chooses the words. Both texts are already in the user's language, like the title.
- **Cancel:** cooperative. The job's token has a cheap check and an awaitable "cancelled"; a job checks it between pieces of work and before it commits anything. Cancelling a queued job removes it without running it; its factory, and the factory of a job refused with `QueueFull`, is dropped on the background executor inside the panic boundary, never on the caller's thread. Cancelling a running job asks, and the job shows "Cancelling" until it returns; a job that ignores the token keeps its slot. Cancel is idempotent.
- **Limits:** at most four jobs run at a time in the application and two per extension; up to 32 wait, the oldest that may run starting first, so one busy extension does not hold up the others. A start beyond 32 waiting is refused with `JobError::QueueFull`. The limits are fixed in this slice. They limit starts, not GPUI's threads: a job does its work in pieces and leaves long blocking calls to the subsystems that own them.
- **Locks:** the scheduler decides under its lock and logs, calls back, wakes, or drops anything only after releasing it, so a log subscriber or a callback that cancels or starts a job cannot deadlock it.
- **Timeouts** belong to the job or the subsystem it calls; the scheduler does not stop a job by time.
- **Panics:** a panic while creating, polling, or dropping the job's future ends that job as `Panicked`, frees its slot, and logs one sanitized `ERROR`; YARD's global panic hook does not see it. The jobs' hook is installed once, on the UI thread when the registry is created and before any job runs, chaining the hook that was there; it is never replaced per job. It suppresses only panics on a thread inside a job's boundary (a thread-local guard); a panic on any other thread, at the same moment, reaches the chained hook unchanged. A panic payload whose own drop panics is handled inside the boundary too. A panic anywhere else reaches YARD's global panic hook, which logs it, flushes, and aborts the process ([Logging](../building/logging.md)). An abort or crash of the process is a crash.
- **Window close and extensions:** jobs are application-wide; closing a window that is not the last leaves them running. An extension disabled in settings is not loaded at the next start, so it has no jobs. Unloading an extension while it runs is not part of YARD.

## The status bar item and the list of jobs

- The shell owns one status bar item (right side), named **Background jobs** for accessibility, with the theme's icon. It is hidden while there are no jobs and none ended in this session.
- **While under review,** the item, the list, and the command are installed only by the review entry point (`cargo run -p yard dev`) and by tests that ask for them; a plain `cargo run -p yard` installs nothing of them, as for any dev part.
- **One running job:** its title, then its percentage, or a short state ("Waiting", "Cancelling") when it has none. **Several:** "N jobs" with a small spinner, decorative. **Only ended ones:** the stable label until they are cleared. The whole label (title, state, icon, and gaps) fits the width the bar gives it: the state is kept and the title ends with an ellipsis first. When the bar clips the item entirely, the command still opens the list.
- Progress updates redraw the item without closing its open popup and without moving focus (the shell redraws its own item from the jobs; extension items keep their current rules).
- Clicking it (or `enter`/`space` when focused through `F6`) opens a popup: a heading, then one row per job, running and waiting first, then the ten most recent ended ones of this session with their result. A row has the title, a `ProgressBar` for known progress or a decorative `Spinner` with its state for unknown, and a "Cancel <title>" button while it can be cancelled; a truncated title or button shows its full text in a tooltip. A job's status follows its state on the same line, cut with an ellipsis, with the whole text in a tooltip. A failed job's message stands under its state, up to four lines and then it scrolls, with a **Copy message** button that copies all of it. "Clear finished" removes ended rows. With no jobs, an `EmptyState`. The popup scrolls when long.
- A **Show Background Jobs** command in the palette (no default shortcut) opens the same list, also when the item is hidden or clipped; then the list is placed at the status bar's end. A press outside the list closes it, including where a hidden item used to be.
- **Focus:** `tab` moves through the row buttons; when a row loses its button (it was cancelled, or it ended), focus moves to the next row's button, or the heading; `escape` closes and returns focus where it was: to the control that had it before the list opened, or, when the list was opened from a toast's action, to what had focus before the toast was focused (never to the dismissed toast).
- It follows `ui-design-rules.md`: spacing, density, and type from the scale, colors from the theme, YARD components only.

## Accessibility and announcements

- Each row is a group with its title, and its state with the status or the failure message as its description; known progress is a `ProgressIndicator` with value and range (from `feedback`).
- **Announcements are polite and few:** a job's end (succeeded, failed, cancelled) and a cancel request are announced once, in the active window, while the list is open. Progress is never announced as it moves; it can be read on demand.
- **Failures:** when jobs fail, one toast in the active window says so (a burst of failures is one toast) with a **Show Jobs** action; it is not shown only when the open list's announcement of that failure was actually published. If the list closes or the window becomes inactive first, the toast is shown. With no active window, the toast waits and is shown once, in the next window that becomes active.
- **Testing what is published:** the list's test observations are read-only (reading never consumes an announcement), use ids that stay the same between frames, and come from what the drawn elements publish, not from a separate model.

## Quit and close

- **Quit with jobs running.** Close-guard gains one application-wide check that runs once per quit attempt, after the windows' and extensions' own guards allow. It also runs when closing the last window would quit the application (per the platform's policy), while that window is still there to host the prompt. Closing a window that does not end the application does not ask.
- **While the check runs,** new jobs are refused (`JobError::Quitting`); jobs already waiting may still start. With no unfinished job, quit goes on at once.
- **The prompt** (YARD's prompt on the active window, a warning): "Background jobs are still running" and how many. Buttons, in this order: **Keep Open** (the cancel role, so `escape` and dismissing keep the application open), **Cancel Jobs and Quit**, **Wait and Quit**. YARD's prompt gains a typed cancel role so a localized "Keep Open" is the cancel button on every system.
- **Wait and Quit** waits for the jobs to end; **Cancel Jobs and Quit** cancels them all and waits for them to stop. Either waits at most 10 seconds from the answer, and quits only when no job is unfinished (checked again in the same turn). When time runs out, the application stays open, new jobs are allowed again, the jobs stay in the list in their real state, and a toast says so. Nothing is force-stopped.
- **The check's lifetime:** admission stays frozen from the start of the check until the attempt ends, and is released on every outcome. For a last-window close, the application's own last-window decision (after the window and its views are gone) ends the attempt: it re-checks the jobs and quits, or, if a window was opened or keep-alive set meanwhile, releases admission without quitting. When the window hosting the prompt goes away before or while waiting, the attempt ends kept open.
- **The deadline is measured,** not inferred: a job that finishes after the 10 seconds counts as timed out, even if the application notices both at once.
- **Unchanged without work:** with no unfinished job and no extension guard, Close and Quit follow today's path exactly (the same turn, the same handling of a close and a quit at once); a window's close is no longer in progress once it is removed.
- **On Linux,** where the system has no dialog and GPUI draws a fallback, YARD draws its prompts itself (for every prompt, not only this one): `escape` and clicking outside choose the cancel button (or dismiss when there is none), with the warning level shown.
- With no window (a resident application's Quit), the check waits up to 10 seconds without a prompt and refuses quit if jobs remain, with nothing to show until a window opens.
- **Not covered:** the updater's restart, the Dock's Quit on macOS, the end of the system session, a forced quit, and direct calls to `cx.quit()` bypass the check, as close-guard already documents. After quit is committed, jobs get only GPUI's shutdown budget.

## Logging

| Group | When |
|---|---|
| `job-submit{extension, operation, result}` | a job is offered: queued, or refused with a fixed reason (`queue-full`, `quitting`) as an `info` |
| `job-run{extension, operation, job}` | a job runs, from its start to its end; the factory, its future, and anything the runner spawns for it (such as the progress flush) are inside the group, with the subscriber that was current when it started; it ends with a `debug` line carrying `result` (`succeeded`, `failed`, `cancelled`, `panicked`) |
| `job-cancel{job, state}` | a cancel is asked |
| `job-quit-check{jobs, answer}` | the quit check runs; it ends once per attempt, when the attempt ends, with a `debug` line carrying the outcome (`quit`, `kept-open` when anything later keeps the application open, `timed-out`) |

Every group is an `info` span with exactly these fields. `job` is YARD's number for the job. `operation` is the fixed key from the code, logged because it names the code path. A failure or panic is one sanitized `ERROR` with a fixed reason. Progress changes log at `trace` without values. No title, status, failure message, result, error text, panic message, or progress value appears in any line, nor the error in a `JobResult`'s `Debug` output.

## Tests

- **Jobs:** admission and the limits (four, two per extension, 32 waiting, oldest first, a free slot used at once), work off the UI thread, cancel while waiting (never run) and while running (check and await), a job that ignores cancel, late progress, results kept when the `Job` is dropped, every end race (success during cancel), each slot freed once, a panic in creating, polling, and dropping (in a process of its own), and the global hook not called for them.
- **Status item and list:** hidden, one, many, only ended; percentages and states; 100 ms coalescing with the popup open and focus kept; row cancel and focus after it; a status and a failure message only in their states, the last value before the end, copying the message; "Clear finished"; the palette command with the item hidden; `escape` and focus return; narrow width and large text; light and dark.
- **Accessibility:** roles, names, values and ranges, the announcements (once each, none for progress), and one toast for a burst of failures.
- **Quit:** no jobs (no prompt); Keep Open and dismissing; Wait and Quit after the jobs end; Cancel Jobs and Quit after they stop; the 10-second limit and a second attempt; refusing new jobs during the check; a job that ends before the answer; closing one of two windows; the last window with each platform policy; two closes at once; another window opening during the check; an extension's guard refusing first; no window.
- **Logging,** in a file of its own, run 20 times, with sentinel titles, error texts, results, and panic messages that must not appear.

### The test extension

`examples/background_jobs_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Background jobs** tab, opened from the Tours list or with **Tours: Open Background jobs**; it does nothing until the tab is first selected, and `BACKGROUND_JOBS_TOUR=<case>` opens the tab on that case at startup. Its jobs wait on timers and count in memory, and the failing one tries to read a file that is not there: they write no files, start no processes, and reach no network.

| Case | What it shows |
|---|---|
| `progress` | A job with known progress and a status, and one without; the status item, the list, and their results. |
| `many` | A burst that fills the limits, so some wait; cancel a waiting one and a running one (which takes a moment to stop). |
| `failure` | A job that cannot read its file: its row says why, and one toast. |
| `quit` | A short job and one that stops slowly when cancelled; quitting shows the prompt; one job that never stops shows the 10-second limit. |

## Stages

Done. `yard_shell/background_jobs` (the registry, the runner, the status item and list, the command, and the quit check) was written in `src/dev/` and promoted (`6852158`); production startup installs it. The production parts it changed were stamped after review: `yard_shell/shell` and `command_palette/palette` (the shell-drawn item and the command's label, part B), `yard_shell/close_guard`, `yard_shell/prompt`, and `yard_app/startup` (the quit check, the typed cancel role and YARD's own prompt on Linux, the last-window decision, part C, and the installation at promotion); the `yard_shell` locales gained their strings.

## Parts

- **A:** jobs on the handle: the registry, limits, cancel, progress, panics, logging.
- **B:** the status item, the list, the command, announcements, and the failure toast.
- **C:** the quit check and the prompt.
- **D:** the tour.

## Not in this slice

- History kept between runs, retrying or resuming jobs, priorities, weighted or nested progress, and settings for the limits.
- Jobs in other processes, forced stops, and per-window jobs.
- Turning YARD's own background work (image loads, saves, updates) into listed jobs.
- Covering the updater's restart and the system's session end.
