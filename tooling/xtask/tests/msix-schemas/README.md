# Pinned MSIX AppxManifest Schemas

These XML Schema files are pinned from the open-source Microsoft MSIX SDK for
validating generated `AppxManifest.xml` files with `xmllint` (libxml2, XSD 1.0)
on any host.

## Upstream source

- **Repository:** `https://github.com/microsoft/msix-packaging`
- **Commit:** `25a65f5c1690930813bcc10cdf1d59fa865f2bb1`
- **Licence:** MIT (copied verbatim to [`LICENSE`](LICENSE))

### Pinned upstream files

| Local file | Upstream path |
| --- | --- |
| `LICENSE` | `LICENSE` |
| `AppxManifestTypes.xsd` | `resources/AppxPackaging/Manifest/Schema/2015/AppxManifestTypes.xsd` |
| `FoundationManifestSchema.xsd` | `resources/AppxPackaging/Manifest/Schema/2015/FoundationManifestSchema.xsd` |
| `UapManifestSchema.xsd` | `resources/AppxPackaging/Manifest/Schema/2015/UapManifestSchema.xsd` |
| `UapManifestSchema_v3.xsd` | `resources/AppxPackaging/Manifest/Schema/2015/UapManifestSchema_v3.xsd` |
| `UapManifestSchema_v10.xsd` | `resources/AppxPackaging/Manifest/Schema/2019/UapManifestSchema_v10.xsd` |
| `RestrictedCapabilitiesManifestSchema.xsd` | `resources/AppxPackaging/Manifest/Schema/2015/RestrictedCapabilitiesManifestSchema.xsd` |

### Local driver schema

- `AppxManifestSchema.xsd`: a 10-line wrapper schema importing the six pinned
  schemas with local `schemaLocation` attributes so a single
  `xmllint --noout --schema AppxManifestSchema.xsd <manifest>` invocation loads
  the foundation schema together with all substitution-group members (`uap`,
  `uap3`, `uap10`, `rescap`).

## Adaptations for `xmllint` (libxml2, XSD 1.0)

Microsoft's `MakeAppx` loads all manifest schemas into one in-memory schema set
and uses .NET's regex engine. `xmllint` (libxml2) requires explicit local
`schemaLocation` attributes and strict XSD 1.0 regular expressions. Only the
following minimal changes were made (plus CRLF → LF line-ending normalization):

1. **Local `schemaLocation` on `<xs:import>`:** Added `schemaLocation="<file>.xsd"`
   to every `<xs:import>` referencing one of the six pinned schemas in
   `FoundationManifestSchema.xsd`, `UapManifestSchema.xsd`,
   `UapManifestSchema_v3.xsd`, `UapManifestSchema_v10.xsd`, and
   `RestrictedCapabilitiesManifestSchema.xsd`.
2. **Removed imports and optional references to unpinned sibling namespaces:**
   Dropped `<xs:import>` elements and unused optional element, attribute, and
   attribute-group references pointing at namespaces not used by YARD's desktop
   MSIX manifest (`phone`, `uap2`, `uap4`–`uap8`, `uap11`–`uap13`,
   `desktop2`–`desktop7`, `iot2`, `rescap3`, `rescap6`, `wincap3`,
   `virtualization`, `previewappcompat`, `previewappcompat3`), plus the
   `uap3:Verb` / `CT_Verb` definition in `UapManifestSchema_v3.xsd` that extends
   `uap2:CT_Verb`. All foundation, `uap`, `uap3` (`Protocol` and
   `FileTypeAssociation`), `uap10` (`TrustLevelGroup`, `RuntimeBehavior`,
   `TrustLevel`, `Parameters`), and `rescap` (`Capability`) rules remain intact.
3. **XSD 1.0 regex compatibility in `AppxManifestTypes.xsd` (9 patterns):**
   - `ST_Description` (`[^\x01-\x1f]+` → `[^\t\n\r]+`): `\xNN` escapes are not
     valid in XSD 1.0 regexes; XML 1.0 documents cannot contain C0 control
     characters other than `\t`, `\n`, and `\r`.
   - `ST_ResourceReference` (`\bms-resource:.{1,256}` → `ms-resource:.{1,256}`):
     `\b` is not in XSD 1.0 regexes, and XSD patterns are implicitly anchored.
   - `ST_FileNameCharSet`, `ST_FileNameCharSet_2019`, `ST_FileNameCharSetAndColon`:
     replaced `\x01-\x1f` with `\t\n\r` and removed invalid character-class
     escapes `\|`, `\?`, `\*`.
   - `ST_Parameters` (`((?!\%[Ii].*\%[Ii]).)*` → `([^%\r\n]|%+[^%Ii\r\n])*%*(%[Ii]([^%\r\n]|%+[^%Ii\r\n])*%*)?`):
     replaced the non-XSD negative lookahead with an equivalent XSD 1.0 regular
     expression forbidding two `%I`/`%i` placeholders (grouping consecutive `%`
     runs as `%+[^%Ii\r\n]` with trailing `%*` so sequences such as `%%I%I`
     cannot hide a `%I` behind a preceding `%`, and excluding `\r`/`\n` to match
     XSD's `.`).
   - `ST_WebAccountProviderUrl`: removed invalid escapes `\/` and `\.` inside
     character classes.
   - `ST_MutableDirectoryTarget` (2 patterns): removed invalid escapes `\$` and
     `\.` inside character classes.
