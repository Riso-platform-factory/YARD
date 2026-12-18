<div align="center">
  <img src="app/yard/icon.png" alt="YARD logo" width="112" />
  <h1>YARD</h1>
  <p><strong>Build GPU-rendered, native desktop applications in pure Rust.</strong></p>
  <p>
    YARD (<em>Yet Another Rust Desktop</em>) is a cross-platform desktop platform built on
    <a href="https://gpui.rs/">GPUI</a> and modeled after <a href="https://zed.dev/">Zed</a>—giving
    your application layout, windows, theming, native OS APIs, and bundling out of the box.
  </p>
  <p>
    <a href="#quick-start">Quick Start</a> &bull;
    <a href="#features">Features</a> &bull;
    <a href="#architecture">Architecture</a> &bull;
    <a href="#roadmap">Roadmap</a> &bull;
    <a href="docs/src/getting-started.md">Documentation</a> &bull;
    <a href="https://github.com/Riso-platform-factory/YARD/wiki">Wiki</a>
  </p>
  <p>
    <img src="https://img.shields.io/badge/Rust-2024-orange?logo=rust" alt="Rust 2024" />
    <img src="https://img.shields.io/badge/UI-GPUI-5865F2" alt="GPUI" />
    <img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux%20%7C%20Windows-blue" alt="Platforms: macOS, Linux, Windows" />
    <img src="https://img.shields.io/badge/license-GPL--3.0--or--later-green" alt="License: GPL-3.0-or-later" />
  </p>
  <p>
    <img src="docs/src/images/yard-tour.gif" alt="The YARD sample app on macOS: the command palette, the settings editor, a live switch to the dark theme, and a live switch to Vietnamese" width="960" />
  </p>
  <p><sub>The sample app (<code>cargo run -p yard</code>) on macOS: the command palette, the settings editor, the dark theme and Vietnamese, each switched live.</sub></p>
  <p><a href="docs/src/tours.md">Every tour, recorded</a></p>
</div>

---

## Why YARD?

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>GPU-Rendered UI</h3>
      No embedded browser or webview. YARD renders natively on the GPU through <a href="https://gpui.rs/">GPUI</a> with a UI kit adapted from <a href="https://zed.dev/">Zed</a>.
    </td>
    <td width="50%" valign="top">
      <h3>Pure Rust, End-to-End</h3>
      Applications are composed of compiled-in Rust extensions sharing one process—no JS bridge, no IPC serialization layer, and no runtime plugin overhead.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Cross-Platform Native</h3>
      Build and package native desktop binaries for <strong>macOS, Linux, and Windows</strong> from a single codebase and a single <code>product.toml</code>.
    </td>
    <td width="50%" valign="top">
      <h3>Modular Engines</h3>
      Focused platform crates handle layout, windows, settings, theming, keymaps, persistence, HTTP, logging, and updates—keeping application features out of platform code.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Production-Gated Stages</h3>
      Strict <code>dev</code> vs. <code>production</code> separation enforced by file fingerprints in <code>production.json</code>, with Zed's GPL dependencies isolated inside <code>yard_ui</code>.
    </td>
    <td width="50%" valign="top">
      <h3>Testable &amp; Open Source</h3>
      Ships with a headless GPUI test kit (<code>yard_test</code>), interactive tour extensions in <code>examples/</code>, and full documentation under <code>GPL-3.0-or-later</code>.
    </td>
  </tr>
</table>

---

## Quick Start

### Create an Application

Scaffold a new application in `app/<name>/` alongside the sample app and run it:

```sh
cargo xtask new-app --name "North Star" --identifier com.acme.northstar
cargo run
```

Package it into a native installer or bundle for your current OS:

```sh
cargo xtask bundle macos    # .app, optional --zip and .dmg (+ Developer ID signing & notarization)
cargo xtask bundle linux    # .tar.gz with .desktop entry, icons, and install.sh
cargo xtask bundle windows  # Inno Setup installer (.exe) and portable .zip (+ Authenticode signing)
```

### Run the Sample Application

```sh
cargo run -p yard                            # production code only
cargo run -p yard dev                        # production code + the part currently under review
YARD_HOME=/tmp/yard-test cargo run -p yard   # isolated config, data, and logs
```

### Write an Extension

Applications compose features as compiled-in extensions using `yard_shell::Extension`:

