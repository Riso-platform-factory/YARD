# icon-set: Lucide as YARD's built-in icon set

<p><img src="../images/tours/icon_set_tour.gif" alt="Built-in icons tour: Search the built-in icon gallery for a named icon" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Built-in icons</b>: Search the built-in icon gallery for a named icon.</sub></p>

YARD has 23 built-in icons, Zed's, enough for its own chrome and no more. An application that needs a calendar, a database, or a bell has to find an SVG, redraw it to the grid, and register it. `icon-set` bundles Lucide (ISC, approved by the user on 2026-12-10) as built-in `yard.*` icons, so `IconName::Calendar` works everywhere `IconName::Plus` does, and Zed's icons stay where they are.

The research behind this contract is kept by the lead. Its sources:
- `ui-design-rules.md` ("Icons": Zed's set first, Lucide the first source for meanings Zed lacks) and `icon-registry.md` (ids `yard.<name>`, product icon themes, monochrome painting);
- `yard_ui`'s `IconName`, its bundled Zed SVGs and their byte-for-byte check, and the four places that look an icon up by scanning;
- Zed at the pin: `assets/icons/` (299 icons on a 16×16 canvas, 1.2 px strokes) and `crates/icons/README.md`, as design only (GPL);
- Lucide 1.89.0 (tag `1.89.0`, commit `e284334dbe0a2d4ec1d6656f829b9c86355b9d8a`): 2,181 icons on a 24×24 canvas with 2 px strokes, its `LICENSE` (ISC, and the MIT licence of the Feather-derived icons);
- Flutter Material Icons, WinUI Segoe Fluent Icons, VS Code Codicons: each ships its whole set.

## Which icons

- **All of Lucide 1.89.0** that is current: 2,135 icons. Left out: the 19 icons Lucide marks deprecated, its 325 old alias names, and the 10 whose meaning Zed's set already has (`x`, `minus`, `triangle-exclamation-point`, `circle-x`, `loader-circle`, `user`, and the four `panel-left/right-open/close`), since the design rules give one icon per meaning and Zed's wins.
- **Zed's icons stay** byte for byte, with their names. Where a Lucide file has the same name as a Zed one, Zed's is the icon; the names of Zed's keycaps already bundled for key hints are reserved even though they are not `IconName`s. Zed's `ellipsis` (the design rules' "More") is copied into the set with the importer, so Lucide's is left out too.
- **No subset:** an application cannot edit `yard_ui`, so a missing icon would send it back to drawing its own. The whole set costs about 1 MiB in the binary and about 90 KiB in a compressed download.

## Names

- Each icon is an `IconName` variant in PascalCase (`IconName::ArrowDown01`), with the id `yard.<snake_case>` (`yard.arrow_down_0_1`) and the asset path `icons/<snake_case>.svg`, as for today's icons. Existing names, ids, and files do not change.
- Every id works wherever an `IconId` does, including product icon themes, which can replace any of them.

## The grid

- Lucide's files are converted once, when imported, to Zed's grid: a `16×16` canvas, the drawing scaled by 0.6 inside `translate(.8 .8)`, so its 20×20 area becomes 12×12 and its 2 px stroke becomes 1.2 px. The paths themselves are copied unchanged.
- The conversion is a maintainer command (`cargo xtask import-lucide <archive>`) that reads the release archive, checks its version and the files it expects, and writes the same output every time. A source file that is not exactly Lucide's root (24×24 grid, `fill="none"`, `stroke="currentColor"`, 2 px round strokes, no other root attribute), draws nothing, would exceed the registry's 16 KiB once converted, or has a name that does not convert to clean snake case is refused. The archive is read with limits on the number of entries and the total bytes inflated, and nothing outside `icons/` is accepted. It never runs at build time.
- **Only the pinned release updates the repository:** writing into `crates/yard_ui/assets/lucide/` (by default or by naming that folder) requires the release archive whose SHA-256 the importer pins, and then always regenerates the `IconName` table with it; any other archive can only be converted into another folder. The Zed files it reserves and lists are read once, must be regular SVG files, and every keycap must be present, or nothing is written.
- **Identical icons share bytes:** Lucide ships a few icons whose drawings are identical (`clock` and `clock-4`); both keep their names and the same bytes, so they share one rasterized tile. Distinct drawings never share a hash.

## Files and size

- Zed's files stay alone in `crates/yard_ui/assets/icons/` (still checked byte for byte against Zed at the pin); Lucide's go to `crates/yard_ui/assets/lucide/`, with a `NOTICE`.
- They are embedded as constants (`include_bytes!`), always: no feature flag (production builds and applications use `yard_ui` without default features) and no runtime decompression (constants are paged in by the system only when an icon is drawn; decompressing would hold the whole set in memory).
- Lookups by id or path use a sorted table and binary search instead of today's linear scans.
- The size the set adds to a stripped release build is measured in review.

## Licence

- `crates/yard_ui/assets/lucide/NOTICE` names Lucide, the release, the commit, the conversion, and copies Lucide's `LICENSE` in full (ISC, and Feather's MIT for the icons that came from it).
- Bundles ship it as `Lucide-NOTICE` beside the existing third-party notices, on macOS, Linux, and Windows.

## Logging

No new groups. Built-in icons are constants and register nothing at start. Drawing an icon keeps its one `trace` line (id, size, color). The tour logs its own init and the number of matches, never the search text.

## Tests

- **Every icon:** the table is sorted and unique; each `IconName` resolves by id and path; its bytes are valid, within the registry's size limit, parse with GPUI's renderer, and have a unique hash; every icon draws once headlessly at the default size, and a representative set draws at every size and color.
- **Files:** Zed's still match Zed at the pin; Lucide's are all converted, none collides with a Zed name, and none of the left-out icons is present.
- **Importer:** a small fixture archive converts to the expected files; a wrong version or a missing file is refused.
- **Licence:** the notice has both licences and the release; every bundle carries `Lucide-NOTICE`.
- **Gallery:** the UI gallery's icon page shows a fixed selection, not all 2,000 icons.

### The test extension

`examples/icon_set_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Built-in icons** tab, opened from the Tours list or with **Tours: Open Built-in icons**; it does nothing until the tab is first selected, and `ICON_SET_TOUR=<case>` opens the tab on that case at startup.

| Case | What it shows |
|---|---|
| `compare` | Zed icons beside Lucide ones at small, default, and large sizes and in several colors, in the light and dark themes, to check stroke weight and size match. |
| `gallery` | All built-in icons in a virtualized grid with a search field, size and color choices, and the selected icon's id. |

## Stages

Done. What ships is production: the converted icons and the notice (part A, `45364c8`), and the `IconName` table, the lookups, and the notice in bundles (part B, `82c2dad`), stamped after review in `yard_ui/icon`, `yard_ui/icon_registry`, `yard_ui/button`, and `yard_shell/shell`. The importer (`cargo xtask import-lucide`) stays in `xtask`'s dev tooling beside `bundle`, `update`, and `new-app`, whose staging and repository helpers it uses: it is a maintainer command that runs only when the pinned Lucide release changes, and it moves to production with the rest of `xtask` when that is reviewed. The tour is `c4eb654`.

## Parts

- **A:** the importer, the converted files, and the notice.
- **B:** the `IconName` variants, the table, the lookups, and the licence in bundles.
- **C:** the tour.

## Not in this slice

- Colored, two-tone, or animated icons; icon fonts; brand logos (Lucide has none; an application registers its own).
- File-type icon themes; Lucide's keyword tags for search; loading icons from files at run time.
