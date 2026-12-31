# Images tour

This tour exercises `images` (#63): `yard_ui::Image` and `Avatar` from bytes, files, and the application's assets (part A), and remote images with their caches (part B).

In `cargo run -p yard dev` it is the **Images** tab: open it from the Tours list, or with **Tours: Open Images** in the command palette. It does nothing until its tab is first selected. `IMAGES_TOUR=<case>` opens its tab on that case at startup. With a case, it draws one card on the tour card template (`docs/src/development/ui-design-rules.md`), titled "Images". An unknown case logs a `WARN` and draws nothing. Every picture is an original fixture in this example; the remote case talks only to a server the tour starts on the loopback address while its card is shown, through a test transport that serves only the tour's own images (no request leaves the machine; other images in the app load as usual).

## Running it

```sh
IMAGES_TOUR=<case> YARD_LIFECYCLE=debug cargo run -p yard dev
```

Use a fresh home (`YARD_HOME=/tmp/yard-images`) so your real files and cache are never touched.

## Cases

| Case | What to do | What to look for |
|---|---|---|
| `sources` | Look at each image in One Dark and One Light and with a larger UI font. | One image each from bytes, a file, and an asset; the same picture with `Contain` and `Cover` side by side; a broken image and a missing file each show the fallback (a muted image icon) at the same size as the others. `image-load{source}` and `image-decode{width, height}` groups, each load ending in a `debug` line with its `result`; no path or asset name in the log. |
| `sources`, "Try again" | Press "Try again" beside the missing file. | The tour writes the file in the background, and the image takes the place of the fallback at the same size: a new `image-load{source=file}` group ends with `result = loaded`. Pressing it again changes nothing. |
| `sources`, "Drawings" | Look at the two pictures of the lake, then change the UI font size in Settings. | One 16 px SVG, small and at three times its size: both have sharp edges, also right after the change. Two `image-decode{width=16, height=16}` groups with different `raster_width`. |
| `avatars` | Look at the avatars. | Avatars with a photo, with initials from Vietnamese, CJK, and emoji names, with the `Person` icon for an empty name, in `Small`, `Medium`, and `Large`; an avatar whose image fails shows its initials. |
| `remote` | Look at the images as they arrive; press "Reload"; press "Go offline", then "Reload". | A slow image shows its placeholder first; a good one loads; a wrong content type, a body over the size limit, and a redirect that ends on plain HTTP each show the fallback with `result=refused`, an `info` naming the reason. "Reload" serves from the cache (`result=cached`). Offline, cached images still show and an image never loaded shows the fallback. No URL, host, or path in any `image-*` line. |
| Accessibility (with `sources` and `avatars`) | Read the tree with VoiceOver (macOS), Accessibility Insights (Windows), or Accerciser (Linux). | Described images are `Image` nodes with their alt text, in every state; decorative ones are absent; avatars carry the person's name. |
