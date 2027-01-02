use super::*;
use ::windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HWND, RECT},
        Graphics::Gdi::*,
        Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
        UI::{
            Controls::Dialogs::*,
            WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP},
        },
    },
    core::{PCWSTR, w},
};
use std::sync::Mutex;
use yard_ui::print_layout::{Pages, Paper};

#[derive(Default)]
pub(super) struct NativePrintState(Mutex<Option<PrintOutcome>>);
impl NativePrintState {
    pub(super) fn settle(&self, fallback: PrintResult) -> PrintResult {
        let mut state = self.0.lock().unwrap();
        if let Some(outcome) = *state {
            return outcome.into();
        }
        if fallback == PrintResult::Cancelled {
            *state = Some(PrintOutcome::Cancelled);
        }
        fallback
    }
    fn cancelled(&self) -> bool {
        matches!(*self.0.lock().unwrap(), Some(PrintOutcome::Cancelled))
    }
    fn finish(&self, result: PrintOutcome) -> PrintOutcome {
        *self.0.lock().unwrap().get_or_insert(result)
    }
}

pub struct WindowsDialogRequest {
    pub flags: u32,
    pub paper: i16,
    #[cfg(any(test, feature = "test-support"))]
    pub orientation: i16,
    #[cfg(any(test, feature = "test-support"))]
    pub window: AnyWindowHandle,
}
pub enum WindowsDialogAnswer {
    Cancel,
    Apply,
    Failed,
    Print(isize),
}
pub enum WindowsSpoolOperation {
    StartDoc(String),
    StartPage,
    EndPage,
    EndDoc,
    AbortDoc,
}
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub trait WindowsPrintHooks: Send + Sync + 'static {
    fn dialog(&self, request: WindowsDialogRequest) -> WindowsDialogAnswer;
    fn device_cap(&self, index: i32) -> i32;
    fn spool(&self, operation: WindowsSpoolOperation) -> bool;
    fn font_resource(&self, handle: isize, added: bool);
    fn finished(&self);
    /// Receives fonts still owned when the synchronous DC borrow ends. A hook
    /// retaining its DC may retain this owner until it deselects fonts or deletes
    /// the DC. Dropping the owner retries deletion and retains failures for retry.
    fn font_cleanup(&self, cleanup: WindowsFontCleanup) {
        drop(cleanup);
    }
}

// Failed DeleteObject calls do not surrender ownership. Store handles as isize
// so the retry owner can be shared without moving a borrowed DC across threads.
static RETIRED_FONTS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

#[derive(Default)]
pub struct WindowsFontCleanup {
    handles: Vec<isize>,
}
impl WindowsFontCleanup {
    fn adopt(&mut self, font: HFONT) {
        self.handles.push(font.0 as isize);
    }

    fn delete(&mut self, font: HFONT) -> bool {
        // SAFETY: this collection exclusively owns font. DeleteObject refuses
        // selected objects; failure leaves the handle owned for later cleanup.
        if !unsafe { DeleteObject(font.into()) }.as_bool() {
            return false;
        }
        self.handles.retain(|handle| *handle != font.0 as isize);
        true
    }

    fn retry_retired() {
        RETIRED_FONTS.lock().unwrap().retain(|handle| {
            // SAFETY: every handle is an exclusively owned HFONT whose prior
            // deletion failed. It remains in the owner until deletion succeeds.
            !unsafe { DeleteObject(HGDIOBJ(*handle as *mut _)) }.as_bool()
        });
    }
}
impl Drop for WindowsFontCleanup {
    fn drop(&mut self) {
        let mut retired = RETIRED_FONTS.lock().unwrap();
        for handle in self.handles.drain(..) {
            // SAFETY: these are exclusively owned fonts. A selected font cannot
            // be deleted; keep its ownership in the retry collection on failure.
            if !unsafe { DeleteObject(HGDIOBJ(handle as *mut _)) }.as_bool() {
                retired.push(handle);
            }
        }
    }
}
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_windows_print_hooks(cx: &mut App, hooks: Arc<dyn WindowsPrintHooks>) {
    if cx.is_test() {
        cx.default_global::<Printing>().windows_hooks = Some(hooks);
    }
}

