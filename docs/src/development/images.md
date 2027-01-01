# images: images and avatars, local and remote

<p><img src="../images/tours/images_tour.gif" alt="Images tour: Compare images loaded from bytes, files, and application assets" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Images</b>: Compare images loaded from bytes, files, and application assets.</sub></p>

Applications show pictures: a product logo, a user's avatar, a thumbnail from a server, an illustration on an empty screen. GPUI can draw images, but YARD has no component for them, no safe way to load one from a URL, and no place for an application's own image files. `images` adds `yard_ui::Image` and `Avatar`, loading from bytes, files, the application's assets, and HTTPS URLs through `yard_http` with a cache in the cache folder.

The research behind this contract is kept by the lead. Its sources:
- GPUI's `img`, `ImageSource`, `ImageCache`, `AssetSource`, object fit, loading and fallback factories, and `examples/image_loading.rs` at the pin (Apache-2.0);
- Zed's `ui::Avatar`, the collab panel's and git blame's avatars, and the image viewer, as design only (GPL);
- YARD's `http-client` (`read_limited`, redirect checks), `cache-dir`, `external-open` (URL checks), `icon-registry`, and `yard_ui::Assets`;
- Flutter `Image.network` and `CachedNetworkImage`, WinUI `Image`, Qt `QImageReader` (allocation limits), Compose Coil; RFC 9111 for freshness.

GPUI's own URL loader reads a whole body with no limit and can put the URL and body into its errors, so YARD loads remote images itself and hands GPUI decoded frames.

## Image

