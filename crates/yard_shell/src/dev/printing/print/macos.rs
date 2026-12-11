use std::{cell::Cell, ffi::c_void, ptr, sync::Arc};

use futures::{channel::oneshot, lock::Mutex};
use gpui::{AnyWindowHandle, AsyncApp, Global, Window};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::Bool, sel,
};
use objc2_app_kit::{NSModalResponseCancel, NSPrintOperation, NSView, NSWindow};
use objc2_foundation::{NSData, NSObject, ns_string};
use objc2_pdf_kit::{PDFDocument, PDFPrintScalingMode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{Completion, PrintJob, PrintOutcome};

// AppKit permits only one current NSPrintOperation on its main thread.
#[derive(Default)]
struct PrintOperations(Arc<Mutex<()>>);
impl Global for PrintOperations {}

pub(super) struct Ready(Arc<Mutex<()>>);

pub(super) async fn prepare(window: AnyWindowHandle, cx: &AsyncApp) -> Option<Ready> {
    MainThreadMarker::new()?;
    cx.update(|cx| {
        window
            .update(cx, |_, window, cx| {
                native_window(window)?;
                Some(Ready(cx.default_global::<PrintOperations>().0.clone()))
            })
            .ok()
            .flatten()
    })
}

impl Ready {
    pub(super) async fn submit(
        self,
        job: PrintJob,
        completion: Completion,
        cx: &AsyncApp,
    ) -> PrintOutcome {
        let lock = self.0.lock_owned().await;
        let Some(mtm) = MainThreadMarker::new() else {
            return PrintOutcome::Unavailable;
        };
        let Some(parent) = cx.update(|cx| {
            job.window
                .update(cx, |_, window, _| native_window(window))
                .ok()
                .flatten()
        }) else {
            return PrintOutcome::NoWindow;
        };
        if NSPrintOperation::currentOperation(mtm).is_some() {
            return PrintOutcome::Failed;
        }
        let data = NSData::from_vec(job.pdf);
        // SAFETY: PDFKit receives owned NSData and is called on the AppKit thread.
        let Some(document) = (unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) })
        else {
            return PrintOutcome::Failed;
        };
        // SAFETY: PDFKit receives a live document, a valid scaling mode and the
        // main-thread marker. None selects the default print info.
        let Some(operation) = (unsafe {
            document.printOperationForPrintInfo_scalingMode_autoRotate(
                None,
                PDFPrintScalingMode::PageScaleDownToFit,
                true,
                mtm,
            )
        }) else {
            return PrintOutcome::Failed;
        };
        operation.setJobTitle(Some(ns_string!("Document")));
        operation.setShowsPrintPanel(true);
        operation.setCanSpawnSeparateThread(false);

        let (send, receive) = oneshot::channel();
        let allocated = PrintDelegate::alloc(mtm).set_ivars(DelegateState {
            completion,
            send: Cell::new(Some(send)),
        });
        // SAFETY: All ivars are initialized and NSObject supplies init.
        let delegate: Retained<PrintDelegate> = unsafe { msg_send![super(allocated), init] };
        let previous_sheets = parent.sheets().to_vec();
        // SAFETY: The selector has AppKit's print completion signature and the
        // delegate stays alive through completion. No context pointer is needed.
        unsafe {
            operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
                &parent,
                Some(&delegate),
                Some(sel!(yardPrintDidRun:success:contextInfo:)),
                ptr::null_mut(),
            );
        }
        let mut sheet = PrintSheet {
            window: parent
                .sheets()
                .iter()
                .find(|sheet| !previous_sheets.contains(sheet)),
            parent,
        };
        let (send, completed) = oneshot::channel();
        // The app stops waiting on close, but AppKit can still call its delegate.
        cx.spawn(async move |_| {
            let outcome = receive.await.unwrap_or(PrintOutcome::Incomplete);
            drop((delegate, operation, document, data, lock));
            let _ = send.send(outcome);
        })
        .detach();
        let outcome = completed.await.unwrap_or(PrintOutcome::Incomplete);
        sheet.window = None;
        outcome
    }
}

fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: GPUI lends the pointer to a live NSView on the AppKit thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

struct PrintSheet {
    window: Option<Retained<NSWindow>>,
    parent: Retained<NSWindow>,
}

impl Drop for PrintSheet {
    fn drop(&mut self) {
        if let Some(sheet) = &self.window
            && self.parent.sheets().iter().any(|current| current == *sheet)
        {
            self.parent
                .endSheet_returnCode(sheet, NSModalResponseCancel);
        }
    }
}

struct DelegateState {
    completion: Completion,
    send: Cell<Option<oneshot::Sender<PrintOutcome>>>,
}

define_class!(
    // SAFETY: This subclass is main-thread-only and uses NSObject's initializer.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateState]
    struct PrintDelegate;

    impl PrintDelegate {
        #[unsafe(method(yardPrintDidRun:success:contextInfo:))]
        fn did_run(&self, _operation: &NSPrintOperation, success: Bool, _: *mut c_void) {
            if let Some(send) = self.ivars().send.take() {
                let outcome = if success.as_bool() {
                    PrintOutcome::HandedOff
                } else {
                    // AppKit uses the same flag for cancellation and failure.
                    PrintOutcome::Incomplete
                };
                self.ivars().completion.record(outcome.into());
                let _ = send.send(outcome);
            }
        }
    }
);