pub(super) fn available(window: AnyWindowHandle, cx: &AsyncApp) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    cx.update(|cx| {
        #[cfg(any(test, feature = "test-support"))]
        if cx.is_test() && cx.default_global::<Printing>().windows_hooks.is_some() {
            return true;
        }
        window
            .update(cx, |_, window, _| {
                matches!(
                    HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
                    Ok(RawWindowHandle::Win32(_))
                )
            })
            .unwrap_or(false)
    })
}
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub type WindowsLayoutGlyph = (u16, f32, f32);
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub type WindowsLayoutRect = (f32, f32, f32, f32);
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub type WindowsLayoutPage = (Vec<WindowsLayoutGlyph>, Vec<WindowsLayoutRect>);
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn windows_layout_for_tests(pages: &Pages) -> Vec<WindowsLayoutPage> {
    pages
        .native_print_runs()
        .into_iter()
        .map(|runs| {
            (
                runs.iter()
                    .flat_map(|run| run.glyphs.iter().copied())
                    .collect(),
                runs.into_iter().flat_map(|run| run.rectangles).collect(),
            )
        })
        .collect()
}

struct ComApartment;
impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful initialization on this same worker thread.
        unsafe { CoUninitialize() };
    }
}
struct DrawingDc {
    dc: HDC,
    #[cfg(any(test, feature = "test-support"))]
    hooks: Option<Arc<dyn WindowsPrintHooks>>,
    fonts: WindowsFontCleanup,
}

// Called only with the live, exclusively borrowed drawing DC and the font
// selected by this draw. A failed restore must not lead to deleting a selected font.
fn restore_font(dc: HDC, previous: HGDIOBJ, font: HFONT, fonts: &mut WindowsFontCleanup) -> bool {
    // SAFETY: previous was returned by a successful SelectObject on this live dc;
    // font remains allocated throughout restoration.
    let restored = !unsafe { SelectObject(dc, previous) }.is_invalid();
    if !restored {
        // SAFETY: SYSTEM_FONT is a process-lifetime stock font. Selecting it into
        // the live dc provides a fallback that releases our font before deletion.
        let stock = unsafe { GetStockObject(SYSTEM_FONT) };
        if stock.is_invalid() || unsafe { SelectObject(dc, stock) }.is_invalid() {
            // The DC may still reference font. Retain it rather than deleting a
            // selected object; the caller aborts drawing without invalidating dc.
            return false;
        }
    }
    let deleted = fonts.delete(font);
    restored && deleted
}

impl Drop for DrawingDc {
    fn drop(&mut self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(hooks) = &self.hooks {
            // draw (including its AbortDoc guard) has returned: the borrow ends
            // here. The DC owner decides when to release the deferred fonts.
            hooks.font_cleanup(std::mem::take(&mut self.fonts));
            return;
        }
        // SAFETY: this guard exclusively owns the printer HDC. The fonts
        // field is dropped only after this DC teardown attempt and AbortDoc.
        let _deleted = unsafe { DeleteDC(self.dc) };
    }
}
struct DialogOwner(HWND);
impl Drop for DialogOwner {
    fn drop(&mut self) {
        // SAFETY: this worker exclusively owns this HWND, and the modal dialog has returned.
        unsafe {
            // Fails only if the hidden dialog owner window is already destroyed.
            DestroyWindow(self.0).ok();
        }
    }
}

struct Document<'a> {
    spool: &'a dyn Fn(WindowsSpoolOperation) -> bool,
    completed: bool,
}
impl Drop for Document<'_> {
    fn drop(&mut self) {
        if !self.completed {
            (self.spool)(WindowsSpoolOperation::AbortDoc);
        }
    }
}

