# AGENTS.md

## YARD

- YARD is a platform, not an application. It holds strong engines on which other software is built. Applications and their features are built on it, and are not part of it.
- It is written in Rust, with [GPUI](https://gpui.rs/) for the user interface, and follows Zed's design. Read how Zed solves a problem before designing a solution.

## Two Workflows: Choose Before Any Work

A repository based on YARD is used in one of two ways. Identify which workflow applies to the user's request before changing any file:

1. **Building an Application on YARD (End Product):** Using YARD as a template to build, extend, test, or package an application in `app/<name>/` and `app/<name>/extensions/`.
2. **Contributing to YARD (Platform Development):** Designing, building, reviewing, or promoting platform engines (`crates/`), platform extensions (`extensions/`), workspace tooling (`tooling/`), tour examples (`examples/`), platform docs (`docs/`), or the sample fixture (`app/yard/`).

### Rules Common to Both Workflows

1. Do what was asked, and only that. When the work needs something that was not asked for, say so and wait.
2. Do not ask again what was already decided. Look in this file, in `docs/`, in the repository, and in what the user said before.
3. Change no file that the task does not need, an instruction file least of all.
4. Only the user's word commits or pushes a change (unless local operator instructions explicitly say otherwise). Each commit holds one concern.
5. Say what is true in every report: a failure with its output, a step that was skipped, a thing that was not verified.
6. Any UI you draw, whether in a platform part, a tour, an extension, or an application, follows [`docs/src/development/ui-design-rules.md`](docs/src/development/ui-design-rules.md). Read it before drawing anything:
   - spacing, type, and colors come from the scale and the theme tokens;
   - icons are Zed's set through `yard_ui::Icon`, never text glyphs or drawn shapes;
   - raised surfaces share one frame;
   - tours use the card template.

   Check the screen against its checklist before calling the work done.

---

## Workflow A: Building an Application on YARD (End Product)

Follow this workflow when building an end-user product from the YARD template (see `docs/src/getting-started.md`, `docs/src/building/`, and the window's regions in `docs/src/layout.md`).

### 1. Workspace Ownership

- Scaffold the application once from the repository root:
  ```sh
  cargo xtask new-app --name "<Name>" --identifier <reverse.domain> [--scheme <scheme>] [--icon <png>] [--version <semver>]
  ```
- Keep all application code inside `app/<name>/` and its feature crates inside `app/<name>/extensions/<extension>/`.
- In the root `Cargo.toml`, touch only `default-members` and `workspace.members` entries for `app/<name>/extensions/*` (plus `Cargo.lock`).
- Never modify YARD-owned paths (`crates/`, `extensions/`, `examples/`, `tooling/`, `docs/`, `app/yard/`, `production.json`, `AGENTS.md`, `LICENSE`, `.cargo/`, `.github/`). Keeping platform paths untouched allows `cargo xtask update` to merge upstream YARD fixes cleanly onto a review branch.

### 2. Architecture & Boundaries

- **Production platform only:** Developer applications under `app/<name>/` depend on YARD crates with `default-features = false`. They do not define a `dev` stage feature and are not tracked in `production.json`.
- **Extensions:** Implement product features as compiled-in Rust extensions registered in `app/<name>/src/startup.rs`, reaching the platform through `yard_shell::Extension`, `yard_ui`, `yard_settings`, `yard_state`, `yard_data`, `yard_http`, and `yard_log`.
- **GPL boundary:** Never depend directly on Zed's GPL-3.0-or-later crates (`ui`, `theme`, `icons`, `menu`). `yard_ui` is the only crate in the workspace permitted to wrap them, enforced across every workspace member by `cargo test -p yard --test gpl_boundary`.
- **The window's regions, not your own chrome.** A feature is an extension that contributes YARD's typed components to the window's regions ([The Window's Regions](docs/src/layout.md#the-windows-regions)). The shell draws the regions and the controls that follow from them:
  - a **view** in the left or right side bar (`ext.register_view`): the left side bar's views get their icons in the Activity Bar, and a side bar with a view gets its toggle in the title bar;
  - an **item** in the title bar, the status bar, or the Activity Bar (`ext.register_item`): an icon, a short text, a tooltip, and a click that runs an action or opens a popup. Nodes and trees do not go in the bars;
  - a **page** in the body (`ext.register_page`, `ext.open_page`): each open page is a tab with a close button in the middle of the title bar, and the selected page may claim the middle of the status bar (`ext.set_page_bars`);
  - the **root** (`ext.place_root`): the application's layout tree, shown in the body while no page is open. It is not a page and has no tab.

  Never draw a tab strip, a side bar, an Activity Bar, a title bar, or a status bar of your own, and never open another kind of window for preferences or tools: Settings and every other screen is a page in the main window. How the bars meet the side bars is the developer's choice in `application!()` ([Arranging the Bars](docs/src/layout.md#arranging-the-bars)); users do not rearrange it.
- **Settings are edited in the app.** Each settings section the user may change is registered with `ext.register_editable_settings`, and the user changes it on the Settings page (`settings_editor`). Nothing is designed for editing `settings.json` in another editor.
- **Every user-facing text is translated.** Strings come from the application's and its extensions' catalogs (`locales/<language>.json`, see [Translations](docs/src/building/translations.md)). Views and pages take their title with `title_key`, so it follows a live language switch.
- **The platform before your own infrastructure.** Data, state, secrets, HTTP, background jobs, dialogs, notifications, the tray, and the other services are in `docs/src/building/`. The application uses them and never writes a parallel version.

### 3. Steps for End-Product Changes

1. **Design.** Check `docs/src/building/` and `docs/src/layout.md` for existing platform capabilities before writing custom infrastructure. Decide which region each part of the feature goes in (view, item, page, or root). Surface assumptions and tradeoffs before implementing non-trivial changes.
2. **Implement with logging.** Every application and extension crate logs from the start with `yard_log` and `tracing` (see "Logging" below).
3. **Test.** Exercise extension behavior, state, settings, key bindings, and logs headlessly with `yard_test` (`TestApp`, `capture_trace`, `capture_logs`). Run new logging tests repeatedly (for example 20 times) to catch flakiness.
4. **Verify.** All checks must pass before reporting completion:
   ```sh
   cargo test -p <app> -p <each app extension>
   cargo test -p yard --test gpl_boundary
   cargo clippy --workspace --all-targets -- -D warnings
   cargo clippy --workspace --lib --bins -- -D clippy::disallowed_methods
   cargo fmt --all --check
   ```
5. **Run & package.** Run locally with `cargo run` (or ask the user to run it when working in a headless environment), and check the screen against the checklist of [`ui-design-rules.md`](docs/src/development/ui-design-rules.md). Build native installers/bundles only when the user asks, with `cargo xtask bundle <macos|linux|windows>`.

### 4. When YARD Lacks Something or Has a Bug

- Do not change a YARD-owned path to fix it, and do not hide it behind a workaround in the application.
- Stop and tell the user what is missing or wrong, how to reproduce it, and what the application needs. It becomes an issue in [YARD](https://github.com/Riso-platform-factory/YARD/issues) and is fixed in YARD by Workflow B.
- The application takes the fix with `cargo xtask update` ([Upstream Updates](docs/src/development/upstream-updates.md)).
- A workaround in the application is written only when the user agrees, marked with `// TODO(<slug>): <what is missing>. <what unblocks it>.` and the YARD issue's link on the line below.

---

## Workflow B: Contributing to YARD (Platform Development)

Every change to the YARD platform itself follows these steps in order. No step is skipped, and no step starts before the one before it is done.

1. **Proposal.** Before any code, write `.temp/<slug>-proposal.html`: what the work adds and why, the design with its sources (Zed first), the parts, how each is checked, and what is left out. Nothing is built until the user approves it.
2. **Foundation.** Build the part in `src/dev/`, with its tests and its logging. Nothing is committed.
3. **In the application.** Wire the part into `app/yard`, in the place where it belongs in production, not in a harness beside the application.
4. **Test extension.** A crate in `examples/` exercises the part through the running application, with a `README.md` that gives each case, its command, and what to look for.
   - It registers its tour in the dev tour catalog (`app/yard/src/dev/tours.rs`): the tour is listed in the **Tours** side bar view, opens as a page with its tab, and acts only when its page is first shown or its buttons are pressed. Cases are chosen by the extension's own parameters: its variable opens its tab on that case at start. A tour about the window or the startup runs in its own window instead, from its tab's **Run in its own window** button or with its variable set.
   - It has a `storyboard.toml` and a `doc_page` in the catalog. The lead records its GIF on macOS with `cargo run -p screenshot --features record -- record --all` and embeds it under its feature page's title and in `docs/src/tours.md` ([`tour-gifs.md`](docs/src/development/tour-gifs.md)); `cargo test -p yard --test tour_gifs` checks all of it.
   - Nothing is staged to look like something else. Every group surrounds work that runs, and every error is one that really happens.
5. **Review.** Passing tests alone do not show that the code does the right thing:
   - Read the whole diff.
   - Run every check:
     ```sh
     cargo test --workspace
     cargo test --workspace --no-default-features
     cargo check -p yard --no-default-features
     cargo clippy --workspace --all-targets -- -D warnings
     cargo clippy --workspace --lib --bins -- -D clippy::disallowed_methods
     cargo fmt --all --check
     ```
   - Run new logging tests repeatedly (for example 20 times).
   - Run the application with every case of the test extension, and inspect both what it shows and what it logs.
   - Try to break what the change must guarantee; fix every finding and review the result again.
6. **User acceptance.** Report what changed, how to run each case, what was seen when running them, what differs from what was asked, what was not verified, and what is deferred.
   - Write `.temp/<slug>-acceptance.html`, every claim backed by evidence (screenshots, logs and lifecycle traces, saved files, check outputs) kept in `.temp/<slug>-acceptance/` and linked from the page.
   - Wait for the user's approval.
7. **Commit**, only after the user approves. Never push unless the user asks.
   - **Hand tests on the other systems.** When the application was run on one system, record what could not be run by hand in [YARD-testing](https://github.com/Riso-platform-factory/YARD-testing):
     - Open one issue per remaining system from the repository's template, titled `<System>: <slug> (#<n>)`, naming the commit where the test extension is under review and listing every case from the extension's `README.md` with expected behavior, plus a row in that repository's `README.md`.
     - Add automated tour cases in `features/<slug>/` so **YARD desktop tours** runs them on Linux and Windows runners and posts results on the issues; a person confirms on a real desktop only what the runner cannot show.
     - Link the issues from the acceptance report and the feature's roadmap row. A change already fully covered by runner checks needs no issue; say so in the report.
     - Any failure recorded there becomes a YARD issue and a review finding. Promotion does not wait for hand tests.
8. **Promotion**, only when the user says to promote that part, in this order:
   - move the part out of `dev/`, and drop `#![cfg(feature = "dev")]` from its integration tests;
   - leave nothing under review (`UNDER_REVIEW` empty); the test extension stays listed in `app/yard/src/dev/review.rs`, so its tab is still in the tour list of `cargo run -p yard dev`;
   - run the tests once before stamping, to see them refuse the part, then stamp it;
   - check that the moved files are byte for byte what the user approved;
   - run `cargo run -p yard` and `cargo run -p yard dev`;
   - commit the promotion on its own.
9. **What is deferred** gets a comment at its place: `// TODO(<slug>): <what is missing>. <what unblocks it>.` The slug names the work.
   - Each slug has exactly one open GitHub issue, and the line right under every TODO links it: `// https://github.com/Riso-platform-factory/YARD/issues/<n>`.
   - The issue says whether YARD can fix it now. If YARD cannot, the issue gives the full reason: upstream, a decision, or other work.
   - When the work is done, the TODO and its link go, and the issue is closed.
10. **When a feature is done** (committed, and again when promoted), sync three places in the same session:
    - **The docs:** the contract under `docs/src/development/`, its entry in `docs/src/SUMMARY.md`, and the row in `docs/src/development/platform-roadmap.md`.
    - **The wiki:** the [YARD wiki](https://github.com/Riso-platform-factory/YARD/wiki) (`YARD.wiki.git`) — update developer-facing pages (`Extension-API`, `Test`, `Create-an-App`, etc.) and `Roadmap`.
    - **`.temp/roadmap.html`:** the row's status, matching `platform-roadmap.md` (not committed).

### Stages: dev and production (Platform Crates Only)

- Platform code (`crates/`, `extensions/`, and `app/yard/`) is in one of two stages: **Production** (reviewed and approved by the user, in `src/`) and **Dev** (everything else, in `src/dev/` declared in `src/dev.rs`).
- Only the user moves code to production, after reviewing it. Production code uses only production code.
- A part is the unit of review and promotion: one top-level module of a crate, `src/<name>.rs` and `src/<name>/` with everything in it, named `<crate>/<name>`.
- The root file of a crate and `src/dev.rs` hold no code of their own: only module declarations, re-exports, attributes, and `fn main` in a binary. `feature = "dev"` is written only in these files.
- Every platform crate has a `dev` feature, on by default. Workspace crates depend on each other with `default-features = false`, and a crate's `dev` turns on `<dep>/dev`. Thus `cargo check -p yard --no-default-features` builds `yard` without any dev code and must succeed.
- `production.json` holds a fingerprint of every file of every production part. `cargo test -p yard` fails when a file outside `dev/` is unlisted, modified, or missing. Changing an existing production part requires showing the user what changes and why, and re-stamping only after approval.
- Stamp a promoted or approved part with:
  ```sh
  YARD_PROMOTE=<crate>/<part>[,<crate>/<part>…] cargo test -p yard --test stages what_is_outside_dev_is_in_production
  ```
- Integration tests in `tests/` for a dev part start with `#![cfg(feature = "dev")]` and drop that attribute upon promotion, so `cargo test --workspace --no-default-features` runs production tests alone and passes.
- Test files (`tests.rs`, `*_tests.rs`, `testing.rs`, `tests/`), `examples/`, workspace tooling (`tooling/`, such as `cargo xtask`), and developer applications under `app/<name>/` (other than `app/yard/`) have no stage.

### Writing the Code

These rules come from a review of YARD's core against Zed (2026-12-22): most of its complexity was where YARD invented a structure and then patched it, while Zed had a simpler one. New code follows them. Older code is brought in line by the core rounds of the [stability roadmap](docs/src/development/stability-roadmap.md), not in changes that do not need it.

**Design and review**

1. Before designing or fixing a component, read Zed's counterpart at the pin, and name its state owner and structure in the proposal. A difference from Zed needs a reason.
2. After two review rounds that patch the same part, stop patching: compare its structure with Zed's and simplify it before adding another fix. A reviewer first asks what can be removed. An edge case of low priority becomes an issue, not another round.

**State and structure**

3. State that belongs to a window lives in an entity owned by that window's root view. A `Global` holds only what the whole application shares.
4. A function that acts on a window takes `&mut Window` (or a window handle in async code). It never looks up a current window.
5. Prefer `Entity<T>` with `cx.notify`, `cx.subscribe`, and stored `Subscription`s over `Rc<RefCell<T>>` shared through closures.
6. Never keep two maps with the same key that must be cleaned together; keep one struct per key.
7. `render` only reads state: no entity update, notify, global write, toast, or focus change. Do that work in the event, observer, or subscription that caused it.
8. A behaviour that every control needs (focus, disabled, accessibility, forced colours) is written once in the shared control wrapper. A component's file holds only its own look and value.
9. Components ask for colours by role and state from one function. No component branches on the theme's kind or indexes a palette by number.
10. Two components that edit, select, or lay out the same kind of data share one engine with a mode. They never carry parallel copies of its methods.
11. When a function takes a `bool` or compares a name to choose its behaviour in more than two places, split it into types or data that the caller supplies.

**Errors, logs, and tests**

12. Never discard a `Result` with `let _ =`. Propagate it, log it (a `WARN` for a handled problem, an `ERROR` for a failure), or use `.ok()` with a comment that says why the failure is expected.
13. Code that only tests call is behind `#[cfg(any(test, feature = "test-support"))]`. Production carries no counter, snapshot, or global for a test.
14. Tests check what a user or a caller can observe. Log tests check only that a main operation opens its group and reports failures at the right level.
15. Report an event once, where it is handled: a lower layer returns a typed error, and its caller logs it inside the span that already holds the ids.

**Threads, comments, and commits**

16. Do not run blocking work on the foreground thread: `std::process::Command`, file or network IO, `block_on`, or `thread::sleep`. Run it on the background executor. `clippy.toml` lists these calls, and `cargo clippy --workspace --lib --bins -- -D clippy::disallowed_methods` refuses them outside tests; a call that may block where it is gets `#[allow(clippy::disallowed_methods, reason = "…")]` saying why (it runs on the background executor, on a named worker thread, or at startup before the event loop).
17. A comment gives a reason that the code cannot show. Remove comments that restate the code, the contract, or the review history.
18. One commit does one thing. A refactor goes in its own commit, before the feature that needs it, and changes no behaviour.

---

## Running

- After `cargo xtask new-app`, `cargo run` runs the developer's application (`default-members = ["app/<name>"]`).
- `cargo run -p yard` runs the sample application with production code only.
- `cargo run -p yard dev` runs production code plus the single part named by `UNDER_REVIEW` in `app/yard/src/dev/review.rs`, and shows the **Tours** view in the left side bar: every tour in `examples/` is a tab opened from it or from the command palette (**Tours: Open <title>**). A tour's variable opens its tab at start.
- A test extension in `examples/` exercises the part under review through `app/yard`, driven by its own CLI/env parameters, and acting only once its tab is opened. Only the dev tour catalog (`app/yard/src/dev/tours.rs`, which `review.rs` reads) lists it; `examples/` crates have no stage and are never in production.
- Platform extensions in `extensions/` (such as `command_palette`) have stages, parts, tests, and logging like engines in `crates/`. They reach the platform only through `yard_shell::Extension` and `yard_ui`, and never depend on Zed's GPL crates.

## The Product

- An engine never hardcodes what belongs to the application built on it: its name, its version, the names of its files, or the names of its environment variables. The application passes them to the engine at runtime, and an engine derives its own names from them (for example `<name>.log`, `<NAME>_HOME`, and `<NAME>_LIFECYCLE`).
- An application reads its product identity at build time from `product.toml` (or the file named by `PRODUCT_CONFIG=<path>` when packaged) via `yard_build_config::build_script::run()`, exposing `PRODUCT_NAME`, `PRODUCT_VERSION`, and related constants.

## Logging

Every crate—both platform engines and application extensions—logs from the start, not as a later addition. No crate and no part is exempt. There are two logs in `yard_log`:

- **Diagnostic log (`log` macros):** anything that helps diagnose a problem later, kept on disk in `<name>.log`. Use `log::error!` for bugs and failures, `log::warn!` for problems that were handled.
- **Lifecycle trace (`tracing`):** shows developers what the code is doing, to check it against the design. Never stored beyond the current run.

Rules:

- Wrap each main operation of a crate in a lifecycle group: `tracing::info_span!("<slug>", fields…)`, entered for the duration of the work. The name is a slug that describes the work (such as `layout-resolve`), and instance data goes in fields, not in the name.
- Log the steps inside a group with `tracing::debug!`, and high-frequency work (per frame, per keystroke) only with `tracing::trace!`.
- Log an `ERROR` only for real failures. A handled problem is a `WARN`, and an expected refusal (such as a user action that breaks a rule) is a `tracing::info!`, because every `ERROR` marks its group as failed.
- Async work that belongs to a group is spawned with `.instrument(span)` so its lines stay in that group.
- A group surrounds the work it names while that work runs. Never write a group afterwards to describe work that already ran. `yard_log::start` runs first of all, before the logs directory is known, and keeps what is logged until `yard_log::open_files` can write it, so even the earliest work logs as it runs.
- Quieter is not silent: high-frequency work still logs at `trace`, and a problem logged once in the diagnostic log still appears in the lifecycle trace every time it happens.

Testing logs:

- Logging is part of the behavior, so test that the main operations open their groups and log at the right levels.
- Tests that capture `tracing` output use `tracing::subscriber::with_default`. Do not install a process-wide subscriber in a test that shares its binary with other tests: tests run in parallel in one process, and a global subscriber makes them flaky. Only a test of work that runs on other threads may install one, and it is alone in its own integration test file.
- A test that captures `tracing` output must not run in parallel with another test that reaches the same log lines, even one that captures nothing. `tracing` caches, per log line, whether anyone listens, and a thread without a subscriber that reaches the line first caches "nobody". Either put the test alone in its own integration test file, `tests/<name>.rs`, or make every test of the binary take one shared lock.
- A test that installs a process-wide `log` logger (`log::set_logger`) goes in its own integration test file, `tests/<name>.rs`, which Cargo builds as a separate binary.
- `yard_test`'s `capture_trace` and `capture_logs` keep these rules for you: they install one inert router and logger per binary, and take one shared lock, so tests that use them may share a binary. Such a binary installs no global subscriber or logger of its own.
- Run new logging tests repeatedly (for example 20 times) before calling them done, to catch flakiness.

---

Behavioral guidelines to reduce common LLM coding mistakes. Merge with project-specific instructions as needed.

**Tradeoff:** These guidelines bias toward caution over speed. For trivial tasks, use judgment.

## 1. Think Before Coding

**Don't assume. Don't hide confusion. Surface tradeoffs.**

Before implementing:
- State your assumptions explicitly. If uncertain, ask.
- If multiple interpretations exist, present them - don't pick silently.
- If a simpler approach exists, say so. Push back when warranted.
- If something is unclear, stop. Name what's confusing. Ask.

## 2. Simplicity First

**Minimum code that solves the problem. Nothing speculative.**

- No features beyond what was asked.
- No abstractions for single-use code.
- No "flexibility" or "configurability" that wasn't requested.
- No error handling for impossible scenarios.
- If you write 200 lines and it could be 50, rewrite it.

Ask yourself: "Would a senior engineer say this is overcomplicated?" If yes, simplify.

## 3. Surgical Changes

**Touch only what you must. Clean up only your own mess.**

When editing existing code:
- Don't "improve" adjacent code, comments, or formatting.
- Don't refactor things that aren't broken.
- Match existing style, even if you'd do it differently.
- If you notice unrelated dead code, mention it - don't delete it.

When your changes create orphans:
- Remove imports/variables/functions that YOUR changes made unused.
- Don't remove pre-existing dead code unless asked.

The test: Every changed line should trace directly to the user's request.

## 4. Goal-Driven Execution

**Define success criteria. Loop until verified.**

Transform tasks into verifiable goals:
- "Add validation" → "Write tests for invalid inputs, then make them pass"
- "Fix the bug" → "Write a test that reproduces it, then make it pass"
- "Refactor X" → "Ensure tests pass before and after"

For multi-step tasks, state a brief plan:
```
1. [Step] → verify: [check]
2. [Step] → verify: [check]
3. [Step] → verify: [check]
```

Strong success criteria let you loop independently. Weak criteria ("make it work") require constant clarification.

---

**These guidelines are working if:** fewer unnecessary changes in diffs, fewer rewrites due to overcomplication, and clarifying questions come before implementation rather than after mistakes.
