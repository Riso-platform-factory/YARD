use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_shell::{Extension, Titled};
use yard_ui::{Label, List, ListItem, TextInput};

gpui::actions!(workbench_tour, [DumpAccessibilityTree]);

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("WORKBENCH_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("workbench-tour-init").entered();
    if let Some(directory) = std::env::var_os("WORKBENCH_A11Y_DUMPS")
        .filter(|directory| !directory.is_empty())
        .map(|directory| Path::new(&directory).components().collect::<PathBuf>())
        .filter(|directory| is_dump_directory(directory))
    {
        let path = directory.join("workbench-tree.json");
        ext.on_action(cx, move |_: &DumpAccessibilityTree, window, _| {
            let _group = tracing::info_span!("workbench-tour-dump").entered();
            let Some(tree) = window.debug_a11y_tree_json().filter(|_| window.is_a11y_active()) else {
                tracing::info!(reason = "no assistive technology is active", "dump refused");
                return;
            };
            match write_dump(&directory, &path, tree.as_bytes()) {
                Ok(()) => tracing::debug!(path = %path.display(), "wrote accessibility tree"),
                Err(error) => tracing::error!(path = %path.display(), %error, "could not write accessibility tree"),
            }
        });
        let key = if cfg!(target_os = "macos") {
            "cmd-shift-f12"
        } else {
            "ctrl-shift-f12"
        };
        ext.bind_keys(cx, &[(key, Box::new(DumpAccessibilityTree), "Shell")]);
    }
    ext.register(cx, "workbench_tour.files", &[], |_, _, _, cx| {
        cx.new(|_| Files).into()
    });
    ext.register_title::<Files>(cx, "workbench_tour.files");
    ext.register(cx, "workbench_tour.note", &[], |node, _, _, cx| {
        let (title, text) = match node.as_str() {
            "workbench-tour-outline" => ("Outline", "Document outline"),
            "workbench-tour-output" => ("Output", "Build output"),
            _ => ("Problems", "No problems detected"),
        };
        cx.new(|_| Note { title, text }).into()
    });
    ext.register_title::<Note>(cx, "workbench_tour.note");
    ext.register(cx, "workbench_tour.editor", &[], |_, _, window, cx| {
        cx.new(|cx| TextInput::new(window, cx).placeholder("Type in the editor"))
            .into()
    });
    for (id, component, part) in [
        (
            "workbench-tour-files",
            "workbench_tour.files",
            "yard-primary-side-bar",
        ),
        (
            "workbench-tour-outline",
            "workbench_tour.note",
            "yard-secondary-side-bar",
        ),
        ("workbench-tour-output", "workbench_tour.note", "yard-panel"),
        (
            "workbench-tour-problems",
            "workbench_tour.note",
            "yard-panel",
        ),
    ] {
        ext.place(cx, id, component, part, "children");
        tracing::debug!(node = id, part, "placed tour content");
    }
    ext.place_root(cx, "workbench-tour-editor", "workbench_tour.editor");
}

fn is_dump_directory(directory: &Path) -> bool {
    fs::symlink_metadata(directory).is_ok_and(|metadata| metadata.is_dir())
}

fn write_dump(directory: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    if !is_dump_directory(directory) {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "dump directory is unavailable",
        ));
    }
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "dump destination is not a regular file",
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    static NEXT_DUMP: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let temporary = directory.join(format!(
        ".workbench-tree.{}.{now:x}.{}.tmp",
        std::process::id(),
        NEXT_DUMP.fetch_add(1, Ordering::Relaxed),
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    // Rename replaces a directory entry, so a destination symlink that
    // appeared after the check is never opened or written through.
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err()
        && let Err(error) = fs::remove_file(&temporary)
    {
        tracing::warn!(path = %temporary.display(), %error, "could not remove temporary dump");
    }
    result
}

struct Files;

impl Render for Files {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering workbench tour files");
        List::new().id("workbench-tour-files").children(
            ["Cargo.toml", "src/main.rs", "src/startup.rs"]
                .into_iter()
                .map(|name| ListItem::new(name).child(Label::new(name))),
        )
    }
}

impl Titled for Files {
    fn title(&self, _: &App) -> SharedString {
        "Files".into()
    }
}

struct Note {
    title: &'static str,
    text: &'static str,
}

impl Titled for Note {
    fn title(&self, _: &App) -> SharedString {
        self.title.into()
    }
}

impl Render for Note {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering workbench tour note");
        div().p_2().child(Label::new(self.text))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn dump_replaces_a_file_atomically_and_refuses_symlinks() -> io::Result<()> {
        struct Directory(PathBuf);
        impl Drop for Directory {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let directory = std::env::temp_dir().join(format!(
            "yard-workbench-dump-{}-{}",
            std::process::id(),
            now.as_nanos(),
        ));
        fs::create_dir(&directory)?;
        let directory = Directory(directory);
        let path = directory.0.join("workbench-tree.json");
        write_dump(&directory.0, &path, b"first")?;
        write_dump(&directory.0, &path, b"second")?;
        assert_eq!(fs::read(&path)?, b"second");
        assert_eq!(fs::read_dir(&directory.0)?.count(), 1);

        let target = directory.0.join("untouched");
        fs::write(&target, b"original")?;
        fs::remove_file(&path)?;
        symlink(&target, &path)?;
        assert!(write_dump(&directory.0, &path, b"replacement").is_err());
        assert_eq!(fs::read(&target)?, b"original");
        assert!(fs::symlink_metadata(&path)?.is_symlink());

        let alias = directory.0.join("alias");
        symlink(&directory.0, &alias)?;
        assert!(!is_dump_directory(&alias));
        assert!(write_dump(&alias, &alias.join("workbench-tree.json"), b"replacement").is_err());
        Ok(())
    }
}
