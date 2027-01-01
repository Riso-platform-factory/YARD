use std::{cell::Cell, ffi::c_void, ptr, rc::Rc, sync::Arc};

use block2::RcBlock;
use futures::{channel::oneshot, lock::Mutex};
use gpui::{AnyWindowHandle, AsyncApp, Global, Window};
use objc2::{
    AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::Bool, sel,
};
use objc2_app_kit::{
    NSModalResponseCancel, NSPrintInfo, NSPrintOperation, NSPrintPanel, NSPrintPanelResult, NSView,
    NSWindow,
};
use objc2_foundation::{NSCopying as _, NSData, NSObject, NSObjectProtocol as _, ns_string};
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
        let Some(print) = PreparedPrint::new(&document, mtm) else {
            return PrintOutcome::Failed;
        };

        let sheets = Rc::new(PrintSheets {
            parent,
            window: Cell::default(),
            cancelled: Cell::default(),
        });
        let _cancel = CancelSheet(sheets.clone());
        let (send, completed) = oneshot::channel();
        // AppKit can still call the delegate after the app settles on close.
        cx.spawn(async move |_| {
            let outcome = print.run(&sheets, completion.clone(), mtm).await;
            completion.record(outcome.into());
            drop((print, document, data, lock));
            // Fails only when the caller stopped waiting.
            send.send(outcome).ok();
        })
        .detach();
        completed.await.unwrap_or(PrintOutcome::Incomplete)
    }
}

struct PreparedPrint {
    operation: Retained<NSPrintOperation>,
    print_info: Retained<NSPrintInfo>,
    panel: Retained<NSPrintPanel>,
}

impl PreparedPrint {
    async fn run(
        &self,
        sheets: &PrintSheets,
        completion: Completion,
        mtm: MainThreadMarker,
    ) -> PrintOutcome {
        let Self {
            operation,
            print_info,
            panel,
        } = self;
        if sheets.cancelled.get() {
            return PrintOutcome::Cancelled;
        }
        if NSPrintOperation::currentOperation(mtm).is_some() {
            return PrintOutcome::Failed;
        }
        let (panel_send, panel_result) = oneshot::channel();
        let (job_send, job_result) = oneshot::channel();
        let allocated = PrintDelegate::alloc(mtm).set_ivars(DelegateState {
            completion,
            panel_send: Cell::new(Some(panel_send)),
            job_send: Cell::new(Some(job_send)),
        });
        // SAFETY: All ivars are initialized and NSObject supplies init.
        let delegate: Retained<PrintDelegate> = unsafe { msg_send![super(allocated), init] };

        // Make the PDF view available to the panel's preview and page-range controls.
        NSPrintOperation::setCurrentOperation(Some(operation), mtm);
        let preview = PreviewOperation(operation, mtm);
        sheets.show(|parent| {
            if panel.respondsToSelector(sel!(beginSheetUsingPrintInfo:onWindow:completionHandler:))
            {
                let delegate = delegate.clone();
                let handler = RcBlock::new(move |result| delegate.panel_finished(result));
                panel.beginSheetUsingPrintInfo_onWindow_completionHandler(
                    print_info,
                    parent,
                    Some(&handler),
                );
            } else {
                // The block-based API is available from macOS 14.
                // SAFETY: The selector has AppKit's panel signature and the delegate
                // stays alive through the callback.
                #[allow(deprecated)]
                unsafe {
                    panel
                        .beginSheetWithPrintInfo_modalForWindow_delegate_didEndSelector_contextInfo(
                            print_info,
                            parent,
                            Some(&delegate),
                            Some(sel!(yardPrintPanelDidEnd:returnCode:contextInfo:)),
                            ptr::null_mut(),
                        );
                }
            }
        });
        let approval = panel_result.await.unwrap_or(Err(PrintOutcome::Incomplete));
        sheets.window.take();
        drop(preview);
        if let Err(outcome) = approval {
            return outcome;
        }
        if sheets.cancelled.get() {
            return PrintOutcome::Cancelled;
        }
        if NSPrintOperation::currentOperation(mtm).is_some() {
            return PrintOutcome::Failed;
        }

        // The sheet writes the selected destination and settings to the operation's
        // print info. Run it with those settings and AppKit's usual progress panel.
        operation.setShowsPrintPanel(false);
        sheets.show(|parent| {
            // SAFETY: The selector has AppKit's print signature and the delegate
            // stays alive through the callback.
            unsafe {
                operation.runOperationModalForWindow_delegate_didRunSelector_contextInfo(
                    parent,
                    Some(&delegate),
                    Some(sel!(yardPrintDidRun:success:contextInfo:)),
                    ptr::null_mut(),
                );
            }
        });
        let outcome = job_result.await.unwrap_or(PrintOutcome::Incomplete);
        sheets.window.take();
        outcome
    }

