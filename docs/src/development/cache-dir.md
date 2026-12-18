# cache-dir: a folder for regenerable caches

<p><img src="../images/tours/cache_tour.gif" alt="Cache folder tour: Write the sample cache file and read its path and completion status" width="960" /></p>
<p><sub><code>cargo run -p yard dev</code>, tab <b>Cache folder</b>: Write the sample cache file and read its path and completion status.</sub></p>

An application and its extensions need a place for files they can rebuild: downloaded thumbnails, compiled indexes, HTTP responses. Today YARD has `config`, `data`, and `logs`. Putting caches in `data` puts them in the user's backups and in Time Machine, and mixes them with files that cannot be rebuilt. Every platform has a cache location that backups skip and the OS may clear.

## The folder

`yard_paths::Paths::cache_dir()`:

| Where | Folder |
|---|---|
| The product's home variable is set (`<NAME>_HOME`) | `<home>/cache` |
| macOS | `~/Library/Caches/<Name>` |
| Linux and FreeBSD | `$XDG_CACHE_HOME/<name>`, or `~/.cache/<name>` when the variable is unset, empty, or not absolute |
| Windows | `%LOCALAPPDATA%\<Name>\Cache` |

- **How the name is spelled:** `<Name>` is the product name. `<name>` is its lower-case file name, as for the other folders.
- **Why these places:** the folders follow Zed (`paths::cache_dir` uses `dirs::cache_dir()`), Electron's `app.getPath('cache')`, and Tauri's `app_cache_dir`. On Windows, `Cache` under the application's local data folder follows Chromium and Electron, so that the application's folders stay together.
- **When it is created:** YARD does not create the folder at startup. It is created the first time something asks for it.
- **Logging:** `paths-resolve` logs it at `debug`, with the other folders.

## For extensions

```rust
let dir = ext.cache_dir(cx)?;          // <cache>/<extension name>/
std::fs::write(dir.join("thumbs.bin"), bytes)?;
```

- **Each extension has its own subfolder,** `<cache>/<extension name>`. `cache_dir` returns `Result<PathBuf, CacheDirError>`.
- **Every call** checks the folder inside a `cache-dir{extension}` group, so a folder deleted while the application runs comes back. The first successful call in a run logs the path at `debug`.
- **If creating it fails,** the call returns `CacheDirError::Create` with the path and the I/O error. It logs one `WARN` to the diagnostic log, which the lifecycle trace shows in that group, and a later call tries again.
- **Without a cache folder** (a shell started without `yard_app`), the call returns `CacheDirError::NotSet`. It logs one `ERROR` per run. It never invents a folder: a guessed temporary folder cannot be made safe for every user and system, and a caller that gets a path expects it to be the cache.
- **The cache is disposable.** The user or the OS may delete it at any time. YARD itself never deletes it in this slice. An extension must rebuild what it finds missing.
- **No size limit and no cleanup** in this slice.

## Logging

| Group | When |
|---|---|
| `paths-resolve` | at startup; a `cache` line at `debug` |
| `cache-dir{extension}` | each call; `debug` with the path on the first success in a run, one `WARN` (diagnostic log, shown in the trace) when the folder cannot be created, one `ERROR` per run when no cache folder is set |

## Stages

- **Production parts changed, stamped after review:**
  - `yard_paths/directories`;
  - `yard_app/startup`, which hands the folder to the shell.
- **The extension API** is a new part, `yard_shell/cache`. It was written in `src/dev/` and promoted after review, so that `yard_app/startup` calls it directly and the plain `cargo run -p yard` runs no dev code.

## Tests

- **`Paths`:**
  - under a home;
  - on the platform, for each system's rule, including `XDG_CACHE_HOME` being set, unset, empty, or relative on Linux;
  - `Paths::under`.
- **`ext.cache_dir`:**
  - the per-extension subfolder;
  - created on every call, so a deleted folder comes back;
  - two extensions kept apart;
  - a failure to create returns `Err(CacheDirError::Create { path, source })`, logs one `WARN`, and is tried again on the next call;
  - with no cache folder set, `Err(CacheDirError::NotSet)`, one `ERROR` per run, and nothing created.
- **Logging,** in a file of its own, run 20 times.

### The test extension

`examples/cache_tour`. In `cargo run -p yard dev` it is the **Cache folder** tab, opened from the Tours list or with **Tours: Open Cache folder**; it does nothing until the tab is first selected, and `CACHE_TOUR=<case>` opens the tab on that case at startup. With `CACHE_TOUR=1`, it:
- writes `hello.txt` into its cache folder when **Write sample** is pressed;
- shows the path on a card, or the error when there is no cache folder;
- has a button that reveals the folder.

## Not in this slice

- A size limit, eviction, or clearing the cache from a menu.
- A temporary folder.
