# Cache tour

This tour exercises `cache-dir` (#32), the folder where an application and its extensions keep files they can rebuild.

Its card follows the tour card template (`docs/src/development/ui-design-rules.md`): a title naming the feature, section headings for its case groups, and each group's status line inside the group. Test-only fixtures sit in their own group.

In `cargo run -p yard dev` it is the **Cache folder** tab: open it from the Tours list, or with **Tours: Open Cache folder** in the command palette. It does nothing until its tab is first selected. `CACHE_TOUR=<case>` opens its tab on that case at startup. A plain `cargo run -p yard dev` therefore shows only what the application itself does.

## Cases

| Case | Command | What to look for |
|---|---|---|
| Under a home | `YARD_HOME=$(mktemp -d) CACHE_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev` | See "Under a home" below. |
| Platform folder (macOS) | `CACHE_TOUR=1 YARD_LIFECYCLE=debug cargo run -p yard dev`, with `YARD_HOME` unset | See "Platform folder (macOS)" below. |
| Linux | `XDG_CACHE_HOME=/tmp/xdg CACHE_TOUR=1 cargo run -p yard dev` | The folder is `/tmp/xdg/yard/cache_tour`. Without `XDG_CACHE_HOME` it is `~/.cache/yard/cache_tour`. |
| Windows | `$env:CACHE_TOUR = '1'; cargo run -p yard dev` | The folder is `%LOCALAPPDATA%\yard\Cache\cache_tour`. |
| Blocked | Create a file where the folder would go: `mkdir -p $H/cache && touch $H/cache/cache_tour`. Then run with `YARD_HOME=$H CACHE_TOUR=1`. | The card shows `No cache folder: the cache folder <path> could not be created: <os error>`, with no Reveal button. The trace has one `WARN` in `cache-dir{extension=cache_tour}`, the same `WARN` is in `yard.log`, and there is no `ERROR`. |

### Under a home

- **The card:**
  - it shows `<home>/cache/cache_tour`;
  - after **Write sample**, it says `hello.txt written`;
  - the file holds "Hello from the cache tour."
- **The trace:**
  - `paths-resolve` has a `cache` line with `<home>/cache`;
  - `cache-dir{extension=cache_tour}` has a `ready` line with the folder.
- **"Reveal"** opens the folder in Finder, or in the file manager on Linux and Windows.

### Platform folder (macOS)

- **The card:** it shows `~/Library/Caches/yard/cache_tour`; after **Write sample**, `hello.txt` is there.
- **After the run:** the folder is disposable. Delete `~/Library/Caches/yard` afterwards if you like.
