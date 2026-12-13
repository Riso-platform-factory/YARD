# os-permissions fixture

The test fixture of [os-permissions](../../docs/src/development/os-permissions.md): a `product.toml` with the `yard` application's identity and a `[permissions.macos]` section. It declares camera and microphone usage descriptions in English, with a Vietnamese translation, and resource access to both. It is not a crate and calls no protected API, so no consent prompt appears; real prompts are checked when an application adopts such an API.

## Bundle it (macOS)

Without the signing secrets in the environment, the bundle is signed ad hoc. `XTASK_LIFECYCLE=debug` shows the counts in the lifecycle trace:

```sh
out=$(mktemp -d)
XTASK_LIFECYCLE=debug cargo xtask bundle macos --package yard --config examples/os_permissions_fixture/product.toml --out "$out"
```

## Read the values back

```sh
app="$out/yard.app"
plutil -lint "$app/Contents/Info.plist" "$app/Contents/Resources/vi.lproj/InfoPlist.strings"
plutil -extract CFBundleDevelopmentRegion raw "$app/Contents/Info.plist"     # en
plutil -extract NSCameraUsageDescription raw "$app/Contents/Info.plist"      # the English text
plutil -p "$app/Contents/Resources/vi.lproj/InfoPlist.strings"               # both texts in Vietnamese
codesign -d --entitlements - "$app"                                          # camera and audio-input
```

What to look for:

- `Info.plist` has `CFBundleDevelopmentRegion` and both descriptions in English.
- `vi.lproj/InfoPlist.strings` has the same two keys in Vietnamese, with their diacritics.
- The signature carries `com.apple.security.device.camera` and `com.apple.security.device.audio-input`, and no entitlements file is left inside the bundle or next to it.
- The `bundle-macos` group in the output logs only counts (2 descriptions, 1 localization, 2 entitlements) and no description text.

On Linux and Windows the section is read and checked but writes nothing. A bad section stops `cargo xtask bundle linux` or `bundle windows` before compiling.