- `Image::new(source)`: `ImageSource::Bytes`, `File`, `Asset` (a name in the application's assets), or `Url` (HTTPS only).
- Size from the scale; fit `Contain` (the default), `Cover`, `Fill`, `ScaleDown`, or `None`.
- **States:** while loading, a quiet placeholder of the same size after a short delay; on failure, a fallback (a muted image icon on a quiet surface). The application can give its own loading and error elements. The size never changes between states.
- **Formats:** PNG (its default image, also for an animated PNG), JPEG, GIF, and WebP (the first frame of an animation); SVG only from the application's own assets (code it ships), never from a URL or a file chosen at run time, and only an SVG with no `<image>` element and no reference outside itself.
- **Limits:** at most 32 MiB of encoded input from bytes, a file, or an asset (a file is read only that far). An image of up to 64 megapixels is decoded, with `image::Limits` set from that bound so a header that claims more is refused before any large allocation. The result is at most 4096 pixels on its long side and 32 MiB, scaled down in the background with its aspect ratio kept (an extreme aspect clamps the short side to 1 pixel). Animated GIF and WebP frames and SVGs keep their own checks.
- **Sharp drawings:** an asset whose name ends in `.svg` is drawn at the size the fit gives it in its box, times the window's scale, each side rounded up, within the result limits.
  - The fit itself uses the size the file names, so a display's scale changes the sharpness and never the bounds.
  - When the box, the fit, the UI font size, the density, or the display changes, it is drawn again. The old picture stays, at the new bounds, until the new one is ready.
  - Each size is its own entry in the cache. An SVG under another name is drawn at the file's own size.
- **Work at once:** one queue.
  - At most 8 network requests run at a time, and at most 4 for one host (the host of the image's own URL), each in the order asked, so a slow host leaves room for the others. A request keeps its place until its bytes are decoded or dropped.
  - At most 8 images from a file, an asset, or the disk cache hold their encoded bytes at a time. An expired disk entry gives its bytes back before the request, and is read again only when the network fails. An image keeps its place from the read to the end of the decode, so eight large photos that arrive together hold back a small file behind them for as long as one of them decodes.
  - At most 3 reads and 3 decodes run at a time. A decode slot is taken only once the bytes are here, so an asset, a file, bytes, or a disk-cached URL never waits behind stalled network requests.
  - An image whose decoded pixels exceed 32 MiB first waits for the single large-decode slot, without holding a read or decode slot meanwhile, so small images keep decoding while a photo is reduced.
  - A cancelled or failed load gives its slots back.
- **One cache for every source:** decoded images are kept in memory, at most 64 MiB in all, least recently used first out, and images of one source share one load.
  - An asset, bytes, or a URL that is still fresh paints on its first frame when it is shown again.
  - A file is checked first, in the background: when its modification time and length are the same, the kept image is shown without a read or a decode, otherwise the file is loaded again. Its first frame is therefore empty. A file rewritten with the same length and the same time is not noticed.
  - An image costs its decoded pixels, and a bytes source also its encoded length, since the cache keeps the buffer. An image that costs more than the limit is shown but not kept. A failure is never kept.
- **Retry:** `.retry(count)` on `Image` and `Avatar`. When the count differs from the one the shown image last had and its load has failed, it loads once more; a loading or loaded image ignores it. The application raises the count in the event that asks for it, for example a button beside the image or the network's return. Nothing retries by itself.
- **Accessibility:** an image is either described (`.alt(text)`: an `Image` with that name, in every state) or decorative (`.decorative()`: not in the tree). One of the two is required by the type: `Image::new` gives a value that cannot be drawn until one is chosen. Alt text that is empty or only spaces is a `WARN`, and the image is treated as decorative.

## Avatar

- `Avatar::new(name)` with an optional image source: a circle, `Cover`, sizes `Small`, `Medium`, `Large` from the scale, an optional theme border.
- Without an image, or while it loads or fails: up to two initials from the name (whole graphemes), or Zed's `Person` icon when there are none, on a theme surface.
- Its accessible name is the person's name; inside a button or a row that already says the name, it can be decorative.

## Remote images

- **URLs:** HTTPS only; a host, no credentials, no control characters, at most 8 KiB; the fragment is not part of the request. Plain HTTP, `file:`, and other schemes are refused (an `info`, as a refusal).
- **Transport:** `yard_http`'s client (system certificates, proxy), an anonymous `GET` with no cookies or headers from the application; redirects followed one at a time, at most five, each checked by the same rules (never to HTTP); 15 seconds in all.
- **Response:** status 200, an image content type that matches the bytes (PNG, JPEG, GIF, WebP), at most 8 MiB read (`read_limited`, whatever the declared length). Anything else is a failure and is never cached.
- **`Vary`:** only `Vary: *`, at any hop, keeps a response out of the caches. A `Vary` that names headers is cached in memory and on disk, since YARD's request sends no headers of its own, and such a response never deletes an existing entry.
- **Redirects and the cache:** an image reached through redirects is kept only if every hop allows it, and stays fresh only as long as the shortest hop allows; a `no-store` or `private` hop means it is not kept.
- **Disk cache:** `images/v1` in the cache folder, owned by the one image loader of the application's one running instance; entries named by a hash of the URL (never the URL); written atomically; read with the same limits; a broken entry is a miss. Fresh for 24 hours (or less, as the response says; `no-store` and private responses are not kept); a stale entry is shown when the network fails, also in the middle of the body (`HttpErrorKind::BodyRead`), but not for a body that is too large, up to seven days; at most 128 MiB, least recently used first out. Without a cache folder, images load live.
- **Memory:** the cache of every source (above). A remote image stays in it only as long as its response is fresh, and an image shown from memory still counts as used on the disk.
- **Offline:** a cached image shows; an uncached one shows the fallback.

## The application's assets

An application adds its own asset source at startup, beside `yard_ui::Assets`. Names are routed by namespace: `icons/` stays with YARD's icons, and the application's names are under its own prefix. A missing application asset is the application's miss, not an icon warning. Tests can give their own source.

## Logging

| Group | When |
|---|---|
| `image-load{source}` | an image is loaded (`source` is `bytes`, `file`, `asset`, or `url`), spawned inside the group; it ends with a `debug` line carrying `result` (`loaded`, `cached`, `stale`, `refused`, or `failed`), since the lifecycle trace keeps a group's fields as they were when it opened |
| `image-decode{width, height}` | an image is decoded; a limit refusal is an `info`. For an SVG, `width` and `height` are the file's own, and one `debug` line has the size drawn: `raster_width`, `raster_height` |
| `image-cache{operation}` | the disk cache is read, written, or swept (`evicted` count) |

`refused` means one of YARD's own rules said no (a URL check, a size or dimension limit, a content type, a redirect to plain HTTP), an `info` with a fixed reason; `failed` means the network, the server, or the decoder failed. No URL, host, path, cache key, asset name, alt text, person's name, body, or decoder message appears in these groups; failures are fixed reasons. The shared `http-request` group of `yard_http` logs the host as it does today; changing that is not part of this slice.

## Tests

- **Image:** each source, fit, sizes from the scale, the delayed placeholder, the fallback, a source change while loading (the old result is dropped), limits (large dimensions, oversized bytes, a decompression bomb), first frame of an animation, SVG refused outside assets, an SVG drawn at the fitted size at scales 1 to 3 and again after a change of size, alt text and decorative.
- **Avatar:** initials from Unicode names, the `Person` icon, sizes, density and font size, a failing image, its accessible name.
- **Remote:** a fake transport for every rule (schemes, credentials, redirects and their limit, status, content type mismatch, size cap, timeouts), the disk cache (hit, stale on failure, `no-store`, eviction, a broken entry, a missing cache folder, two loads of one URL at once), the memory cache, and a loopback server for one real HTTP round trip.
- **Assets:** routing by namespace, a missing application asset, test injection.
- **Logging,** in a file of its own, run 20 times, including that no URL, host, or path appears.

### The test extension

`examples/images_tour`, loaded by `app/yard/src/dev/review.rs`, on the tour card template. In `cargo run -p yard dev` it is the **Images** tab, opened from the Tours list or with **Tours: Open Images**; it does nothing until the tab is first selected, and `IMAGES_TOUR=<case>` opens the tab on that case at startup. All images are original fixtures in the example; the remote case uses a local server started by the tour on the loopback address.

| Case | What it shows |
|---|---|
| `sources` | One image from bytes, a file, and an asset; `Contain` and `Cover` side by side; a broken image and a missing one with their fallback; "Try again" writes the missing file and shows it with `.retry`; one small SVG at 16 and 48 px. |
| `avatars` | Avatars with a photo, with initials (Vietnamese, CJK, emoji names), with the `Person` icon, in three sizes, and one whose image fails. |
| `remote` | Images from a local server that lives while the card is shown, reached through a transport that serves only the tour's own images: a slow one (placeholder), a good one, a refused one (wrong type, too large), a redirect; "Reload" shows the cache hit; "Go offline" stops the server and the cached image still shows. |

## Stages

Done. `yard_ui/image` (with `Avatar`, the decoder, and the remote loader) was written in `src/dev/` and promoted (`9292d2c`). The production parts it changed were stamped after review: `yard_app/startup` (`ApplicationAssets`, `run_with_assets`, and installing the remote loader), `yard_test/harness` (an asset source in tests), `yard_test/logs` (`capture_logs_on_all_threads`), and `yard_ui/icon` (Zed's `Image` and `Person` icons).

## Parts

- **A:** `Image` and `Avatar` with bytes, files, and assets; decode limits; placeholders and fallbacks; accessibility; the application asset source.
- **B:** remote images: URL checks, transport, disk and memory caches, offline, logging.
- **C:** the tour.

## Not in this slice

- Animation playback, remote SVG, authenticated images, and URLs other than HTTPS.
- An image viewer (pan, zoom), editing, and cropping.
- A limit for hosts reached through redirects: only the host of the image's own URL counts.
- A status indicator on avatars.
- Changing what the shared HTTP and cache-folder groups log.
