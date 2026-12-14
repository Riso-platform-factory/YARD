# windows-msix: an MSIX package for Windows

The Microsoft Store and many organizations install Windows applications as MSIX packages: signed, cleanly uninstalled, updated by the Store or the organization rather than by the application. YARD builds an Inno Setup installer and a ZIP. `windows-msix` adds an MSIX target to `cargo xtask bundle windows`, with the self-updater turned off in packaged builds.

The research behind this contract is kept by the lead. Its sources:
- YARD's Windows bundler (Inno Setup, the ZIP, SignTool signing, AppUserModelID, the URL scheme and file associations), `yard_build_config`, the updater, and autostart's Run key;
- Zed's sparse context-menu package built with `MakeAppx`, and its distributor-owned update switch, as design only (GPL);
- Microsoft's MSIX documentation: the AppxManifest schema, `MakeAppx.exe` and `SignTool.exe` from the Windows SDK, full trust (`runFullTrust`, `packagedClassicApp`), protocol and file type extensions, package identity detection, `Add-AppxPackage`, `Add-AppxProvisionedPackage`, Partner Center; the open MSIX SDK and its schemas (MIT); Electron's builder, Flutter `msix`, Tauri.

## This slice

An x64 MSIX built on Windows, its manifest previewed and validated on any host, the updater and classic registrations turned off when packaged, and a signed install, launch, and uninstall proven on a Windows runner with a throwaway test certificate. Store submission, production signing, enterprise provisioning, and `.appinstaller` files need the publisher's accounts, certificates, or infrastructure and are left to them.

## In `product.toml` and on the command line

- `[release.windows.msix]`: `identity_name`, `publisher` (the certificate's subject, exactly), `publisher_display_name`, and an optional `version`; required only for MSIX. Store values come from the publisher's Partner Center page.
- `cargo xtask bundle windows --format msix --msix-profile store|sideload` builds one x64 `.msix` and prints its SHA-256; `store` checks the Store's version rules and leaves the package unsigned for submission; `sideload` signs it. `--manifest-only --arch x64` writes the manifest on any host without building. Inno and the ZIP stay the default. `--dev` and other architectures are refused before building.

## The package

- **Manifest:** identity (name, publisher, version from the product as `major.minor.patch.0`, each part within 65535, or the override), display names, logos made from the product's PNG (50, 150, and 44 pixels), Windows desktop from 10 version 2004, one language, a full-trust desktop application (`runFullTrust`, `packagedClassicApp`, medium integrity), and the product's URL scheme and file types as protocol and file type extensions passing the path or URL as `%1`.
- **Built with** `MakeAppx.exe pack` with validation, and signed with `SignTool.exe` (both from the Windows SDK, already used for signing today; used on the build machine, not shipped).
- **Packaged at run time:** the build passes a marker, and the application also checks its package identity at start; when packaged, the updater does not start (`PRODUCT_UPDATE_URL` is empty for MSIX builds), YARD does not set its own AppUserModelID (Windows gives the package's), and autostart's Run key is not used (a packaged startup task is left for later). Settings, data, and cache keep their usual paths, which Windows redirects for packaged applications.

## Logging

`bundle-windows` gains a `format` field and steps for the manifest, assets, packing, signing, verifying, and publishing; at start, the application logs only the update mode and whether it is packaged. No path other than the product config's own (which `bundle-windows` and `build-config-read` already carry, as every bundle does), publisher subject, certificate thumbprint, manifest content, or raw tool output appears in any line.

## Tests

- **Any host:** the manifest from `app/yard`'s product with a test profile, validated against the MSIX schemas (a pinned copy adapted for `xmllint`); escaping, required fields, logo sizes, association order, the version and invalid Store versions and identities; command arguments, rollback, and redaction with the fake runner; the empty update URL for MSIX builds.
- **Windows runner:** the real command with validation, signed with a throwaway self-signed certificate trusted only on that runner; an unsigned or altered copy refused; `Add-AppxPackage`, the installed manifest checked, the application launched by its package id with a real window, no updater with a configured feed, the URL scheme and a file association opened cold and warm; data written outside the install folder; `Remove-AppxPackage` and nothing left registered.
- **Logging,** run 20 times, with planted publisher and certificate values that must not appear.

### The test fixture

A packaging feature has no tour; `examples/windows_msix_fixture/` holds the test profile and a README with the commands for the manifest preview and the runner steps.

## Stages

- **Production parts changed,** stamped after review: `yard_build_config/config` and `yard_build_config/build_script` (`[release.windows.msix]` and the update URL), `yard_app/startup` (the packaged check before the updater, AppUserModelID, and autostart), `yard_test/harness` (the new `Application` field, and identity left to startup), and the `xtask` bundle code (tooling, with its own tests).

## Parts

- **A:** the configuration and the manifest, validated on any host.
- **B:** packing and signing on Windows.
- **C:** the packaged run-time checks.
- **D:** the runner checks and the fixture.

Done. The fixture is `examples/windows_msix_fixture/` (a folder, not a crate; the workspace excludes it). YARD-testing's `windows-msix` cases preview the manifest on Linux and Windows, and on Windows pack, sign, install, launch, open the URL scheme and a file cold and warm, and remove the package with a throwaway certificate.

## Not in this slice

- Store submission and certification, production certificates, enterprise provisioning, `.appinstaller` files, and a packaged startup task.
- ARM64 and bundles of several architectures, jump lists, Explorer extensions, and moving users between Inno and MSIX installs.