pub(super) async fn submit(
    pages: Pages,
    paper: Paper,
    window: AnyWindowHandle,
    cancel: Arc<NativePrintState>,
    reply: Rc<RefCell<Option<oneshot::Receiver<PrintOutcome>>>>,
    cx: &AsyncApp,
) -> PrintOutcome {
    #[cfg(any(test, feature = "test-support"))]
    let (hooks, name) = cx.update(|cx| {
        let hooks = cx
            .is_test()
            .then(|| cx.default_global::<Printing>().windows_hooks.clone())
            .flatten();
        let name = cx.default_global::<Printing>().product_name.clone();
        (hooks, name)
    });
    #[cfg(not(any(test, feature = "test-support")))]
    let name = cx.update(|cx| cx.default_global::<Printing>().product_name.clone());
    let (send, receive) = oneshot::channel();
    *reply.borrow_mut() = Some(receive);
    if std::thread::Builder::new()
        .name("yard-print-windows".into())
        .spawn(move || {
            // SAFETY: a fresh worker initializes its own STA; its guard uninitializes on this thread.
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let apartment = if initialized {
                Some(ComApartment)
            } else {
                None
            };
            let outcome = if initialized {
                let request = WindowsDialogRequest {
                    flags: (PD_NOPAGENUMS
                        | PD_NOSELECTION
                        | PD_NOCURRENTPAGE
                        | PD_USEDEVMODECOPIESANDCOLLATE
                        | PD_RETURNDC)
                        .0,
                    paper: paper_code(paper),
                    #[cfg(any(test, feature = "test-support"))]
                    orientation: 1,
                    #[cfg(any(test, feature = "test-support"))]
                    window,
                };
                let answer = {
                    #[cfg(any(test, feature = "test-support"))]
                    if let Some(hooks) = &hooks {
                        hooks.dialog(request)
                    } else {
                        dialog(request)
                    }
                    #[cfg(not(any(test, feature = "test-support")))]
                    dialog(request)
                };
                match answer {
                    WindowsDialogAnswer::Cancel | WindowsDialogAnswer::Apply => {
                        PrintOutcome::Cancelled
                    }
                    WindowsDialogAnswer::Failed => PrintOutcome::Failed,
                    WindowsDialogAnswer::Print(dc) => {
                        let dc = HDC(dc as *mut _);
                        WindowsFontCleanup::retry_retired();
                        let mut drawing = DrawingDc {
                            dc,
                            #[cfg(any(test, feature = "test-support"))]
                            hooks: hooks.clone(),
                            fonts: WindowsFontCleanup::default(),
                        };
                        // SAFETY: the dialog HDC is owned by drawing, or borrowed from hooks
                        // for this synchronous draw; both outlive every GDI call below.
                        unsafe { draw(dc, &pages, &name, None, &cancel, &mut drawing) }
                    }
                }
            } else {
                PrintOutcome::Failed
            };
            let outcome = cancel.finish(outcome);
            drop(apartment);
            #[cfg(any(test, feature = "test-support"))]
            if let Some(hooks) = hooks {
                hooks.finished();
            }
            WindowsFontCleanup::retry_retired();
            // Fails only when the caller stopped waiting.
            send.send(outcome).ok();
        })
        .is_err()
    {
        return PrintOutcome::Failed;
    }
    poll_fn(|cx| match reply.borrow_mut().as_mut() {
        Some(receiver) => receiver
            .poll_unpin(cx)
            .map(|r| r.unwrap_or(PrintOutcome::Failed)),
        None => Poll::Ready(PrintOutcome::Cancelled),
    })
    .await
}

fn paper_code(paper: Paper) -> i16 {
    match paper {
        Paper::A4 => 9,
        Paper::Letter => 1,
    }
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn devmode(paper: i16) -> DEVMODEW {
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        dmSpecVersion: DM_SPECVERSION.0 as u16,
        dmFields: DM_PAPERSIZE | DM_ORIENTATION,
        ..Default::default()
    };
    mode.Anonymous1.Anonymous1.dmPaperSize = paper;
    mode.Anonymous1.Anonymous1.dmOrientation = 1;
    mode
}