```rust
pub fn init(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    ext.register_settings::<MySettings>(cx);
    let handle = ext.clone();
    ext.on_action::<Ping>(cx, move |_action, window, cx| {
        let toast = yard_ui::Toast::new(yard_ui::ToastKind::Info, "Pong");
        handle.show_toast(toast, window, cx);
    });
}
```

See [Getting Started](docs/src/getting-started.md) and [Extensions](docs/src/building/extensions.md) for the full walkthrough.

---

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Desktop Bundler</h3>
      <code>cargo xtask bundle</code> packages native installers and bundles for macOS (<code>.app</code>, <code>.zip</code>, <code>.dmg</code>), Linux (<code>.tar.gz</code>, <code>.desktop</code>), and Windows (Inno Setup <code>.exe</code>, <code>.zip</code>) with signing and notarization from <a href="docs/src/building/product-config.md"><code>product.toml</code></a>.
    </td>
    <td width="50%" valign="top">
      <h3>Scaffolding &amp; Upstream Updates</h3>
      <code>cargo xtask new-app</code> generates a standalone app crate with starter tests; <code>cargo xtask update</code> merges later YARD fixes onto a review branch without touching your application code.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Compiled-In Extension System</h3>
      Namespaced <code>yard_shell::Extension</code> handles govern components, slots, actions, settings, URL handlers, and runtime extension toggles in <code>settings.json</code>—with a bundled Command Palette.
    </td>
    <td width="50%" valign="top">
      <h3>Workspace Layout &amp; Windowing</h3>
      Splits, tabs, drag-and-drop tab movement, zoom, named layouts, persistent user layers, multi-window sessions, drawn window controls on Linux/Windows, modals, toasts, prompts, and unsaved-work close guards.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>UI Kit &amp; Theming</h3>
      GPUI components wrapped behind <code>yard_ui</code>'s GPL boundary, bundled IBM Plex Sans and Zed One Dark/Light themes, automatic OS appearance tracking, custom user themes, and configurable density.
    </td>
    <td width="50%" valign="top">
      <h3>Typed Settings &amp; Keymaps</h3>
      Strongly-typed JSON sections in <code>settings.json</code> and <code>keymap.json</code> overrides with live reload, directional focus, key contexts, and atomic writes.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>State, SQLite Data Store &amp; Secrets</h3>
      Per-node state, extension key-value stores, a per-application SQLite database (<code>yard_data</code>) with scoped migrations off the UI thread, and OS credential storage (Keychain, Secret Service, Credential Manager).
    </td>
    <td width="50%" valign="top">
      <h3>Native OS Integrations</h3>
      System tray icons and action menus, OS notifications, native open/save file dialogs, autostart at login, custom URL schemes with single-instance forwarding, and allow-listed external URL/path opening.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Shared HTTP Client &amp; Self-Updater</h3>
      Logged HTTP client (<code>yard_http</code>) wired to OS root CAs (<code>rustls-platform-verifier</code>) and proxy settings, plus built-in update checking and installation (<a href="docs/src/building/updates.md"><code>yard_update</code></a>, currently macOS).
    </td>
    <td width="50%" valign="top">
      <h3>Observability &amp; Extension Test Kit</h3>
      Diagnostic logs (<code>&lt;Name&gt;.log</code>), structured JSONL lifecycle traces (<code>yard_log</code>), and a headless GPUI test harness (<code>yard_test</code>) with isolated directories and log capture.
    </td>
  </tr>
</table>

---

## Architecture

### Workspace Layout

| Path | Role |
|---|---|
| `crates/` | Core platform engines (`yard_product`, `yard_build_config`, `yard_paths`, `yard_log`, `yard_settings`, `yard_layout`, `yard_state`, `yard_data`, `yard_http`, `yard_i18n`, `yard_migrate`, `yard_keymap`, `yard_ui`, `yard_shell`, `yard_update`, `yard_app`, `yard_test`) |
| `extensions/` | Platform extensions shipped with YARD (`command_palette`, `settings_editor`) |
| `app/yard/` | Sample application and composition root (`app/yard/src/dev/review.rs` stages parts under review) |
| `examples/` | Interactive tour and test crates exercising each engine through the running app, and `pocket_tasks`, a standalone worked example application |
| `tooling/xtask/` | Workspace automation (`new-app`, `bundle`, `update`) |

### Production Engines

