# universal-binary: one macOS app for Apple silicon and Intel

`cargo xtask bundle macos` builds the application for the machine it runs on. A Mac with Apple silicon makes an arm64-only app, which an Intel Mac cannot open. This slice lets a release hold both, as one universal binary, the way macOS applications ship.

## Design

- **The two builds, joined:** build once for `aarch64-apple-darwin` and once for `x86_64-apple-darwin`, then join the two executables with Apple's `lipo -create`. This is what Tauri's `--target universal-apple-darwin` and electron-builder's `--universal` do, and what Apple documents for universal apps.
- **Signing comes after joining:** `codesign` covers both slices in one signature. YARD's bundle already signs the finished `.app`, so signing and notarization are unchanged.
- **The sources** are in the proposal.

## What a developer writes

```toml
# product.toml
[release.macos]
universal = true
```

```sh
cargo xtask bundle macos                # universal when the config says so, else this Mac's architecture
cargo xtask bundle macos --universal    # universal for this run, whatever the config says
```

- **`universal`** in `[release.macos]` defaults to `false`. With `false` and no flag, the bundle is built exactly as today, for this Mac's architecture, with no `--target`.
- **`--universal`** forces a universal build for one run. It works with `--dev` and `--zip`, and with the disk image (`dmg = true`).

## What happens

1. Check that both targets are installed (`rustup target list --installed`). A missing target stops the bundle before building, with the error "universal build needs the Rust target x86_64-apple-darwin: run `rustup target add x86_64-apple-darwin`". It names the missing one.
2. Run the stages check once.
3. Build the binary twice: `cargo build --release --target aarch64-apple-darwin` and `--target x86_64-apple-darwin`, each with the same `PRODUCT_CONFIG`, environment, and features as today's build.
4. Join them: `lipo -create <arm64> <x86_64> -output <staging>/<binary>`.
5. Check the result: `lipo -archs` must report exactly `x86_64 arm64`, in either order. Anything else fails the bundle.
6. The rest is unchanged: copy into `<name>.app/Contents/MacOS/`, write `Info.plist`, sign, and with `--zip` or `dmg` package.

- **Only on macOS:** `lipo` is Apple's. The Linux and Windows bundles are not affected.
- **Build output:** the per-target builds go to `<target dir>/<triple>/release/`, Cargo's normal layout, so a non-universal build's `<target dir>/release/` is untouched.
- **The joined executable is staged outside the Cargo target folder.** If the temporary folder is inside it (for example `TMPDIR` set there), the bundle uses a staging folder beside the output instead, never inside `target/`.

## Logging

- **Preparing the bundle** (the arguments, Cargo metadata, and reading the config) runs inside its own group, `bundle-macos-prepare`, with each step logged when it begins, as before this slice. Then **`bundle-macos`** opens with the effective `universal`, from the flag or the config.
- **Each build runs in `build{target}`**, with `debug!("built")`.
- **The join runs in `lipo{archs}`**, with `debug!("joined")`.
- **A failure** (a missing target, `lipo` failing, the wrong architectures) is an `ERROR` with a fixed reason, as the bundle's other failures are.

## Tests

- **Unit tests with the bundle's fake runner,** written first by a worker that does not write the code:
  - with `universal`, the commands are the stages check once, the two builds with their `--target`, `lipo -create` with both outputs, then `lipo -archs`;
  - without it, exactly today's commands, with no `--target`;
  - a missing `x86_64-apple-darwin` stops before any build, with the error naming the target;
  - `lipo -archs` reporting only `arm64` fails the bundle;
  - the config key parses, defaults to `false`, and `--universal` overrides it.
- **The lead's run on this Mac:**
  - `cargo xtask bundle macos --universal --dev --config <review product>`;
  - `lipo -archs` and `file` on the executable;
  - the app opens natively, and under Rosetta (`arch -x86_64`);
  - `codesign --verify --deep --strict`.

## Not in this slice

- Universal builds of helper executables, if an app ships any.
- `CARGO_BUILD_TARGET` or a cross-compiling CI. The release workflow (roadmap #2–#7) is deferred.
- Thinning a universal app for one architecture.