fn dialog(request: WindowsDialogRequest) -> WindowsDialogAnswer {
    // SAFETY: STATIC is a system window class; strings are static and NUL-terminated.
    // This worker owns the invisible window, so closing the GPUI window cannot invalidate
    // the modal dialog's owner HWND. The guard destroys it on this same thread.
    let Ok(owner) = (unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }) else {
        return WindowsDialogAnswer::Failed;
    };
    let owner = DialogOwner(owner);
    // SAFETY: The movable allocation is sized for one DEVMODEW and its handle is freed after the dialog.
    let Ok(memory) = (unsafe {
        GlobalAlloc(
            GMEM_MOVEABLE | GMEM_ZEROINIT,
            std::mem::size_of::<DEVMODEW>(),
        )
    }) else {
        return WindowsDialogAnswer::Failed;
    };
    // SAFETY: memory is our live movable allocation; a null lock result is checked before writing.
    let data = unsafe { GlobalLock(memory) } as *mut DEVMODEW;
    if data.is_null() {
        // SAFETY: memory is our GlobalAlloc allocation; the failed lock acquired no pointer or lock.
        // Fails only if the allocation handle is already invalid.
        unsafe { GlobalFree(Some(memory)) }.ok();
        return WindowsDialogAnswer::Failed;
    }

    // SAFETY: GlobalLock returned a non-null aligned pointer into our DEVMODEW-sized allocation, held locked here.
    unsafe { data.write(devmode(request.paper)) };
    // SAFETY: the owned allocation was successfully locked and the pointer is no longer used.
    // Fails with NO_ERROR when the lock count drops to zero.
    unsafe { GlobalUnlock(memory) }.ok();
    let mut dialog = PRINTDLGEXW {
        lStructSize: std::mem::size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: owner.0,
        hDevMode: memory,
        Flags: PRINTDLGEX_FLAGS(request.flags),
        nMinPage: 1,
        nMaxPage: u16::MAX as u32,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    // SAFETY: the owner guard keeps its worker-owned HWND valid throughout the call; the initialized structure and global handles remain live.
    let result = unsafe { PrintDlgExW(&mut dialog) };
    // SAFETY: the dialog-returned global handle is owned here and is no longer locked or in use.
    // Fails only if the allocation handle is already invalid.
    unsafe { GlobalFree(Some(dialog.hDevMode)) }.ok();
    if !dialog.hDevNames.is_invalid() {
        // SAFETY: the dialog-returned global handle is owned here and is no longer locked or in use.
        // Fails only if the allocation handle is already invalid.
        unsafe { GlobalFree(Some(dialog.hDevNames)) }.ok();
    }
    if result.is_err() {
        if !dialog.hDC.is_invalid() {
            // SAFETY: the dialog returned an owned, unselected HDC that is not handed to draw on this path.
            let _deleted = unsafe { DeleteDC(dialog.hDC) };
        }
        return WindowsDialogAnswer::Failed;
    }
    if dialog.dwResultAction == PD_RESULT_PRINT {
        WindowsDialogAnswer::Print(dialog.hDC.0 as isize)
    } else {
        if !dialog.hDC.is_invalid() {
            // SAFETY: the dialog returned an owned, unselected HDC that is not handed to draw on this path.
            let _deleted = unsafe { DeleteDC(dialog.hDC) };
        }
        WindowsDialogAnswer::Cancel
    }
}

struct Fonts {
    handles: Vec<HANDLE>,
    #[cfg(any(test, feature = "test-support"))]
    hooks: Option<Arc<dyn WindowsPrintHooks>>,
}
impl Drop for Fonts {
    fn drop(&mut self) {
        for handle in self.handles.drain(..) {
            // SAFETY: handles contains only owned successful font registrations; none is removed twice.
            #[cfg(any(test, feature = "test-support"))]
            if unsafe { RemoveFontMemResourceEx(handle) }.as_bool()
                && let Some(hooks) = &self.hooks
            {
                hooks.font_resource(handle.0 as isize, false);
            }
            #[cfg(not(any(test, feature = "test-support")))]
            unsafe {
                RemoveFontMemResourceEx(handle);
            }
        }
    }
}

