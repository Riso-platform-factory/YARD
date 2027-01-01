# Logging

<p><img src="../images/tours/log_tour.gif" alt="Log tour: Inspect the application after the logging demonstration" width="960" /></p>
<p><sub><code>LOG_TOUR=levels cargo run -p yard dev</code>: Inspect the application after the logging demonstration. The lifecycle trace records nested work, warnings, and the deliberate failed document load.</sub></p>

Every crate in YARD logs from startup through `yard_log`. There are two separate logs, each serving a different purpose:

- **Diagnostic log (`log` macros):** persisted to disk in `<Name>.log` for diagnosing failures and warnings after the fact.
- **Lifecycle trace (`tracing` spans and events):** structured execution trace for developers, kept only for the current run.

## Startup and Shutdown Order

An application initializes `yard_log` before any other engine:

1. `yard_log::start(product)` installs both loggers immediately and buffers early records in memory before the logs directory is known. The lifecycle trace starts in the `app-startup` phase.
2. `yard_log::open_files(paths.logs_dir())` opens `<Name>.log` (rotating an existing file to `<Name>.log.old`) and `lifecycle.jsonl`, then flushes buffered startup records. It also writes `<logs>/<Name>.running` with the run's version and start time (see [A Run That Did Not End Cleanly](#a-run-that-did-not-end-cleanly)).
3. `yard_log::init_app(cx)` hooks GPUI's `on_app_quit` to switch the lifecycle trace to the `app-shutdown` phase and flush both logs off the UI thread; the run stays open for the other quit handlers.
4. `yard_log::startup_finished()` transitions the lifecycle trace from `app-startup` to `app-running`.
5. `yard_log::finish()` ends the run once: it closes any still-open trace groups as `interrupted`, writes `run-end`, removes `<Name>.running`, and waits up to 2 s for the writer thread to write both outputs. A second call adds nothing. The application calls it when GPUI's event loop returns (Linux and Windows); `yard_log::exit(code)` and an `atexit` handler call it too, so on macOS, where the loop never returns, the process exit ends the run.

## Diagnostic Log

- Written through standard `log` macros (`log::error!`, `log::warn!`, `log::info!`, `log::debug!`, `log::trace!`) backed by `zlog`.
- Stored in `<logs>/<Name>.log`, with the previous run rotated to `<logs>/<Name>.log.old`.
- The first line of each run identifies the product: `<name> <version> (<identifier>) starting`.
- Filter verbosity with `<PREFIX>_LOG` (for the sample app, `YARD_LOG`): a level (default `info`), then optional `module=level` entries, comma-separated. It is the only variable that does: `CI`, `RUST_LOG` and `ZED_LOG` do not change YARD's diagnostic log.
- A panic hook writes the panic message and backtrace to the diagnostic log, marks the lifecycle trace as failed, flushes, and aborts the process, on every operating system and every thread. Panics that YARD catches on purpose (a `yard_data` request or a background job) are handled there and do not abort; they register with `yard_log::register_panic_boundary`, which the hook checks before it formats anything. A panic before `open_files` writes the buffered early lines and the panic to `<Name>.log` once startup knows the logs folder (after the profile lock is taken), so an early crash leaves a trace; a normal start writes nothing there before `open_files`.

### A Run That Did Not End Cleanly

`<logs>/<Name>.running` holds the run's version and start time (`version=<version> started=<unix seconds>`), never a path. `finish()` removes it. When `open_files` finds one from an earlier run (a native crash, a kill, a panic, or a power cut), it logs one `WARN` inside `log-open`, `the previous run did not end cleanly (version=… started=…)`, and writes the current run's file. A file it cannot create or remove is one `WARN`; a file already gone at exit is not.

### Copy System Information

**Help ▸ Copy System Information** (`yard::CopySystemInfo`, also in the command palette) copies, for a bug report, plain English text with one fact per line: the product's name and version, `OS: ` with the system's name and version (`unknown` when it cannot be read, with one `WARN`), `Architecture: `, and `GPU: ` when GPUI reports the window's GPU (Linux and Windows; macOS reports none). It holds no host name, user name, path or environment value. It works without a window; with one, a toast says the text was copied. The product comes from `yard_shell::set_product`, which `yard_app` startup calls. The work runs in one `copy-system-info` group with a `gpu` field.

### Hangs and Frame Timing

GPUI's profiler is on in every build (its `profiler` feature, as Zed ships it), with the per-task trace off. `yard_log::init_app` starts GPUI's hang monitor in a `hang-monitor` group: it watches the UI thread from its own thread and checks once a second. A release build reports work that blocks the UI thread for 100 ms or more, and a frame budget of 16.667 ms. A debug build, which is slower, uses 5 s and 100 ms.

