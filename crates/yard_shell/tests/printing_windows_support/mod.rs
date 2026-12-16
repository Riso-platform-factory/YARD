//! Hidden production seams required for #69, re-exported from yard_shell.
//! set_print_product_name(cx: &mut App, product_name: &str) sets the product
//! identity used by production printing independently of set_window_title.
//! set_windows_print_hooks(cx: &mut App, hooks: Arc<dyn WindowsPrintHooks>).
//! WindowsPrintHooks: Send + Sync + 'static:
//!   dialog(&self, request: WindowsDialogRequest) -> WindowsDialogAnswer;
//!   device_cap(&self, index: i32) -> i32;
//!   spool(&self, operation: WindowsSpoolOperation) -> bool;
//!   font_resource(&self, handle: isize, added: bool);
//!   finished(&self); // worker barrier, after native cleanup, on every exit
//! The hook borrows its DC to production; it retains ownership. Real GDI draws
//! and private font add/remove calls still run. spool replaces ONLY the spool
//! calls (StartDoc/StartPage/EndPage/EndDoc/AbortDoc cannot spool an EMF DC).
//! font_resource observes successful native add/remove, not simulated cleanup.
//! windows_layout_for_tests(&Pages) -> Vec<WindowsLayoutPage> reads existing
//! shaped glyphs/underline geometry in points, without shaping or GDI conversion.
//! type WindowsLayoutGlyph = (u16, f32, f32); // glyph, absolute x/y points
//! type WindowsLayoutRect = (f32, f32, f32, f32); // left/top/right/bottom points
//! type WindowsLayoutPage = (Vec<WindowsLayoutGlyph>, Vec<WindowsLayoutRect>);
#![allow(dead_code)]

use gpui::TestAppContext;
use std::{
    collections::HashSet,
    sync::{Arc, Condvar, Mutex},
    thread::ThreadId,
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::Gdi::{
        CloseEnhMetaFile, CreateEnhMetaFileW, DeleteEnhMetaFile, GetEnhMetaFileBits, HDC,
    },
    core::PCWSTR,
};
use yard_shell::{
    WindowsDialogAnswer, WindowsDialogRequest, WindowsPrintHooks, WindowsSpoolOperation,
};

pub const TEST_PRODUCT_NAME: &str = "Windows Print Test Product 69 Ω";

