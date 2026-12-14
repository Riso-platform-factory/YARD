# linux-packaging fixture

The test fixture of [linux-flatpak](../../docs/src/development/linux-flatpak.md). It holds a `product.toml` with the `yard` application's identity and a full `[release.linux]` section, and a `metainfo.xml` template. The maintainer is a plainly fake value: a real package names its own. The folder is not a crate.

## On any system

The YARD checkout must be clean at the commit you package (its `Cargo.lock`, `Cargo.toml`, and the application package): the Flatpak sources are taken from that commit, and a different working tree is refused.

```sh
out=$(mktemp -d)
XTASK_LIFECYCLE=debug cargo xtask bundle linux --format flatpak --manifest-only \
  --config examples/linux_packaging_fixture/product.toml --out "$out"
```

What to look for:

- `$out/vn.risotech.yard.json` uses the `org.freedesktop.Platform` 26.08 runtime and the Rust extension.
- Its `finish-args` are exactly Wayland, fallback X11, IPC, and `dri`, with no network, home, host, or bus access.
- `$out/share/` holds the desktop entry, with `Comment`, `Categories`, and `StartupWMClass=vn.risotech.yard`.
- It also holds the icons, the MIME data for the fixture's `.yardnote` file type, and `metainfo/vn.risotech.yard.metainfo.xml`, with the product's id, name, version, and launchable, and the template's summary.
- The trace has `bundle-linux{format=flatpak}` and no path other than the config's own.

## On Linux

```sh
# The tarball, as before, now with the metadata
cargo xtask bundle linux --config examples/linux_packaging_fixture/product.toml --out dist

# Flatpak: vendors the dependencies with cargo vendor, then builds offline
cargo xtask bundle linux --format flatpak --config examples/linux_packaging_fixture/product.toml --out dist/flatpak
flatpak-builder --user --install-deps-from=flathub --force-clean --install build-dir dist/flatpak/vn.risotech.yard.json
flatpak run vn.risotech.yard

# Packages (cargo-deb and cargo-generate-rpm installed)
cargo xtask bundle linux --format deb --config examples/linux_packaging_fixture/product.toml --out dist
cargo xtask bundle linux --format rpm --config examples/linux_packaging_fixture/product.toml --out dist
```

What to look for:

- `desktop-file-validate` and `appstreamcli validate --no-net` accept the desktop entry and the metainfo.
- `flatpak info --show-permissions vn.risotech.yard` matches the manifest. The app opens a window and its trace has no update check.
- `dpkg-deb -c` and `rpm -qlp` list the binary in `/usr/bin` and the metadata in `/usr/share`. The licence is in `/usr/share/doc/yard/copyright` or `/usr/share/licenses/yard/LICENSE`.
- `dpkg-deb -I` and `rpm -qRp` show the libraries the binary links.
- `apt install ./dist/yard_*.deb` or `dnf install ./dist/yard-*.rpm` installs the app, a higher version upgrades it, and removal leaves nothing.

YARD-testing's `linux-flatpak` cases run these steps on an Ubuntu runner and in Debian and Fedora containers.