- **A hang** is one `WARN` in the diagnostic log: `hang trigger=threshold phase=startup|steady stall_ms=… contributors=[…]`. It names at most 3 contributors: a task's source location cut to `<crate>/src/<file>:<line>` (no build-machine path or user name), an action's name, an input's kind, or a view's draw phase. After 10 such warnings in a run the rest are only counted.
- **Late frames and blocking work without a frame** are only counted. At quit one `INFO` gives the counts: `hang summary threshold=… late_frame=… blocking_work=… suppressed=…`.
- **Nothing leaves the machine.** No title, file name, or text is logged, and there is no telemetry.
- **Copy Frame Timing** (`yard::CopyFrameTiming`, in the command palette) copies a plain-text report for the window it runs in. The report gives draw time, dirty to present, and input latency (p50, p90, p99, max in ms; "no frames measured yet" before any), events per frame, input events dropped during a draw, and the frames on time, late, and unmeasured per refresh interval. A toast says it was copied. It runs in a `copy-frame-timing` group with a `gpu` field.

A frame budget checked for heavy tours waits for real windows on the runner ([#236](https://github.com/Riso-platform-factory/YARD/issues/236)).

## Lifecycle Trace

The lifecycle trace is enabled in debug builds or whenever `<PREFIX>_LIFECYCLE` (for example, `YARD_LIFECYCLE`) is set and non-empty.

- Default filter is `info` (an invalid filter string logs a `WARN` and falls back to `info`).
- Output streams to `stderr` (colored on terminals) and to `<logs>/lifecycle.jsonl` via a dedicated background writer thread. The writer writes each record to the file before `stderr`, so the file is never behind what the terminal shows.
- `lifecycle.jsonl` holds at most 64 MiB. When the next record would pass that, the writer renames the file to `lifecycle.old.jsonl` (replacing an older one) and starts a new `lifecycle.jsonl` with a `cut` record; no record is split or lost. A group started before the cut ends in the new file. `stderr` is not limited.
- When a run opens its files, a `lifecycle.old.jsonl` from a prior run is removed. When the trace is disabled, any existing `lifecycle.jsonl` from a prior run is removed too.

### `lifecycle.jsonl` Format

Each line in `lifecycle.jsonl` is a JSON object tagged by `"kind"`:

- `run-start`: `t` (microseconds since start), `name`, `version`, `identifier`, `os`.
- `group-start`: `t`, `id`, `parent`, `name`, `fields`, `thread`.
- `line`: `t`, `group`, `level`, `target`, `message`, optional `known`, `fields`.
- `group-end`: `t`, `id`, `outcome` (`success`, `known-failure`, `failure`, or `interrupted`).
- `cut`: `t`, `file` (`lifecycle.old.jsonl`, where the earlier records of this run are). Only the file has it, as the first record after a cut.
- `run-end`: `t`.

Three top-level phase groups span the process lifetime: `app-startup`, `app-running`, and `app-shutdown`.

## Logging Conventions

- **Groups:** Wrap each main operation in `tracing::info_span!("<slug>", fields...)`, entered while the work runs. Use a stable slug for the span name and put instance data in fields. Never emit a retrospective span after work has already finished.
- **Levels:**
  - `tracing::debug!` for steps inside a group.
  - `tracing::trace!` for high-frequency work (per frame, per keystroke, drag motion).
  - `tracing::info!` for expected refusals (such as an action blocked by a layout rule).
  - `log::warn!` for handled problems (missing optional files, unreadable user JSON, network errors).
  - `log::error!` only for bugs and real failures—every `ERROR` marks its enclosing group as `failure`.
- **A result you cannot pass on:** `yard_log::ResultExt::warn_on_err("save the draft")` logs one `WARN` with the file and line, never the error's own text, which may hold a path or a name. Where the failure is expected, write `.ok()` and say why in a comment. Do not write `let _ =`.
- **Async work:** Attach `.instrument(span)` to spawned futures so their lines stay inside their parent group.

## Testing Logs

- Capture with `yard_test`: `capture_trace`, `capture_logs`, and `capture_logs_on_all_threads` ([Testing](testing.md#checking-logs)). Write no subscriber or logger of your own, and install none for the whole process in a test.
- Tests that use these captures may share a test file. `capture_logs_on_all_threads` sees the whole process, so a test that uses it is alone in its file (`tests/<name>.rs`).