pub struct State {
    pub requests: Vec<WindowsDialogRequest>,
    pub thread: Option<ThreadId>,
    pub operations: Vec<WindowsSpoolOperation>,
    pub active_fonts: HashSet<isize>,
    pub added: usize,
    pub removed: usize,
    pub dc: isize,
    pub answer: u32,
    pub fail_page: bool,
    pub gate_dialog: bool,
    pub gate_page: bool,
    pub blocked: bool,
    pub released: bool,
    pub done: bool,
    pub com_sta: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            requests: vec![],
            thread: None,
            operations: vec![],
            active_fonts: HashSet::new(),
            added: 0,
            removed: 0,
            dc: 0,
            answer: 1,
            fail_page: false,
            gate_dialog: false,
            gate_page: false,
            blocked: false,
            released: false,
            done: false,
            com_sta: false,
        }
    }
}
#[derive(Default)]
pub struct Hooks {
    pub state: Mutex<State>,
    gate: Condvar,
}
impl Hooks {
    fn block<'a>(
        &self,
        mut state: std::sync::MutexGuard<'a, State>,
    ) -> std::sync::MutexGuard<'a, State> {
        state.blocked = true;
        while !state.released {
            state = self.gate.wait(state).unwrap();
        }
        state
    }
    pub fn release(&self) {
        self.state.lock().unwrap().released = true;
        self.gate.notify_all();
    }
    pub fn emf(&self) -> Vec<u8> {
        let mut state = self.state.lock().unwrap();
        assert_ne!(state.dc, 0);
        unsafe {
            let emf = CloseEnhMetaFile(HDC(state.dc as *mut _));
            state.dc = 0;
            assert!(!emf.is_invalid());
            let size = GetEnhMetaFileBits(emf, None);
            let mut bytes = vec![0; size as usize];
            assert_eq!(GetEnhMetaFileBits(emf, Some(&mut bytes)), size);
            assert!(DeleteEnhMetaFile(Some(emf)).as_bool());
            bytes
        }
    }
    pub fn assert_fonts_removed(&self) {
        let state = self.state.lock().unwrap();
        assert!(state.added > 0, "bundled fonts were loaded privately");
        assert_eq!(state.added, state.removed);
        assert!(state.active_fonts.is_empty());
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        let dc = self.state.get_mut().unwrap().dc;
        if dc != 0 {
            unsafe {
                let _ = DeleteEnhMetaFile(Some(CloseEnhMetaFile(HDC(dc as *mut _))));
            }
        }
    }
}
impl WindowsPrintHooks for Hooks {
    fn dialog(&self, request: WindowsDialogRequest) -> WindowsDialogAnswer {
        let mut state = self.state.lock().unwrap();
        state.requests.push(request);
        state.thread = Some(std::thread::current().id());
        state.done = false;
        {
            use windows::Win32::System::Com::{
                APTTYPE, APTTYPE_MAINSTA, APTTYPE_STA, APTTYPEQUALIFIER, CoGetApartmentType,
            };
            let mut apartment = APTTYPE::default();
            let mut qualifier = APTTYPEQUALIFIER::default();
            unsafe {
                CoGetApartmentType(&mut apartment, &mut qualifier).unwrap();
            }
            state.com_sta = apartment == APTTYPE_STA || apartment == APTTYPE_MAINSTA;
        }
        if state.gate_dialog {
            state = self.block(state);
        }
        match state.answer {
            0 => WindowsDialogAnswer::Cancel,
            2 => WindowsDialogAnswer::Apply,
            3 => WindowsDialogAnswer::Failed,
            _ => {
                let dc = unsafe { CreateEnhMetaFileW(None, PCWSTR::null(), None, PCWSTR::null()) };
                assert!(!dc.is_invalid());
                state.dc = dc.0 as isize;
                WindowsDialogAnswer::Print(state.dc)
            }
        }
    }
    fn device_cap(&self, index: i32) -> i32 {
        match index {
            88 => 300,   // LOGPIXELSX
            90 => 600,   // LOGPIXELSY: deliberately non-square
            112 => 37,   // PHYSICALOFFSETX
            113 => 53,   // PHYSICALOFFSETY
            110 => 2550, // PHYSICALWIDTH: Letter even for an A4 document
            111 => 6600,
            8 => 2476,
            10 => 6494,
            _ => 0,
        }
    }
    fn spool(&self, operation: WindowsSpoolOperation) -> bool {
        let mut state = self.state.lock().unwrap();
        assert_eq!(Some(std::thread::current().id()), state.thread);
        let page = matches!(operation, WindowsSpoolOperation::StartPage);
        let end_page = matches!(operation, WindowsSpoolOperation::EndPage);
        state.operations.push(operation);
        if end_page && state.gate_page {
            state = self.block(state);
        }
        !(page && state.fail_page)
    }
    fn font_resource(&self, handle: isize, added: bool) {
        let mut state = self.state.lock().unwrap();
        assert_ne!(handle, 0);
        if added {
            assert!(state.active_fonts.insert(handle));
            state.added += 1;
        } else {
            assert!(state.active_fonts.remove(&handle));
            state.removed += 1;
        }
    }
    fn finished(&self) {
        self.state.lock().unwrap().done = true;
    }
}
pub fn install(cx: &mut TestAppContext) -> Arc<Hooks> {
    cx.executor().allow_parking();
    let hooks = Arc::new(Hooks::default());
    cx.update(|cx| {
        yard_shell::set_print_product_name(cx, TEST_PRODUCT_NAME);
        yard_shell::set_print_system(cx, yard_shell::PrintSystem::Windows);
        yard_shell::set_windows_print_hooks(cx, hooks.clone());
    });
    hooks
}
pub fn wait(cx: &mut TestAppContext, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        cx.run_until_parked();
        if ready() {
            return;
        }
        assert!(Instant::now() < deadline, "Windows print worker timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}
pub fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
pub fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    u32_at(bytes, offset) as i32
}
pub type DeviceGlyph = (u16, i32, i32);
pub type DeviceRect = (i32, i32, i32, i32);

/// Parse the actual EMF bytes, including per-glyph displacements (ETO_PDY).
pub fn drawing(bytes: &[u8]) -> (Vec<DeviceGlyph>, Vec<DeviceRect>) {
    let mut glyphs = vec![];
    let mut rectangles = vec![];
    let mut offset = 0;
    while offset < bytes.len() {
        let record = &bytes[offset..];
        let size = u32_at(record, 4) as usize;
        assert!(size >= 8 && size <= record.len());
        let record = &record[..size];
        match u32_at(record, 0) {
            84 => {
                // EMR_EXTTEXTOUTW
                let flags = u32_at(record, 52);
                assert_ne!(flags & 0x10, 0, "ETO_GLYPH_INDEX required");
                let count = u32_at(record, 44) as usize;
                let text = u32_at(record, 48) as usize;
                let dx = u32_at(record, 72) as usize;
                assert!(dx > 0, "explicit layout positions required");
                let (mut x, mut y) = (i32_at(record, 36), i32_at(record, 40));
                let pdy = flags & 0x2000 != 0;
                for index in 0..count {
                    let glyph = u16::from_le_bytes(
                        record[text + index * 2..text + index * 2 + 2]
                            .try_into()
                            .unwrap(),
                    );
                    glyphs.push((glyph, x, y));
                    let advance = dx + index * if pdy { 8 } else { 4 };
                    x += i32_at(record, advance);
                    if pdy {
                        y += i32_at(record, advance + 4);
                    }
                }
            }
            43 => rectangles.push((
                i32_at(record, 8),
                i32_at(record, 12),
                i32_at(record, 16),
                i32_at(record, 20),
            )),
            76 if u32_at(record, 40) == 0x00f00021 => {
                // FillRect/PatBlt may encode a PATCOPY EMR_BITBLT instead
                // of EMR_RECTANGLE. Both are filled rectangle primitives.
                let (x, y) = (i32_at(record, 24), i32_at(record, 28));
                rectangles.push((x, y, x + i32_at(record, 32), y + i32_at(record, 36)));
            }
            _ => {}
        }
        offset += size;
    }
    (glyphs, rectangles)
}