unsafe fn draw(
    dc: HDC,
    pages: &Pages,
    name: &str,
    output: Option<&std::path::Path>,
    cancel: &NativePrintState,
    drawing: &mut DrawingDc,
) -> PrintOutcome {
    #[cfg(any(test, feature = "test-support"))]
    let hooks = drawing.hooks.clone();
    let name_w = wide(name);
    let output_w = output.map(|p| {
        use std::os::windows::ffi::OsStrExt as _;
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    });
    let spool = |operation| -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(hooks) = &hooks {
            return hooks.spool(operation);
        }
        match operation {
            WindowsSpoolOperation::StartDoc(_) => {
                // SAFETY: dc is live; name_w and output_w own NUL-terminated text pointers through this synchronous call.
                (unsafe {
                    StartDocW(
                        dc,
                        &DOCINFOW {
                            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                            lpszDocName: PCWSTR(name_w.as_ptr()),
                            lpszOutput: output_w
                                .as_ref()
                                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                            ..Default::default()
                        },
                    )
                }) > 0
            }
            // SAFETY: dc remains live throughout the owned document job.
            WindowsSpoolOperation::StartPage => (unsafe { StartPage(dc) }) > 0,
            // SAFETY: dc remains live throughout the owned document job.
            WindowsSpoolOperation::EndPage => (unsafe { EndPage(dc) }) > 0,
            // SAFETY: dc remains live throughout the owned document job.
            WindowsSpoolOperation::EndDoc => (unsafe { EndDoc(dc) }) > 0,
            // SAFETY: dc remains live until the document guard has aborted or completed the job.
            WindowsSpoolOperation::AbortDoc => (unsafe { AbortDoc(dc) }) > 0,
        }
    };
    if cancel.cancelled() {
        return PrintOutcome::Cancelled;
    }
    let mut document = Document {
        spool: &spool,
        completed: false,
    };
    let runs = pages.native_print_runs();
    let mut resources = Fonts {
        handles: Vec::new(),
        #[cfg(any(test, feature = "test-support"))]
        hooks: hooks.clone(),
    };
    let mut loaded = std::collections::HashSet::new();
    for run in runs.iter().flatten() {
        if loaded.insert(run.font.as_ptr()) {
            let mut count = 0;
            // SAFETY: the owned font bytes and count pointer remain valid for the synchronous registration call.
            let handle = unsafe {
                AddFontMemResourceEx(
                    run.font.as_ptr().cast(),
                    run.font.len() as u32,
                    None,
                    &raw mut count,
                )
            };
            if handle.is_invalid() {
                return PrintOutcome::Failed;
            }
            resources.handles.push(handle);
            #[cfg(any(test, feature = "test-support"))]
            if let Some(hooks) = &hooks {
                hooks.font_resource(handle.0 as isize, true);
            }
        }
    }
    let cap = |index: GET_DEVICE_CAPS_INDEX| {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(h) = &hooks {
            return h.device_cap(index.0 as i32);
        }
        // SAFETY: dc is a live printer HDC borrowed for this draw and is deleted only after draw returns.
        unsafe { GetDeviceCaps(Some(dc), index) }
    };
    let dx = cap(LOGPIXELSX);
    let dy = cap(LOGPIXELSY);
    let ox = cap(PHYSICALOFFSETX);
    let oy = cap(PHYSICALOFFSETY);
    let x = |v: f32| (v * dx as f32 / 72.0).round() as i32 - ox;
    let y = |v: f32| (v * dy as f32 / 72.0).round() as i32 - oy;
    let result = (|| {
        if cancel.cancelled() {
            return PrintOutcome::Cancelled;
        }
        if dx <= 0 || dy <= 0 || !spool(WindowsSpoolOperation::StartDoc(name.to_owned())) {
            return PrintOutcome::Failed;
        }
        for page in runs {
            if cancel.cancelled() {
                return PrintOutcome::Cancelled;
            }
            if !spool(WindowsSpoolOperation::StartPage) {
                return PrintOutcome::Failed;
            }
            for run in page {
                if cancel.cancelled() {
                    return PrintOutcome::Cancelled;
                }
                let family = if run.code {
                    w!("Lilex")
                } else if run.bold {
                    w!("IBM Plex Sans SmBld")
                } else {
                    w!("IBM Plex Sans")
                };
                let make_font = |width| {
                    // SAFETY: family points to a static NUL-terminated UTF-16 literal; the returned HFONT is owned here.
                    unsafe {
                        CreateFontW(
                            -(11.0 * dy as f32 / 72.0).round() as i32,
                            width,
                            0,
                            0,
                            if run.bold {
                                if run.code { 700 } else { 600 }
                            } else {
                                400
                            },
                            u32::from(run.italic),
                            0,
                            0,
                            DEFAULT_CHARSET,
                            OUT_TT_ONLY_PRECIS,
                            CLIP_DEFAULT_PRECIS,
                            DEFAULT_QUALITY,
                            0,
                            family,
                        )
                    }
                };
                let mut font = make_font(0);
                if font.is_invalid() {
                    return PrintOutcome::Failed;
                }
                drawing.fonts.adopt(font);
                // SAFETY: dc is live; the selected HFONT remains allocated until the previous object is restored.
                let previous = unsafe { SelectObject(dc, font.into()) };
                if previous.is_invalid() {
                    return PrintOutcome::Failed;
                }
                if dx != dy {
                    let mut metrics = TEXTMETRICW::default();
                    // SAFETY: dc has a live selected HFONT and metrics is writable for the call.
                    let measured = unsafe { GetTextMetricsW(dc, &mut metrics) }.as_bool();

                    if !restore_font(dc, previous, font, &mut drawing.fonts) {
                        return PrintOutcome::Failed;
                    }
                    if !measured {
                        return PrintOutcome::Failed;
                    }
                    font = make_font(
                        (metrics.tmAveCharWidth as f32 * dx as f32 / dy as f32)
                            .round()
                            .max(1.0) as i32,
                    );
                    if font.is_invalid() {
                        return PrintOutcome::Failed;
                    }
                    drawing.fonts.adopt(font);
                    // SAFETY: dc is live; the selected HFONT remains allocated until the previous object is restored.
                    if unsafe { SelectObject(dc, font.into()) }.is_invalid() {
                        return PrintOutcome::Failed;
                    }
                }
                // SAFETY: dc is a live HDC borrowed exclusively for this draw.
                let aligned = unsafe { SetTextAlign(dc, TA_LEFT | TA_BASELINE) } != u32::MAX;
                // SAFETY: dc is a live HDC borrowed exclusively for this draw.
                let transparent = unsafe { SetBkMode(dc, TRANSPARENT) } != 0;
                // SAFETY: dc is a live HDC borrowed exclusively for this draw.
                let colored =
                    unsafe { SetTextColor(dc, ::windows::Win32::Foundation::COLORREF(0x1a1a1a)) }
                        != ::windows::Win32::Foundation::COLORREF(u32::MAX);
                let mut ok = aligned && transparent && colored;

                for (id, gx, gy) in run.glyphs {
                    // SAFETY: dc has the selected live HFONT; id and the single advance pointer each hold one element for this synchronous call.
                    if !unsafe {
                        ExtTextOutW(
                            dc,
                            x(gx),
                            y(gy),
                            ETO_GLYPH_INDEX,
                            None,
                            PCWSTR(&id),
                            1,
                            Some(&0),
                        )
                    }
                    .as_bool()
                    {
                        ok = false;
                        break;
                    }
                }

                if !restore_font(dc, previous, font, &mut drawing.fonts) {
                    return PrintOutcome::Failed;
                }
                if !ok {
                    return PrintOutcome::Failed;
                }
                // SAFETY: the returned brush is owned locally and deleted after the rectangle calls.
                let brush =
                    unsafe { CreateSolidBrush(::windows::Win32::Foundation::COLORREF(0x1a1a1a)) };
                if brush.is_invalid() {
                    return PrintOutcome::Failed;
                }
                for (l, t, r, b) in run.rectangles {
                    // SAFETY: dc and brush are live; the rectangle reference remains valid for the synchronous call.
                    if unsafe {
                        FillRect(
                            dc,
                            &RECT {
                                left: x(l),
                                top: y(t),
                                right: x(r),
                                bottom: y(b),
                            },
                            brush,
                        )
                    } == 0
                    {
                        ok = false;
                        break;
                    }
                }
                // SAFETY: brush is owned here; FillRect borrows it without selecting it into dc.
                let _deleted = unsafe { DeleteObject(brush.into()) };
                if !ok {
                    return PrintOutcome::Failed;
                }
            }
            if cancel.cancelled() {
                return PrintOutcome::Cancelled;
            }
            if !spool(WindowsSpoolOperation::EndPage) {
                return PrintOutcome::Failed;
            }
        }
        if cancel.cancelled() {
            return PrintOutcome::Cancelled;
        }
        if spool(WindowsSpoolOperation::EndDoc) {
            PrintOutcome::HandedOff
        } else {
            PrintOutcome::Failed
        }
    })();
    let result = cancel.finish(result);
    document.completed = matches!(result, PrintOutcome::HandedOff);
    result
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn windows_print_to_pdf_for_tests(
    pages: &Pages,
    product_name: &str,
    output: &std::path::Path,
) -> PrintResult {
    let mode = devmode(if pages.pages()[0].width_pt() > 600.0 {
        1
    } else {
        9
    });
    // SAFETY: printer strings are static UTF-16 literals and mode is initialized and lives through this call.
    let dc = unsafe {
        CreateDCW(
            w!("WINSPOOL"),
            w!("Microsoft Print to PDF"),
            PCWSTR::null(),
            Some(&mode),
        )
    };
    if dc.is_invalid() {
        return PrintResult::Unavailable;
    }
    let mut drawing = DrawingDc {
        dc,
        hooks: None,
        fonts: WindowsFontCleanup::default(),
    };
    // SAFETY: drawing keeps the printer HDC live for the complete synchronous draw.
    let result = unsafe {
        draw(
            dc,
            pages,
            product_name,
            Some(output),
            &NativePrintState::default(),
            &mut drawing,
        )
    };
    result.into()
}
