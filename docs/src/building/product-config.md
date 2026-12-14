# Product Config

YARD engines never hardcode an application's name, version, file names, or environment variables. Every product-specific value comes from a build-time TOML file (`product.toml`) and is passed to the engines at runtime.

## `product.toml`

Place `product.toml` in the application's crate directory (for example `app/<name>/product.toml`, or `app/yard/product.toml` for the sample). `product.toml` is the single source of the product version; the crate's version in `Cargo.toml` is not read. Nothing sets `PRODUCT_CONFIG` by default; set `PRODUCT_CONFIG=<path>` in the environment to build with a different config file (as `cargo xtask bundle --config` does).

```toml
name = "yard"
version = "0.1.0"
identifier = "vn.risotech.yard"
url_scheme = "yard"
icon = "icon.png"
```

All top-level keys are validated strictly; unknown keys fail the build.

| Key | Required | Rules |
|---|---|---|
| `name` | yes | Non-empty string containing at least one ASCII letter or digit |
| `version` | yes | Non-empty version string; must be valid semver when `update_url` is set; on Windows major, minor, and patch must each be at most `65535` |
| `identifier` | yes | Reverse-domain identifier: at least two dot-separated labels of ASCII letters, digits, and `-`, not starting or ending with `-` |
| `url_scheme` | yes | Starts with a lowercase ASCII letter, followed by lowercase ASCII letters, digits, `+`, `-`, or `.` |
| `icon` | yes | Path relative to `product.toml` pointing to a square PNG at least `512 × 512` pixels |
| `update_url` | no | `https://` URL (or `http://` only for `127.0.0.1` or `localhost`) pointing to a release JSON file (see [Updates](./updates.md)) |
| `[release]` | no | Optional packaging and signing configuration (see [Bundling](./bundling.md#signing-and-notarization)) |
| `[[file_types]]` | no | File types the application opens: `name`, `extensions`, `mime_type`, and optional `role` and `rank` (see [Opening Files](./opening-files.md)) |
| `[release.linux]` | no | Desktop metadata and Linux package fields (see [Linux Release](#linux-release)) |
| `[release.windows.msix]` | no | The MSIX package identity: `identity_name`, `publisher`, `publisher_display_name`, optional `version` (see [Bundling](./bundling.md#msix)) |
| `[permissions.macos]` | no | Privacy usage descriptions, their translations, and resource access for macOS (see [macOS Privacy Permissions](#macos-privacy-permissions)) |

### Linux Release

```toml
[release.linux]
comment = "A platform for desktop applications"
categories = ["Utility", "Development"]
metainfo = "metainfo.xml"
license = "GPL-3.0-or-later"
license_file = "LICENSE"
description = "A longer description for package managers."
maintainer = "Example Maintainer <maintainer@example.invalid>"
```

| Key | Used by | Rules |
|---|---|---|
| `comment` | every Linux build | The desktop entry's `Comment` |
| `categories` | every Linux build | Distinct categories registered in the desktop menu specification, at least one of them a main category; `Audio` or `Video` also needs `AudioVideo` |
| `metainfo` | every Linux build | Path relative to `product.toml` to the application's AppStream template; the bundle fills in its id, name, version, and launchable |
| `network` | Flatpak | `true` grants the sandbox network access; default `false` |
| `license` | `.deb`, `.rpm` | Non-empty single-line licence expression |
| `license_file` | `.deb`, `.rpm` | Path relative to `product.toml` to a readable licence file |
| `description` | `.deb`, `.rpm` | Non-empty single-line package description; `comment` is used when it is absent |
| `maintainer` | `.deb` | Non-empty single-line maintainer, for example `Name <address>` |

All keys are optional, and a `product.toml` without the section still bundles the tarball; `.deb` and `.rpm` refuse to start without `license`, `license_file`, and a description, and the `.deb` also without `maintainer`. Errors name the field (see [Bundling](./bundling.md#linux)).

### macOS Privacy Permissions

An application that uses the camera, microphone, location, contacts, calendars, photos, or Apple Events on macOS must say why in its `Info.plist`, and a signed application must also carry the matching entitlement. Declare both in `product.toml`:

```toml
[permissions.macos]
development_region = "en"
resource_access = ["camera", "audio_input"]

[permissions.macos.usage_descriptions]
NSCameraUsageDescription = "Capture photos to attach to your notes."
NSMicrophoneUsageDescription = "Record audio to attach voice notes to your notes."

[permissions.macos.localizations.vi]
NSCameraUsageDescription = "Chụp ảnh để đính kèm vào ghi chú của bạn."
NSMicrophoneUsageDescription = "Ghi âm để đính kèm lời nhắn thoại vào ghi chú của bạn."
```

- **`usage_descriptions`:** the `NS*UsageDescription` keys Apple defines for camera, microphone, location, contacts, calendars, photos, Bluetooth, local network, screen and system audio capture, Apple Events, speech recognition, and motion. Unknown keys, empty text, and characters XML cannot hold fail the build, naming the field.
- **`localizations.<language>`:** translations of keys declared in `usage_descriptions`, with `development_region` set. The base text is the fallback.
- **`resource_access`:** `camera`, `audio_input`, `location`, `contacts`, `calendars`, `photos_library`, `apple_events`, each needing its usage description. They become the Hardened Runtime entitlements; together with a custom `[release.macos].entitlements` file they are refused.

The section is checked on every system, so a bad one fails the build on Linux and Windows too, but only the macOS bundle uses it (see [Bundling](./bundling.md#macos)). Without it, the bundle is unchanged. `examples/os_permissions_fixture/` is a complete example with the commands that read the values back.

## Build Script (`yard_build_config`)

An application's `build.rs` is a single call:

```rust
fn main() {
    yard_build_config::build_script::run()
}
```

At build time it reads and validates `product.toml` (or `PRODUCT_CONFIG`), emits `cargo:rerun-if-changed` directives for the config and icon, and sets compile-time environment variables:

- `PRODUCT_NAME`
- `PRODUCT_VERSION`
- `PRODUCT_IDENTIFIER`
- `PRODUCT_URL_SCHEME`
- `PRODUCT_ICON` (absolute path to the PNG)
- `PRODUCT_UPDATE_URL` (empty string when `update_url` is omitted)

It also prepares platform icon assets in `OUT_DIR`:

- **Linux and FreeBSD:** writes a `256 × 256` `window_icon.png` for the runtime window icon.
- **Windows:** writes a multi-size `app.ico` (`16`, `24`, `32`, `48`, `64`, `256` px) and `app.rc`, and compiles and embeds the icon and version resource into the executable on Windows hosts only (cross-compiling for Windows from another host emits a Cargo warning and omits the resource).

## Product Identity and Derived Names (`yard_product`)

`yard_product::Product` holds `name`, `version`, and `identifier` without depending on GPUI. Every engine derives its names from `Product`:

- **Environment prefix (`Product::environment_prefix`):** `name` converted to uppercase with every non-ASCII-alphanumeric character replaced by `_` (for example, `"My App"` becomes `MY_APP`).
- **Home override variable (`Product::home_variable`):** `<PREFIX>_HOME`.
- **Lifecycle trace variable (`Product::lifecycle_variable`):** `<PREFIX>_LIFECYCLE`.
- **Diagnostic log filter variable:** `<PREFIX>_LOG`, constructed by `yard_log` from `product.environment_prefix()`.
- **Linux file and folder name (`Product::file_name` / `yard_product::file_name`):** `name` lowercased with runs of non-ASCII-alphanumeric characters collapsed into a single `-`.
- **Windows instance name (`yard_product::instance_name`):** derived from `identifier` for the single-instance mutex and named pipe.

`Product::new(name, version, identifier)` validates the identifier inside the `product` lifecycle trace group during startup.

### Side-by-Side Channels

To ship separate release channels side by side (for example, a preview channel alongside stable), give each channel its own product config with its own `name` (and distinct `identifier` and `url_scheme`). Because directories and log file names derive from `name`, each channel keeps separate configuration, data, and logs automatically.

## Application Directories

`yard_paths::Paths::from_env(&product)` resolves the three root directories of an application.

When `<PREFIX>_HOME` is set and non-empty (relative paths are resolved against the current working directory), it overrides all operating system defaults and XDG variables:

- Config: `<home>/config`
- Data: `<home>/data`
- Logs: `<home>/logs`
- Cache: `<home>/cache`

Otherwise, platform defaults apply:

| Directory | macOS | Linux / FreeBSD (`<name>` = `file_name`) | Windows (`XDG_*` ignored) |
|---|---|---|---|
| Config | `$XDG_CONFIG_HOME/<Name>` (if absolute) or `~/.config/<Name>` | `$XDG_CONFIG_HOME/<name>` or `~/.config/<name>` | `%APPDATA%\<Name>` |
| Data | `~/Library/Application Support/<Name>` | `$XDG_DATA_HOME/<name>` or `~/.local/share/<name>` | `%LOCALAPPDATA%\<Name>` |
| Logs | `~/Library/Logs/<Name>` | `<data>/logs` | `%LOCALAPPDATA%\<Name>\logs` |
| Cache | `~/Library/Caches/<Name>` | `$XDG_CACHE_HOME/<name>` (if absolute) or `~/.cache/<name>` | `%LOCALAPPDATA%\<Name>\Cache` |

The cache folder holds files that can be rebuilt; backups skip it and the OS may clear it. YARD creates it only when an extension asks for its subfolder with `ext.cache_dir(cx)`, which returns `Result<PathBuf, CacheDirError>` (see [cache-dir](../development/cache-dir.md)).

### Files Owned by `yard_paths`

- **Config directory:** `settings.json`, `keymap.json`, `themes/` (`Paths::themes_dir()`)
- **Data directory:** `layout.json`, `layouts/<name>.json`, `window.json`, `session.json`, `state.json`, `store/<extension>.json`, `instance/instance.sock`, `instance/instance.lock`
- **Logs directory:** `<Name>.log`, `<Name>.log.old`, `lifecycle.jsonl`

### Saved Files Across Versions

The data directory's JSON files each carry a `"version"`, read through `yard_migrate`:

- **An older file** is upgraded when it is loaded. The original is first kept as `<file>.v<n>.bak` beside it.
- **A corrupt file** is moved to `<file>.corrupt.bak`, and the application saves fresh state.
- **A file from a newer version** (after installing an older build), or one that cannot be read or upgraded, is never written during that run. The first window shows one warning toast with a "Show folder" button.

See [data-migrations](../development/data-migrations.md) for the rules and the logs.

`yard_paths::write_atomic(path, bytes) -> io::Result<()>` creates missing parent directories, writes to a temporary file in the target directory, syncs the file, renames it over the destination, and on Unix syncs the parent directory (skipped on Windows, where directories cannot be opened as files and NTFS journals the rename). Each call runs inside a `file-write{path}` trace group; failures log a `WARN` naming the path and error, remove the temporary file, and return the `io::Error` to the caller.

## Composition Root and Startup

The composition root wires the product config, startup, menus, and compiled-in extensions together. `yard_app` reads nothing at build time: the calling application constructs its `yard_app::Application` with `yard_app::application!()`, which expands in the application crate to read its `PRODUCT_*` variables and (on Linux and FreeBSD) embed `window_icon.png` from `OUT_DIR`, then passes it with the extension list and menu builder to `yard_app::run(application, extensions, menus)` (in the sample application `app/yard`, `yard::startup::application()` and `yard::startup::EXTENSIONS` provide this composition). `yard_app::run` initializes engines in order:

1. Starts logging (`yard_log::start`), validates `Product::new`, resolves `Paths::from_env`, and checks single-instance forwarding on Linux and Windows.
2. Opens log files (`yard_log::open_files`).
3. Initializes GPUI with `yard_ui::Assets`, initializes settings (`load` + `watch`), initializes themes (`load_user_themes(cx, &paths.themes_dir())` + `apply_theme_setting`), configures shell paths (`set_layout_file`, `set_named_layout_files`, `set_state_file`, `set_store_dir`), window title (`set_window_title`), and URL scheme (`set_url_scheme`), binds default shell and text-input keys, and installs the quit handler.
4. Opens the URLs that arrived before this point, loads every listed extension (`Extension::new(cx, name)`), opens the URLs that arrived while the extensions loaded, marks the extensions loaded (`extensions_loaded`, which delivers the URLs `open_urls` queued until then), loads and watches `keymap.json`, sets menus (`set_menus`), and registers the window opener (`set_window_opener`).
5. Restores windows from `session.json` (or opens one window from `window.json` and `layout.json`), starts the update check if `update_url` is set, and calls `yard_log::startup_finished()`.
