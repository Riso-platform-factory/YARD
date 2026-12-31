# log_tour

A test extension for the log engine, `yard_log`. When `app/yard/src/dev/review.rs` lists it among the extensions it passes to the startup, and `app/yard/Cargo.toml` depends on it, `cargo run dev` loads it into the running app. The log engine is in production, so it is not loaded now; add both lines back to check the log engine again. In `cargo run -p yard dev` it is the **Log** tab, which explains each case and has a **Run in its own window** button per case; the tab itself does nothing. With `LOG_TOUR` set, it runs as below, and the tour list does not claim the root. With a case, it exercises the engine through work that really runs.

It has no stage and is never in production.

## Cases

The case is chosen with the environment variable `LOG_TOUR`. An unknown case logs a WARN that names the known ones.

| Command | What to look for |
|---|---|
| `LOG_TOUR=levels cargo run dev` | Nested groups; a WARN whose group still succeeds (✓); an expected refusal at INFO; an ERROR that fails its group (✗); async work that stays in its group; a window opened and then closed, after which GPUI's known error is marked ⚠. The app runs until its window is closed, then `app-shutdown` and `run-end`. |
| `LOG_TOUR=panic cargo run dev` | A panic on the main thread: every open group and the phase fail (✗), and `run-end` is written before the process aborts. |
| `LOG_TOUR=panic-thread cargo run dev` | A panic on a background thread: its group fails (✗), and the app keeps running. |
| `LOG_TOUR=interrupt cargo run dev` | The process exits while groups are open: they end as interrupted (⊘), then `run-end`. |
| `LOG_TOUR=hangs cargo run dev` | A card with **Block the UI for 6 seconds** and **Copy Frame Timing**. Blocking freezes the window for 6 seconds (the debug build's hang threshold is 5 seconds), then the status says the UI has resumed, and `yard.log` has one `WARN` `hang trigger=threshold … stall_ms=6…` whose contributors include a `log_tour/src/…` location. **Copy Frame Timing** puts the report on the clipboard and shows a toast. At quit `yard.log` has the `hang summary` line. No absolute path appears. |

The log filter is a parameter of the app, not of the extension:

| Command | What to look for |
|---|---|
| `YARD_LIFECYCLE=trace LOG_TOUR=levels cargo run dev` | The tour's own DEBUG and TRACE steps. By default, only the crates under review log at DEBUG. |
| `YARD_LIFECYCLE=info,yard_log=debug LOG_TOUR=levels cargo run dev` | The log engine's own DEBUG lines, such as the files it opened. |
| `YARD_LIFECYCLE='info,[' cargo run dev` | A WARN that the filter is invalid, and the fallback to `info`. |

Each run prints the folder of its log files first: `yard.log` and `lifecycle.jsonl`.

The rotation of `yard.log` to `yard.log.old` cannot be seen in one run over a fresh folder. The test `crates/yard_log/tests/rotation.rs` covers it.

## Removing it

Remove it from the list of extensions in `app/yard/src/dev/review.rs` and from the dependencies in `app/yard/Cargo.toml`, and the app runs as it should without it.
