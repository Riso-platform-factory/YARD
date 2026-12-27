# Bundling

`cargo xtask bundle` packages an application into an installable bundle for macOS, Linux, or Windows directly from its [`product.toml`](./product-config.md).

```sh
cargo xtask bundle <macos|linux|windows> [OPTIONS]
```

> **Note:** `tooling/xtask` currently keeps its bundling commands in `src/dev/` (enabled by its default `dev` feature).

## Common Options

| Flag | Default | Description |
|---|---|---|
| `--package <NAME>` | Workspace's single default member | Application Cargo package to build and bundle |
| `--config <FILE>` | `<package>/product.toml` | Product config file to use |
| `--out <FOLDER>` | `dist/` at repository root | Destination directory for built artifacts |
| `--dev` | off | Build a review bundle running `dev` code (allowed for `yard` only; refused with any other package or if `name`, `identifier`, or `url_scheme` matches `app/yard/product.toml` case-insensitively) |
| `--env KEY=VALUE` | none | Inject an environment variable into a `--dev` bundle (requires `--dev`; refused on Windows) |

Without `--package`, `bundle` selects the workspace's single `default-members` entry (your application after `new-app`, or `yard` in a plain YARD checkout); zero or multiple default members are refused and require `--package`. The selected package must be a workspace member with exactly one binary target (zero or multiple binaries are refused before building), and `bundle` packages the executable Cargo reports for that target.

Before building, `xtask` runs `cargo test -p yard --test stages` to verify YARD's platform stages, strips all signing secret environment variables from `cargo` invocations, and builds the release binary with `--no-default-features` (unless `--dev` is passed).

The release profile keeps line tables (`debug = "line-tables-only"` in the root `Cargo.toml`), and no bundle strips them, so a panic report names the file and line. The full debug symbols of each build are published beside its packages, never inside them: they hold source paths and would make the packages larger.

On `SIGINT`, `SIGTERM`, or `SIGHUP`, `xtask` stops before the next step, cleans up temporary staging folders and keychains without publishing partial artifacts, and exits with status `130`. `xtask` writes its own logs (`xtask.log` and `lifecycle.jsonl`, controlled by `XTASK_LIFECYCLE`) to `$CARGO_TARGET_DIR` when set and non-empty, or `target/` at the repository root otherwise.

## macOS

```sh
cargo xtask bundle macos [--zip]
```

Produces `<out>/<Name>.app`:

- `Contents/MacOS/<Name>`: release executable (or, for `--dev` bundles, a wrapper script that runs `Contents/MacOS/<Name>-bin dev`).
- `Contents/Resources/<Name>.icns`: generated from `icon` at macOS icon sizes (`16` to `512`, `1x` and `2x`).
- `Contents/Info.plist`: populated from `product.toml` (`CFBundleName`, `CFBundleDisplayName`, `CFBundleIdentifier`, `CFBundleShortVersionString`, `CFBundleVersion`, `CFBundleExecutable`, `CFBundleIconFile`, `CFBundlePackageType` set to `APPL`, `CFBundleURLTypes` registering `identifier` as `CFBundleURLName` and `url_scheme` in `CFBundleURLSchemes`, `LSMinimumSystemVersion` `12.0`, `NSHighResolutionCapable`, and `LSEnvironment` for `--dev --env`), validated with `plutil -lint`.
- With `[permissions.macos]` (see [Product Config](./product-config.md#macos-privacy-permissions)): `CFBundleDevelopmentRegion` and the usage descriptions in `Info.plist`, one `Contents/Resources/<language>.lproj/InfoPlist.strings` per translation, and an entitlements file generated outside the bundle for the resources, used by both ad hoc and Developer ID signing. Each is checked with `plutil -lint` before signing.
- Signed ad hoc (`codesign --force --deep --sign -`) unless `[release.macos.signing]` is configured.
- In a `--dev` bundle, `<Name>-bin` is the process that runs, so it is signed first under the product's `identifier` (with the entitlements, if any), and the bundle is then signed ad hoc without `--deep` so that identifier stays; with a signing identity, `<Name>-bin` is signed under the product's `identifier` too. macOS notifications identify the app by the running process's signing identifier, and refuse it otherwise. A bundle opened from `/tmp` or another temporary folder is refused notifications too: keep it in `dist/` or the home folder.

Additional outputs:

- `--zip` also writes `<out>/<Name>-<version>.zip` (packed with `ditto`) and prints `sha256 <hex>` for [Updates](./updates.md).
- Setting `dmg = true` under `[release.macos]` also creates a `.dmg` disk image and prints `dmg-sha256 <hex>`.
- Always, `<out>/<Name>.app.dSYM`: the debug symbols, made by `dsymutil` from the executable before signing, and published with the app (its path is printed after the app's). They are not in the app, the zip, or the disk image. On a user's Mac a backtrace names the functions; keep the `.dSYM` of each release, and `atos` or `lldb` with it gives the file and line of a crash report (the executable and the `.dSYM` share one UUID, shown by `dwarfdump --uuid`).

## Linux

```sh
cargo xtask bundle linux [--format tarball|flatpak|deb|rpm] [--manifest-only]
```

Every format carries the same desktop metadata, made from `product.toml` and its optional [`[release.linux]`](./product-config.md#linux-release) section:

- a desktop entry with `Comment`, `Categories`, `StartupWMClass` (the `identifier`, which GPUI uses as the Wayland app id and the X11 class), `url_scheme`, and the `MimeType` of each file type;
- the icons at `512 × 512`, and at `1024 × 1024` when `icon` is that large, and the MIME data of the file types;
- with `metainfo`, the application's AppStream template installed as `share/metainfo/<identifier>.metainfo.xml`, with its id, name, version, and launchable filled in from the product.

### Tarball (default)

Runs on Linux hosts only. Builds the release binary, with its line tables, and produces:

- `<out>/<file_name>.app/`: unpacked application directory containing the binary, the metadata above, and `install.sh`.
- `<out>/<file_name>-<version>-linux-<arch>.tar.gz`: compressed archive of `<file_name>.app/`, printing `sha256 <hex>` and its path.

### Flatpak

```sh
cargo xtask bundle linux --format flatpak --out dist/flatpak
flatpak-builder --user --install-deps-from=flathub --force-clean --install build-dir dist/flatpak/<identifier>.json
```

Writes `<out>/<identifier>.json` (the manifest), the metadata under `<out>/share/`, `vendor.tar`, and `cargo-config.toml`. The application builds offline in the Freedesktop 26.08 runtime and SDK with the Rust extension, with `--locked --offline --release --no-default-features`:

- **Source:** the checkout's current commit, as a local Git source, so the manifest is built on the machine that wrote it. The working tree's `Cargo.lock`, `Cargo.toml`, and application package must match that commit; otherwise the bundle is refused.
- **Dependencies:** `cargo vendor --locked` on that commit's `Cargo.lock`, Git dependencies included, packed as one uncompressed archive with its SHA-256 in the manifest.
- **Permissions:** Wayland, fallback X11, IPC, and the GPU (`dri`); the network only with `network = true`. There is no home, host, or bus access, so files come through the portals. Notifications are not granted, because GPUI does not use the notification portal yet.
- **Updates:** the self-updater does not run inside a Flatpak.
- **Icons:** only the `512 × 512` icon, since Flatpak refuses exported icons larger than that.

Generating the manifest and the sources works on any system with Cargo; `flatpak-builder` builds it on Linux. As for any Flatpak, `flatpak-builder` moves the debug info into the `<identifier>.Debug` extension; installing that extension gives backtraces their files and lines back. `--manifest-only` writes only the manifest and the metadata, without vendoring. The manifest is for local builds and testing: Flathub wants per-crate sources and a manifest written by the publisher.

### `.deb` and `.rpm`

```sh
cargo xtask bundle linux --format deb
cargo xtask bundle linux --format rpm
```

Runs on Linux hosts only, with `cargo-deb` or `cargo-generate-rpm` on `PATH`. Builds the application as the tarball does (`cargo-deb` runs with `--no-strip`, and `cargo-generate-rpm` never strips) and packages it as `<out>/<name>_<version>_<arch>.deb` or `<out>/<name>-<version>-1.<arch>.rpm`, printing `sha256 <hex>` and the path. It needs `license`, `license_file`, and `description` (or `comment`) in `[release.linux]`, and for the `.deb` also `maintainer`.

- The binary is in `/usr/bin` and the metadata in `/usr/share`, with no `install.sh`. The licence is `/usr/share/licenses/<name>/LICENSE`, and in the `.deb` also `/usr/share/doc/<name>/copyright`. The third-party notices are in `/usr/share/doc/<name>/`.
- The dependencies are the libraries the binary links, found by the package tool, plus the libraries GPUI loads at run time, declared explicitly: on Debian `libwayland-client0`, `libwayland-cursor0`, `libwayland-egl1`, `libvulkan1`, and `libegl1` (beside the automatic `$auto`), and on RPM the matching 64-bit capabilities (`libwayland-client.so.0()(64bit)`, `libwayland-cursor.so.0`, `libwayland-egl.so.1`, `libvulkan.so.1`, `libEGL.so.1`). A failed product check names the `product.toml` field it is about.
- The package manager installs, upgrades, and removes the application. Packages are not signed.

`examples/linux_packaging_fixture/` is a complete example, with the commands and what to look for in each format.

## Windows

```sh
cargo xtask bundle windows
```

Runs on Windows hosts only. Requires Inno Setup 6 (`ISCC.exe` on `PATH` or in `%ProgramFiles(x86)%\Inno Setup 6`) and Windows `System32\tar.exe` and `System32\certutil.exe`. Produces two artifacts and prints `sha256 <hex>` and the path for each:

- `<out>/<Name>-<version>-<arch>-setup.exe`: Inno Setup installer registering the Start Menu shortcut (with the product's AppUserModelID) and `url_scheme`.
- `<out>/<Name>-<version>-windows-<arch>.zip`: portable archive containing `<Name>/<Name>.exe`.

It also publishes `<out>/<Name>-<version>-windows-<arch>-symbols/`, holding the PDB Cargo reported under the name the linker recorded in the executable (for example `yard.pdb`), so a debugger finds it although the executable is renamed. Its path is printed last. The PDB is in neither the installer nor the zip. When Cargo reports no PDB (a profile without debug info), the run logs a warning, publishes no symbols folder, and removes the one an earlier run of the same version left.

### MSIX

```sh
cargo xtask bundle windows --format msix --msix-profile store|sideload --arch x64
```

Builds one x64 `<out>/<Name>-<version>-x64.msix` and prints `sha256 <hex>` and its path, then publishes the PDB as `<out>/<Name>-<version>-windows-x86_64-symbols/`, as above, outside the package. It needs `[release.windows.msix]` in `product.toml` (`identity_name`, `publisher`, `publisher_display_name`, and an optional four-part `version`) and the Windows SDK's `MakeAppx.exe` (and `signtool.exe` for `sideload`), on `PATH` or under `%ProgramFiles(x86)%\Windows Kits\10\bin`.

- The app is built for `x86_64-pc-windows-msvc` with the packaging marker, so its update URL is empty. When packaged, it starts no updater, Windows gives it the package's AppUserModelID, and launch at login reports not supported.
- `AppxManifest.xml` declares a full-trust packaged desktop app for Windows 10 version 2004 and later, with the URL scheme and file types. The logos at 50, 150, and 44 pixels are made from `icon`. `MakeAppx` packs it with validation.
- `store` checks the Store's version rules (a non-zero major and a zero revision) and leaves the package unsigned for submission. `sideload` signs it with `WINDOWS_CERTIFICATE` and `WINDOWS_CERTIFICATE_PASSWORD`, whose subject must equal `publisher`, and verifies the signature.
- `--manifest-only` writes only the manifest and the logos, on any system, without building.

`examples/windows_msix_fixture/` is a complete example, with the install and removal steps. Store submission, production certificates, enterprise provisioning, and `.appinstaller` files are left to the publisher.

## Signing and Notarization

Signing is configured under `[release]` in `product.toml`. Secrets are read only from environment variables and never written into logs, arguments, or build scripts.

### macOS Developer ID Signing and Notarization

```toml
[release.macos]
dmg = true
entitlements = "entitlements.plist"

[release.macos.signing]
identity = "Developer ID Application: Example Corp (TEAMID)"
notarize = true
```

Environment variables:

- `MACOS_CERTIFICATE` (base64 `.p12`) and `MACOS_CERTIFICATE_PASSWORD` (optional if the signing identity is already in the local keychain; otherwise imported into a temporary keychain destroyed on exit).
- `APPLE_NOTARIZATION_KEY` (base64 `.p8`), `APPLE_NOTARIZATION_KEY_ID`, and `APPLE_NOTARIZATION_ISSUER_ID` (required when `notarize = true`, which is the default).

### Windows Authenticode Signing

```toml
[release.windows.signing]
timestamp_url = "http://timestamp.digicert.com" # default
```

Environment variables (both required when `[release.windows.signing]` is present):

- `WINDOWS_CERTIFICATE` (base64 `.pfx`).
- `WINDOWS_CERTIFICATE_PASSWORD`.

The `.pfx` is written to a private temporary folder for the run only and removed on exit.
