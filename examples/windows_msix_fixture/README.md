# windows-msix fixture

The test fixture of [windows-msix](../../docs/src/development/windows-msix.md): a `product.toml` with the `yard` application's identity, one file type, an example update feed, and a test `[release.windows.msix]` profile. It is not a crate. The publisher is a test value: a real package needs the publisher's own identity from Partner Center or its certificate.

## Preview the manifest (any system)

```sh
out=$(mktemp -d)
XTASK_LIFECYCLE=debug cargo xtask bundle windows --format msix --msix-profile store --manifest-only --arch x64 \
  --config examples/windows_msix_fixture/product.toml --out "$out"
```

What to look for:

- `$out/AppxManifest.xml` holds the identity, publisher, version, `x64`, `Windows.Desktop` 10.0.19041.0, a full-trust packaged classic application, the URL scheme, and the file type, both passing `"%1"`.
- `$out/Assets/` holds the logos at 50, 150, and 44 pixels.
- No `cargo build` runs. The trace shows `bundle-windows{format=msix}` with the `manifest`, `assets`, and `publish` steps, and no publisher.

## Build, sign, install, and remove (Windows, with the Windows SDK)

```powershell
# store: unsigned, for submission
cargo xtask bundle windows --format msix --msix-profile store --arch x64 --config examples\windows_msix_fixture\product.toml --out dist
# sideload: signed with WINDOWS_CERTIFICATE (base64 PFX) and WINDOWS_CERTIFICATE_PASSWORD;
# the certificate's subject must equal the profile's publisher
cargo xtask bundle windows --format msix --msix-profile sideload --arch x64 --config examples\windows_msix_fixture\product.toml --out dist
Add-AppxPackage dist\yard-0.1.0-x64.msix
```

Each command prints `sha256 <hex>` and the package path. With a test certificate, trust it first (for example in `Cert:\LocalMachine\TrustedPeople`), and only on a test machine.

Once installed:

- Start the app from the Start menu or with `explorer shell:AppsFolder\<PackageFamilyName>!App`. Its startup trace logs `packaged=true` and `updates=off`, and it never requests the feed.
- Open `yard://msix-test` and a file of the fixture's type. Both reach the app, whether it is closed or already running.
- Its settings and data are under the package's redirected `LocalAppData`, not in the install folder.
- `Remove-AppxPackage` removes it. The URL scheme and the file type are no longer registered.

YARD-testing's `windows-msix` cases run these steps on a Windows runner with a throwaway certificate.
