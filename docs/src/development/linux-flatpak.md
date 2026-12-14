# linux-flatpak: desktop metadata, AppStream, Flatpak, and `.deb` and `.rpm` packages

A Linux application is found in menus by its categories, grouped with its windows by `StartupWMClass`, listed in software centres by its AppStream metadata, and installed as a Flatpak or a distribution package. YARD's Linux bundle is a tarball with a minimal desktop entry. `linux-flatpak` adds the metadata, a Flatpak build, and `.deb` and `.rpm` packages, all from `product.toml`.

The research behind this contract is kept by the lead. Its sources:
- YARD's Linux bundler (the tarball, the desktop entry, icons, MIME types from file associations, `install.sh`), `yard_build_config`, `yard_update` (no updates on Linux), and `yard_paths`;
- GPUI at the pin in a sandbox: Wayland and X11 sockets, the portals it uses (file chooser, open URI, settings, inhibit), and notifications over the session bus (not the portal), as design only where GPL;
- Flatpak (the Freedesktop 26.08 runtime and SDK, the Rust SDK extension, `flatpak-cargo-generator`), AppStream and `appstreamcli`, `desktop-file-validate`, `flatpak-builder-lint`, Flathub's requirements and its policy on generated content, `cargo-deb` and `cargo-generate-rpm` (MIT);
- Electron's builder, Tauri's deb and rpm, Flutter, Compose Multiplatform.

## Metadata for every Linux build

- `[release.linux]` gains an optional `comment` and `categories` (checked against the desktop specification), and an optional path to the application's own `metainfo.xml` template.
- The desktop entry gains `Comment`, `Categories`, and `StartupWMClass` (the identifier, which GPUI already uses as the Wayland app id and X11 class).
- The metainfo is installed as `share/metainfo/<identifier>.metainfo.xml`, with the identifier, name, version, and launchable filled from the product; the application writes the rest (summary, description, licence, screenshots, content rating).
- Existing `product.toml` files stay valid for the tarball.

## Flatpak

- `cargo xtask bundle linux --format flatpak` generates the manifest (JSON) and stages the application under `/app` with the same desktop entry, icons, MIME data, and metainfo; generating the manifest needs neither Linux nor a build.
- **Build:** the Freedesktop 26.08 runtime and SDK with the Rust extension, offline, from a pinned source and the dependencies vendored by `cargo vendor --locked` from that commit's `Cargo.lock` (including the Git dependencies), packed as one archive source with its checksum and the `.cargo/config.toml` that `cargo vendor` prints, with `--locked --offline --release --no-default-features`. `flatpak-cargo-generator` is not used: at its current release it copies the wrong crate when a Git repository holds a second workspace with the same package names (Zed's lint fixtures) and overrides members' `default-features` with the workspace's, so the vendored graph does not match `Cargo.lock`. A Flathub submission, which wants per-crate sources, is outside this slice.
- **Permissions, fixed and minimal:** Wayland, fallback X11, IPC, and the GPU (`dri`); network only when the product asks for it. No home or host files, no session or system bus, no host commands; files come through the portals. Notifications need a portal GPUI does not use yet, so they are not granted (`TODO(linux-flatpak-notifications)`).
- **No self-updater:** the updater stops early when `/.flatpak-info` exists (it already never runs on Linux; this makes it explicit).
- **Flathub publication is not part of this slice:** it needs a real product, a domain or account the publisher controls, and, under Flathub's policy, a manifest written by a person. YARD's generated manifest is for local builds and testing.

## `.deb` and `.rpm`

- `cargo xtask bundle linux --format deb` and `--format rpm` package the already built, staged application with `cargo-deb --no-build` and `cargo-generate-rpm`, with the product's name, version, licence, and description; files in `/usr/bin` and `/usr/share`; no `install.sh`; upgrades and removal by the package manager.

## External tools

The Flatpak and package builds use tools installed on the build machine, not linked into YARD: `flatpak` and `flatpak-builder` (LGPL-2.1), `desktop-file-validate` (GPL-2.0-or-later), `appstreamcli` (LGPL-2.1-or-later), `dpkg` and `rpm` (GPL); `flatpak-builder-lint`, `cargo-deb`, and `cargo-generate-rpm` are MIT; `cargo vendor` comes with Cargo. Nothing is added to the application's dependencies.

## Logging

Metadata rendering, packaging, and the updater's Flatpak check log in lifecycle groups with the format, phase, result, tool name, and exit status. No path other than the product configs the bundle reads (which `build-config-read` names, as for every bundle, including the production config a review bundle compares against), and no user name, environment value, maintainer address, or raw tool output, appears in any line; the existing Linux bundle traces that log other paths are cleaned up as part of this. The product's own name and version are logged as they are today.

## Tests

- **Headless:** a minimal and a full `product.toml`, a wrong Flatpak id, a mismatched metainfo, a name and comment that need escaping, bad categories, stable output across runs, a missing tool, and rollback on failure; the updater skipping under a simulated marker with no request made; `desktop-file-validate` and `appstreamcli validate` where the tools exist.
- **Linux runner:** the offline Flatpak build from the lock, the generated files validated, `flatpak-builder-lint`, the manifest's permissions inspected; the tarball, `.deb`, and `.rpm` built and inspected, then installed, upgraded, and removed in disposable Debian-family and Fedora environments; the Flatpak run with a file chooser, open URI, and a file association.
- **Logging,** run 20 times, with planted paths that must not appear.

### The test fixture

A packaging feature has no tour; `app/yard`'s product, with a fixture metainfo, is packaged in each format on the Linux runner, and the README of `examples/linux_packaging_fixture/` lists the commands and what to look for.

## Stages

- **Production parts changed,** stamped after review: `yard_build_config/config` (`[release.linux]`), `yard_update/check` (the Flatpak marker), and the `xtask` bundle code (tooling, with its own tests).

## Parts

- **A:** metadata for every Linux build.
- **B:** the Flatpak manifest and build, and the updater check.
- **C:** `.deb` and `.rpm`.
- **D:** the runner checks and the fixture.

Done. The fixture is `examples/linux_packaging_fixture/` (a folder, not a crate; the workspace excludes it). YARD-testing's `linux-flatpak` cases validate the metadata and the manifest; build the Flatpak offline, install it, and check its permissions, its window, and that it makes no update request; open a `.yardnote` file through the document portal and reveal a folder through the OpenURI portal; and install, start, upgrade, and remove the `.deb` in Debian and the `.rpm` in Fedora. Three things were found on the runner. The Flatpak carries only the 512-pixel icon, because `flatpak build-export` refuses larger ones. Flatpak records `fallback-x11` with `x11` beside it, for older Flatpak versions. The packages do not declare the libraries GPUI loads at run time (`libwayland-client`, `libvulkan`). The production `yard` has no action that opens a file dialog or a web link, so the FileChooser portal and OpenURI with a link remain hand tests.

## Not in this slice

- Publishing to Flathub or any repository, signing packages, and automatic updates of packages.
- AppImage and Snap, architectures other than x86-64 for acceptance, and other distributions.
- Notifications inside the sandbox (until GPUI uses the portal).
