# os-permissions: privacy usage descriptions and resource access in `product.toml`

On macOS, an application that uses the camera, microphone, location, contacts, calendars, photos, or Apple Events must say why in its `Info.plist`, often in the user's language, and a signed application with the Hardened Runtime must also carry the matching entitlement; a missing description can end the process the moment the API is called. YARD's bundler writes `Info.plist` from `product.toml` but has no place for these. `os-permissions` adds them to `product.toml`, validated at build time and written by the macOS bundler.

The research behind this contract is kept by the lead. Its sources:
- YARD's `yard_build_config` (the shared reader and its allowlists), the macOS bundle writer and signing in `xtask`, `[release.macos].entitlements`, and file associations (the precedent for validated bundle metadata);
- Zed's `Permissions.plist` and entitlements, as design only (GPL);
- Apple's protected resources, the `NS*UsageDescription` keys, localized `InfoPlist.strings`, the Hardened Runtime resource entitlements, TN3153 (calendars) and TN3179 (local network);
- Tauri's bundle config, Electron's `extendInfo` and entitlements, Flutter, .NET MAUI.

## What belongs to this slice

macOS only. Windows MSIX capabilities belong to `windows-msix` (#38) and Flatpak permissions to `linux-flatpak` (#39); the current Windows installer and Linux tarball have no permission declarations.

## In `product.toml`

```toml
[permissions.macos]
development_region = "en"
resource_access = ["camera"]

[permissions.macos.usage_descriptions]
NSCameraUsageDescription = "Capture photos to attach to your notes."

[permissions.macos.localizations.vi]
NSCameraUsageDescription = "Chụp ảnh để đính kèm vào ghi chú."
```

- **Usage descriptions:** the keys Apple defines for camera, microphone, location (`NSLocationUsageDescription`), contacts, calendars (full, write-only, and the older key), photos (and add-only), Bluetooth, local network, screen capture, system audio capture, Apple Events, speech recognition, and motion. Unknown keys, wrong types, empty or blank text, and characters XML cannot hold are refused, naming the field.
- **Localizations:** partial tables per language, only for keys declared in the base table, and only with `development_region` set; language ids like `vi`, `en-GB`, `zh-Hant-TW`, checked before any path is made from them. The base text stays the fallback.
- **Resource access:** `camera`, `audio_input`, `location`, `contacts`, `calendars`, `photos_library`, and `apple_events`, each needing its usage description; mapped to the Hardened Runtime entitlements. A description alone grants nothing and is allowed (for APIs without an entitlement). The typed list and a custom `[release.macos].entitlements` file together are refused.
- **Nothing by default:** without the section, the bundle is exactly as today; YARD's sample application declares none.

## At build time

- Read once by the shared reader on every host, so a bad file fails the build everywhere.
- The macOS bundler writes the descriptions and `CFBundleDevelopmentRegion` into `Info.plist`, one `Contents/Resources/<language>.lproj/InfoPlist.strings` per localization, and a generated entitlements file outside the bundle that the existing signing steps (ad hoc and Developer ID) use; each file is checked with `plutil -lint` before signing.
- No new crate or tool; signing and notarization need nothing new for this slice.

## Logging

The existing `build-config-read` and macOS bundle groups log counts (descriptions, localizations, entitlements). A refusal is an `info` with a fixed reason and the field name. No description text or line of the file appears in any line, and no path other than the product config's own, which the group already carries; errors from the TOML parser are reported without source text.

## Tests

- **Validation,** on every host: unknown, empty, blank, non-string, and XML-invalid values; a path-unsafe language id; a translation of an undeclared key; a duplicate or undescribed resource; both entitlement sources; no section unchanged (the current `Info.plist` bytes).
- **Layout,** with a fixture `product.toml` in a temporary folder and the real layout step, unsigned: the values in `Info.plist`, the `InfoPlist.strings` files (with Vietnamese, punctuation, quotes, backslashes, and a newline), the entitlements file; on a macOS runner, `plutil` and a bundle lookup of a localized value and its fallback.
- **CLI:** a valid fixture and bad ones through `xtask` with a fake runner: bad ones stop before compiling, valid ones lint before signing, the generated entitlements path reaches both signing paths, and the staging is removed.
- **Logging,** run 20 times, with a planted description that must not appear.

### The test fixture

For a packaging feature, the test extension is a fixture: `examples/os_permissions_fixture/` holds a `product.toml` with camera and microphone descriptions in English and Vietnamese, and a README with the command that bundles it unsigned into a temporary folder and how to read the values back. It calls no protected API. Real consent prompts are checked when an application adopts such an API.

## Stages

- **Production parts changed,** stamped after review: `yard_build_config/config` (the `permissions.macos` section), and the `xtask` bundle and signing code (tooling, with its own tests).

## Parts

- **A:** reading and validating the section.
- **B:** writing the bundle files and the entitlements.
- **C:** the fixture.

Done on macOS. The fixture is `examples/os_permissions_fixture/` (a folder, not a crate; the workspace excludes it). On Linux and Windows, YARD-testing's `os-permissions` cases check that a bad section stops `cargo xtask bundle` before compiling and that a valid one leaves the package as it was.

## Not in this slice

- Windows and Linux permissions (#38, #39), App Sandbox, provisioning profiles, and merging custom `Info.plist` content.
- Bonjour service types, string catalogs, asking for consent at runtime, and notarization.