    fn new(document: &PDFDocument, mtm: MainThreadMarker) -> Option<Self> {
        // PDFKit can leave the operation's print info nil if none is supplied.
        let print_info = job_print_info();
        // SAFETY: PDFKit receives live objects and a valid scaling mode on the main thread.
        let operation = unsafe {
            document.printOperationForPrintInfo_scalingMode_autoRotate(
                Some(&print_info),
                PDFPrintScalingMode::PageScaleDownToFit,
                true,
                mtm,
            )
        }?;
        operation.view()?;
        operation.setJobTitle(Some(ns_string!("Document")));
        operation.setCanSpawnSeparateThread(false);

        // SAFETY: These AppKit getters are called on live objects. Use nullable
        // return types so a missing print info, session or panel fails before AppKit
        // starts the sheet. A session without a selected printer is valid.
        unsafe {
            let operation_info: Option<Retained<NSPrintInfo>> = msg_send![&operation, printInfo];
            let operation_info = operation_info?;
            let session: *mut c_void = msg_send![&operation_info, PMPrintSession];
            ptr::NonNull::new(session)?;
            let panel: Option<Retained<NSPrintPanel>> = msg_send![&operation, printPanel];
            Some(Self {
                operation,
                print_info: operation_info,
                panel: panel?,
            })
        }
    }
}

struct PreviewOperation<'a>(&'a NSPrintOperation, MainThreadMarker);

impl Drop for PreviewOperation<'_> {
    fn drop(&mut self) {
        if NSPrintOperation::currentOperation(self.1)
            .is_some_and(|current| ptr::eq(&*current, self.0))
        {
            NSPrintOperation::setCurrentOperation(None, self.1);
        }
    }
}

fn job_print_info() -> Retained<NSPrintInfo> {
    NSPrintInfo::sharedPrintInfo().copy()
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

struct PrintSheets {
    parent: Retained<NSWindow>,
    window: Cell<Option<Retained<NSWindow>>>,
    cancelled: Cell<bool>,
}

impl PrintSheets {
    fn show(&self, present: impl FnOnce(&NSWindow)) {
        let previous = self.parent.sheets().to_vec();
        present(&self.parent);
        self.window.set(
            self.parent
                .sheets()
                .iter()
                .find(|sheet| !previous.contains(sheet)),
        );
        // Presenting a sheet can reenter the app and close the parent.
        if self.cancelled.get() {
            self.dismiss();
        }
    }

    fn dismiss(&self) {
        if let Some(sheet) = self.window.take()
            && self.parent.sheets().iter().any(|current| current == sheet)
        {
            self.parent
                .endSheet_returnCode(&sheet, NSModalResponseCancel);
        }
    }
}

struct CancelSheet(Rc<PrintSheets>);

impl Drop for CancelSheet {
    fn drop(&mut self) {
        self.0.cancelled.set(true);
        self.0.dismiss();
    }
}

struct DelegateState {
    completion: Completion,
    panel_send: Cell<Option<oneshot::Sender<Result<(), PrintOutcome>>>>,
    job_send: Cell<Option<oneshot::Sender<PrintOutcome>>>,
}

define_class!(
    // SAFETY: This subclass is main-thread-only and uses NSObject's initializer.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateState]
    struct PrintDelegate;

    impl PrintDelegate {
        #[unsafe(method(yardPrintPanelDidEnd:returnCode:contextInfo:))]
        fn panel_did_end(&self, _panel: &NSPrintPanel, response: isize, _: *mut c_void) {
            self.panel_finished(NSPrintPanelResult(response));
        }

        #[unsafe(method(yardPrintDidRun:success:contextInfo:))]
        fn did_run(&self, _operation: &NSPrintOperation, success: Bool, _: *mut c_void) {
            if let Some(send) = self.ivars().job_send.take() {
                let outcome = if success.as_bool() {
                    PrintOutcome::HandedOff
                } else {
                    // AppKit combines progress-panel cancellation and job failure.
                    PrintOutcome::Incomplete
                };
                self.ivars().completion.record(outcome.into());
                // Fails only when the caller stopped waiting.
            send.send(outcome).ok();
            }
        }
    }
);

impl PrintDelegate {
    fn panel_finished(&self, response: NSPrintPanelResult) {
        if let Some(send) = self.ivars().panel_send.take() {
            let result = panel_outcome(response);
            if let Err(outcome) = result {
                self.ivars().completion.record(outcome.into());
            }
            // Fails only when the caller stopped waiting.
            send.send(result).ok();
        }
    }
}

fn panel_outcome(response: NSPrintPanelResult) -> Result<(), PrintOutcome> {
    match response {
        NSPrintPanelResult::Printed => Ok(()),
        NSPrintPanelResult::Cancelled => Err(PrintOutcome::Cancelled),
        _ => Err(PrintOutcome::Incomplete),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_response_distinguishes_cancel_from_approval_and_unknown() {
        assert_eq!(
            panel_outcome(NSPrintPanelResult::Cancelled),
            Err(PrintOutcome::Cancelled)
        );
        assert_eq!(panel_outcome(NSPrintPanelResult::Printed), Ok(()));
        assert_eq!(
            panel_outcome(NSPrintPanelResult(-1)),
            Err(PrintOutcome::Incomplete)
        );
    }

    #[test]
    fn job_print_info_copies_appkit_defaults() {
        let original = NSPrintInfo::sharedPrintInfo();
        let shared = original.copy();
        let shared_margin = original.topMargin() + 10.0;
        shared.setTopMargin(shared_margin);
        NSPrintInfo::setSharedPrintInfo(&shared);
        let job = job_print_info();
        NSPrintInfo::setSharedPrintInfo(&original);

        assert_ne!(Retained::as_ptr(&shared), Retained::as_ptr(&job));
        assert_eq!(job.topMargin(), shared_margin);
        job.setTopMargin(shared_margin + 1.0);
        assert_eq!(shared.topMargin(), shared_margin);
    }
}
