use gpui::{App, ClipboardItem};
use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};
use std::{cell::Cell, path::PathBuf, rc::Rc};
use yard_shell::{ClipboardAdapter, ClipboardKind, ClipboardRefusal, set_clipboard_adapter};

pub struct TestClipboard {
    image_writes: bool,
    file_writes: bool,
    writes: Rc<Cell<usize>>,
}

impl TestClipboard {
    pub fn install(cx: &mut App, image_writes: bool, file_writes: bool) -> Rc<Cell<usize>> {
        let writes = Rc::new(Cell::new(0));
        set_clipboard_adapter(
            cx,
            Box::new(Self {
                image_writes,
                file_writes,
                writes: writes.clone(),
            }),
        );
        writes
    }
}

impl ClipboardAdapter for TestClipboard {
    fn supports_write(&self, kind: ClipboardKind) -> bool {
        match kind {
            ClipboardKind::Text => true,
            ClipboardKind::Image => self.image_writes,
            ClipboardKind::Files => self.file_writes,
        }
    }

    fn read(&self, cx: &App) -> Result<Option<ClipboardItem>, ClipboardRefusal> {
        Ok(cx.read_from_clipboard())
    }

    fn write(&self, cx: &App, item: ClipboardItem) -> Result<(), ClipboardRefusal> {
        self.writes.set(self.writes.get() + 1);
        cx.write_to_clipboard(item);
        Ok(())
    }
}

pub fn grayscale_png(width: u32, height: u32) -> Vec<u8> {
    let mut png = Vec::new();
    let pixels = vec![0; (width * height) as usize];
    PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, ColorType::L8.into())
        .unwrap();
    png
}

pub fn local_path(name: &str) -> PathBuf {
    #[cfg(windows)]
    let folder = r"C:\tmp";
    #[cfg(not(windows))]
    let folder = "/tmp";
    PathBuf::from(folder).join(name)
}