| Engine | Crates | Responsibilities |
|---|---|---|
| **Identity & Config** | `yard_product`, `yard_build_config` | `product.toml` parsing, validation, build script, and derived runtime names |
| **Paths & Logging** | `yard_paths`, `yard_log` | Platform directories, `<NAME>_HOME`, atomic file writes, diagnostic logs, JSONL lifecycle traces |
| **UI & Theming** | `yard_ui` | Sole GPL boundary to Zed's `ui`/`theme` crates; components, icons, fonts, themes, window chrome |
| **Layout & Shell** | `yard_layout`, `yard_shell` | Component trees, splits/tabs, windows, session restore, modals/toasts, close guard, file dialogs, notifications, tray, autostart, secrets, external open, URL routing |
| **Settings & Keymap** | `yard_settings`, `settings_editor`, `yard_keymap`, `command_palette` | Typed `settings.json` sections, the in-app Settings editor, `keymap.json` with live reload, directional focus, command palette |
| **Persistence & Network** | `yard_state`, `yard_data`, `yard_migrate`, `yard_http`, `yard_update` | Node/extension state, SQLite database with migrations, versioned migrations of saved JSON files, shared TLS/proxy HTTP client, macOS updater |
| **Translations** | `yard_i18n` | String catalogs per extension, live language switch, locale formats |
| **Startup & Testing** | `yard_app`, `yard_test` | Application boot sequence and headless GPUI test harness |

### Stages: Production and Dev

YARD separates platform code into two stages:

- **Production (`src/`):** reviewed and approved code. Production code depends only on production code.
- **Dev (`src/dev/`):** code under active development or review, enabled by the default `dev` Cargo feature.

[`production.json`](production.json) stores fingerprints of every file in every production part; `cargo test -p yard` fails if a production file is unlisted, modified without re-stamping, or removed. Developer applications generated by `cargo xtask new-app` under `app/<name>/` use production platform code only and are not gated by stages.

---

## Roadmap

YARD tracks engine work in [docs/src/development/roadmap.md](docs/src/development/roadmap.md) and desktop platform capabilities in [docs/src/development/platform-roadmap.md](docs/src/development/platform-roadmap.md).

| Area | Status | Highlights |
|---|---|---|
| **Core Engines & Desktop Essentials** | Shipped | Layout, windowing, theming, UI kit, settings, keymaps, command palette, logging, state, SQLite data store, HTTP client, OS secrets, tray, autostart, file dialogs, notifications, close guard, external open, URL schemes, `yard_test`, `new-app`, `bundle`, `update` |
| **Accessibility (`accessibility`)** | In Progress | AccessKit roles and labels across `yard_ui` components, verified with VoiceOver |
| **Desktop Polish & OS Integration** | Planned | File associations, app lifecycle (Dock reopen / zero-window mode), versioned data migrations, dedicated cache dir, full keyboard navigation, non-US keyboard layouts, OS High Contrast / Reduced Motion preferences |
| **App Tooling & Enterprise** | Planned | Settings editor UI & JSON schema, `i18n` & BiDi/RTL, managed IT policy layers, opt-in telemetry consent & native crash reports |
| **Store & Package Formats** | Planned | macOS universal binaries (`lipo`), Mac App Store sandboxed `.pkg`, Windows MSIX, Linux Flatpak / `.deb` / `.rpm`, OS privacy usage descriptions |
| **Release Automation** | Deferred | Generated CI/release workflows (`ci`, `release-local`, `release-workflow`, `release-updates`, `channels`, `release-hosts`) |

**Explicitly not planned:** an embedded webview (GPU rendering via GPUI is the point of YARD) and runtime WebAssembly plugin loading (compiled-in extensions with `extension-toggle` cover modularity).

---

## Checking & Verification

```sh
cargo test --workspace
cargo test --workspace --no-default-features
cargo check -p yard --no-default-features       # build without any dev code
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

---

## Documentation

- [Getting Started](docs/src/getting-started.md) — create, run, and structure a YARD application
- [Building an Application](docs/src/SUMMARY.md) — [Product Config](docs/src/building/product-config.md), [Extensions](docs/src/building/extensions.md), [UI Kit](docs/src/building/ui-kit.md), [Bundling](docs/src/building/bundling.md), and [Updates](docs/src/building/updates.md)
- [Developing YARD](docs/src/development.md) — workspace ownership, stages, GPL boundary, and runner checks
- [Engineering Workflow (`AGENTS.md`)](AGENTS.md) — review, staging, logging, and promotion rules
- [YARD Wiki](https://github.com/Riso-platform-factory/YARD/wiki) — developer guides and roadmap overview

## License

YARD is licensed under [GPL-3.0-or-later](LICENSE).
