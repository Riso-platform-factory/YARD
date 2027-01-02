# Extensions

Applications built on YARD are composed of extensions. An extension is a Rust crate compiled into the application and listed in the application's composition root. There is no runtime plugin loading; extensions may depend on each other's crates directly.

What an extension shows goes in the window's regions: views in the side bars, items in the bars, and pages in the body, each page with its tab in the title bar ([The Window's Regions](../layout.md#the-windows-regions)). An extension never draws bars, side bars, or tabs of its own.

Platform extensions that ship with YARD (such as `command_palette`) live in `extensions/`. They reach the platform only through `yard_shell::Extension` and `yard_ui`, and never depend on Zed's GPL crates.

## Application Extensions

An application's own extensions live in `app/<name>/extensions/<extension>/`, one crate per folder. Because the workspace's `app/*` glob in the root `Cargo.toml` does not match nested directories, add each extension path to `workspace.members` (or add `"app/<name>/extensions/*"` to cover all of them). Then add the crate as a dependency in `app/<name>/Cargo.toml` and register its `init` function in `EXTENSIONS`, in `app/<name>/src/startup.rs`.

## Initialization and Namespaces

Each extension exports an initialization function:

```rust
pub fn init(cx: &mut gpui::App, ext: &yard_shell::Extension) {
    // register components, settings, actions, keys, URL handlers, and default layout nodes
}
```

The composition root creates a handle per extension with `yard_shell::Extension::new(cx, name)` and passes it to `init`. The handle enforces namespace ownership and load order:

- Component IDs, named layout IDs, window-wide action handlers, settings sections, URL handlers, extension stores, colors, and icons are all scoped to the extension's own `name`.
- The namespace `yard` belongs to the shell, and the name `extensions` to the settings section that turns extensions off.
- The user can turn an extension off in `settings.json` (see [Settings](../settings.md#turning-extensions-off)); its `init` then does not run at that start. YARD does not know that one extension depends on another: an extension that places nodes in another one's slots, needs its context, or reads its settings section meets what it would meet if that extension were not in the list, and reading the section of an extension that is off panics. An application whose extensions depend on each other says in its own documentation which ones cannot be turned off alone.
- When one extension places a node into another extension's slot, it places its own component (or an allowed shell component) and the parent node must already exist—so the contributing extension must be listed after the parent extension in the composition root.
- Violating namespace rules, registering the same resource twice, or passing a malformed identifier is refused with an `ERROR` log.

For registering components, slots, props, contexts, item slots, and named layouts, see [Layout and Components](./extensions/layout-and-components.md).

## Actions and Key Bindings

An extension declares GPUI actions in a namespace matching its extension name:

```rust
gpui::actions!(my_ext, [DoSomething, Ping]);
```

### Renaming an Action

Users' `keymap.json` files name actions. To rename one, keep its former name with GPUI's `deprecated_aliases`, so their bindings keep working (see [Key Bindings](../key-bindings.md#precedence-and-validation)):

```rust
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = my_ext, deprecated_aliases = ["my_ext::OldName"])]
struct NewName;
```

### Binding Default Keys

```rust
ext.bind_keys(
    cx,
    &[
        ("ctrl-alt-i", Box::new(DoSomething), "my_ext"),
        ("ctrl-alt-p", Box::new(Ping), "Shell"),
    ],
);
```

- Extension bindings are registered after the shell's defaults and before [`keymap.json`](../key-bindings.md#user-keymap-file), so extensions can override shell keys and users can override both.
- Invalid keystrokes or key contexts log an `ERROR` and are skipped without blocking the remaining bindings.

### Handling Actions

- **Component-scoped actions:** Take the node's focus handle (`yard_shell::focus_handle(cx, node)`) and track it on the component's element, giving that element an id and a role (`Group` will do), so a screen reader sees the focus there. Attach `.key_context("my_ext")`, and handle the action with GPUI's `.on_action(...)` on the same element. The action runs only while that component has focus. Once the component has taken the handle, the shell no longer tracks it on its own wrapper. Take it when the component is created or in its own render, not first inside a cached child view. To ask whether a node has focus, or to focus it from code, without taking it, use `yard_shell::node_focus_handle(cx, node)`. See [accessibility](../development/accessibility.md).
- **Window-wide actions:** Register a handler on the shell root with `ext.on_action::<Ping>(cx, |action, window, cx| { ... })`. The action must belong to the extension's own namespace. The handler runs inside an `extension-action` trace group regardless of which node has focus.

## Overlays: Toasts, Modals, Prompts, and File Dialogs

Extensions display transient UI above the window layout through their handle:

- **Toasts:** One toast is visible in a window at a time; the others wait, errors first. A toast belongs to the extension that showed it:
  ```rust
  let toast = yard_ui::Toast::new(yard_ui::ToastKind::Info, "Saved")
      .action("Undo", |window, cx| { /* ... */ });
  ext.show_toast(toast.key("saved"), window, cx); // replaces this extension's toast with that key
  ext.hide_toast(window, cx);                     // the visible one, if it is this extension's
  ext.hide_toast_key("saved", window, cx);        // visible or waiting
  ```
  `yard_shell::has_toast(window, cx)` reports whether a toast is visible.
- **Modals:** Implement `yard_ui::ModalView` (which extends GPUI's `ManagedView` with an optional `fn dims_background(&self) -> bool`, default `false`). Opening a different modal type replaces the active modal; toggling the same type closes it:
  ```rust
  ext.toggle_modal(window, cx, |window, cx| MyModal::new(window, cx));
  ext.hide_modal(window, cx);
  let free = ext.request_modal_close(window, cx);
  ```
  `yard_shell::has_modal(window, cx)` reports whether a modal is open. `toggle_modal` opens at once when no modal is open; otherwise it runs after the current update, so a modal may call it on itself, and the builder owns what it uses.

  A modal with something to lose implements `on_before_dismiss`. It is asked for `Escape`, `ClickOutside`, `Toggle`, and `Replaced`; returning `false` keeps the modal open. `DismissEvent` and `hide_modal` are final and never ask, and `hide_modal` returns whether a modal closed. Before a command shows something in place of the modal, such as a page, call `request_modal_close`: it asks with `Replaced` and returns whether no modal is open any more. `open_page` does not ask: its page opens under the modal, which keeps the keyboard.

  The hook looks like this:
  ```rust
  fn on_before_dismiss(&mut self, _: ModalHideReason, window: &mut Window, cx: &mut Context<Self>) -> bool {
      if !self.changed {
          return true;
      }
      let form = cx.weak_entity();
      self.ext.prompt(discard_prompt(), window, cx, move |answer, cx| {
          if answer == Some(0) {
              form.update(cx, |_, cx| cx.emit(DismissEvent)).ok(); // the form may be gone by now
          }
      });
      false
  }
  ```
  Do not call `toggle_modal` or `hide_modal` inside the hook: the layer is waiting for its answer.
- **Prompts:** Show a native OS dialog with `ext.prompt(prompt, window, cx, callback)`. `Prompt::new` takes button labels as `&[&str]`, and `callback` receives `Option<usize>` (zero-based answer index, or `None` if dismissed without an answer):
  ```rust
  let prompt = yard_shell::Prompt::new(
      gpui::PromptLevel::Warning,
      "Discard changes?",
      &["Discard", "Cancel"],
  )
  .detail("Unsaved changes will be lost.");
  ext.prompt(prompt, window, cx, |answer, cx| {
      // `answer` is Some(index) or None if dismissed
  });
  ```
- **File dialogs:** Choose files or folders with the system's open dialog, or a path to save to with its save dialog. The options are GPUI's `PathPromptOptions`; Linux and Windows cannot mix files and folders, and show a folder chooser when both are asked. Each callback runs once, later, with `Ok(Some(..))`, with `Ok(None)` when the user cancelled, or with a `FileDialogError` when the dialog could not open: tell the user with its `message(cx)`, or a Linux desktop without a file chooser portal looks as if nothing happened. The save dialog only returns a path; the extension writes the file:
  ```rust
  let options = gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None };
  ext.choose_paths(options, cx, |result, cx| match result {
      Ok(Some(paths)) => { /* open them */ }
      Ok(None) => {}
      Err(error) => { let text = error.message(cx); /* show it in a toast or a status line */ }
  });
  ext.choose_new_path(&directory, Some("Untitled.txt"), cx, |result, cx| { /* the same, with one path */ });
  ```
  Both run in a `file-dialog{extension, kind}` trace group, and a chosen path never reaches the diagnostic log. File type filters and a starting folder for the open dialog wait for GPUI.

## Settings Sections

An extension declares its own configuration section in [`settings.json`](../settings.md) by implementing `yard_settings::Settings`. Add `serde::Serialize` as well if the section will be updated programmatically via `yard_settings::write`:

```rust
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MySettings {
    pub limit: usize,
}

impl yard_settings::Settings for MySettings {
    const KEY: &'static str = "my_ext";
}
```

Register the section during `init`. To let the user change it in Settings, register it as editable; this needs `serde::Serialize` and `schemars::JsonSchema` on the type, and each field's doc comment or catalog entry becomes its help text:

```rust
ext.register_editable_settings::<MySettings>(cx);
```

Settings shows a field's title and help from the extension's catalog, under `settings.<field>.title` and `settings.<field>.help` (for the extension `tasks`, the keys are `tasks.settings.show_done.title` and `tasks.settings.show_done.help`). Without them, it shows the field's name made readable and the doc comment from the schema.

A section with many fields can be shown in several cards, the last one folded under an "Advanced" row. Declare them on the type with `#[schemars(extend("x-yard-groups" = [{"key": "list", "fields": ["show_done"]}, {"key": "advanced", "fields": ["page_size"], "collapsed": true}]))]`; a card's heading is the catalog key `tasks.settings.group.list.title` ([What a section declares](../development/settings-groups.md#what-a-section-declares)).

A section only read by code, never shown to the user, uses `ext.register_settings::<MySettings>(cx)` instead. End-app users change settings in the app's Settings (Cmd+, or Ctrl+,, or the application menu), never by editing `settings.json`.


- `T::KEY` must equal the extension's name; otherwise registration is refused with an `ERROR`. Registering a duplicate section key logs an `ERROR` and retains the first registration.
- Read the current value with `yard_settings::get::<MySettings>(cx) -> &MySettings`.
- Observe live changes with `yard_settings::observe::<MySettings>(cx, |cx| { ... })` (returns a `gpui::Subscription`).
- To rename a field, list its former names in `Settings::FIELD_ALIASES`, as `(former, current)` pairs: `const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("max", "limit")];`. A field renamed twice lists both former names with its current name; a former name never points at another former name. The user's file is read under either name and renamed when the user next changes that field ([Renamed Fields](../settings.md#renamed-fields)).
- A section can refuse a value before it is written by implementing `Settings::validate`, which returns a catalog key for the editor to show ([proxy-credentials](../development/proxy-credentials.md)).
- Update a single field and write `settings.json` atomically with `yard_settings::write::<MySettings>(cx, "limit", serde_json::json!(20))`. `write` requires `T: Settings + serde::Serialize` and validates that the field exists in serialized `T::default()` and deserializes cleanly before writing. It returns a `gpui::Task<WriteOutcome>`: the write runs off the UI thread, and observers see the new value once it is saved; `write_fields::<MySettings>(cx, &[("a", …), ("b", …)])` changes several fields in one write, all or none (see [Settings](../settings.md#live-reload-and-programmatic-writes)).

## Saved State

YARD offers three persistence mechanisms for extensions in the data directory: per-node state, a private JSON key-value store, and the application's SQLite database ([Storing Data](./storing-data.md)). Application startup configures their paths with `yard_shell::set_state_file`, `yard_shell::set_store_dir`, and `yard_shell::set_data_file`.

### Per-Node State (`state.json`)

Components can persist small view state per node ID across restarts by implementing `yard_shell::NodeState`:

```rust
impl yard_shell::NodeState for MyView {
    fn save_state(&self, cx: &gpui::App) -> serde_json::Value {
        serde_json::json!({ "count": self.count })
    }

    fn restore_state(
        &mut self,
        state: serde_json::Value,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(count) = state.get("count").and_then(|v| v.as_u64()) {
            self.count = count as usize;
        }
    }
}
```

Register the stateful component during `init`:

```rust
ext.register_state::<MyView>(cx, "my_ext.card");
```

`state.json` uses format version `1`, storing a `windows` array (in session order) where each element maps node IDs to `{"component": "<component_id>", "state": <json>}`:

```json
{
  "version": 1,
  "windows": [
    {
      "card": { "component": "my_ext.card", "state": { "count": 3 } }
    }
  ]
}
```

- Call `yard_shell::state_changed(cx)` whenever the view's persistent state changes. Saves are debounced by `300ms` with a maximum wait of `2s` during continuous edits, written asynchronously on the background executor, and flushed once more on quit. Closing the last window while the application stays running captures that window's state and queues a debounced save.
- If `state.json` is unreadable or from a newer version, YARD logs a `WARN`, starts without saved state, and leaves the file untouched for the run. A corrupt file is moved to `state.json.corrupt.bak` first; fresh state is saved only if that worked ([data-migrations](../development/data-migrations.md)).
- On startup, `restore_state` is called once when the node's view is first created if the saved entry matches the node's current component ID. Views opened in a new window (`yard::NewWindow`) or recreated after removal start from their defaults.
- If a component's registered `NodeState` view type does not match the created view's concrete type, YARD logs an `ERROR` once each time the node's view is created (again after the node is removed and added, or its layout is shown again) and skips saving and restoring state for it.
- Built-in view state for `yard.tabs` (`selected`) and `yard.window` (`zoomed`) uses the same mechanism in `state.json`. A saved tab selection that is hidden, empty, or gone falls back to the first shown tab; an invalid saved zoom target is cleared.
- Copies created by item slots are not saved in `state.json`.

### Extension Key-Value Store (`store/<extension>.json`)

For small application-wide values that do not belong to a single layout node, use the extension handle's private JSON key-value store:

```rust
let count = ext.stored(cx, "starts").and_then(|v| v.as_u64()).unwrap_or(0);
ext.store(cx, "starts", serde_json::json!(count + 1));
ext.unstore(cx, "obsolete_key");
```

Each store file (`<data>/store/<extension>.json`) uses format version `1` and wraps entries under `"values"`:

```json
{
  "version": 1,
  "values": {
    "starts": 1
  }
}
```

- Keys must be non-empty strings (empty keys are refused with an `INFO` log).
- Each extension can read and write only its own file.
- The file is read lazily on first access, debounced with the same `300ms` / `2s` burst policy on writes, and flushed on quit.
- A missing store file starts empty. A newer or unreadable file logs a `WARN`, starts empty in memory, and is left untouched for the run. A corrupt file is moved to `.corrupt.bak`, and fresh saves are allowed only if that worked.

### Cache Folder (`<cache>/<extension>/`)

For files the extension can rebuild (thumbnails, indexes, downloaded responses), use its own cache folder instead of the data folder, which users back up:

```rust
match ext.cache_dir(cx) {
    Ok(dir) => std::fs::write(dir.join("thumbs.bin"), bytes)?,
    Err(error) => log::info!("no cache this time: {error}"),
}
```

- **The folder is created on every call,** so one the user or the OS deleted comes back. Treat everything in it as disposable.
- **`CacheDirError::Create`** means the folder could not be created. It is logged once as a `WARN`, and the next call tries again.
- **`CacheDirError::NotSet`** means the shell was started without `yard_app`.
- **Where the cache folder is** on each system: see [Product Configuration](./product-config.md).

## Opening URLs

Extensions can handle custom-scheme URLs addressed to them with `ext.on_open_url(cx, handler)`. See [Opening URLs](./opening-urls.md).

## Opening Files

Extensions receive the files the user opens from the system or the command line by claiming file extensions with `ext.on_open_files(cx, &["labnote"], handler)`. See [Opening Files](./opening-files.md).

## Reference

### Lifecycle Trace Groups

| Group | Fields | When |
|---|---|---|
| `extensions-load` | `count`, `off` | Loading all extensions in startup; `off` counts those turned off in the settings |
| `extension-init` | `extension` | Running one extension's `init`, or logging `turned off` (`INFO`) instead |
| `extensions-setting-changed` | `names` | The `extensions` section changed while running in a way that changes an extension; logs `applies at the next start` (`INFO`) |
| `extension-action` | `action`, `extension` | Running a window-wide extension action handler |
| `state-register` | `component` | Registering `NodeState` for a component |
| `state-restore` | `file` | Reading `state.json` on startup |
| `state-save` | `windows`, `nodes`, `reason` (`change` or `quit`) | Writing `state.json` |
| `store-read` | `extension`, `file` | Reading `<data>/store/<extension>.json` on first access |
| `store-save` | `extension`, `keys`, `reason` (`change` or `quit`) | Writing `<data>/store/<extension>.json` |
