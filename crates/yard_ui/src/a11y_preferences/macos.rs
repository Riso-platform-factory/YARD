use gpui::App;
use objc2::{AnyThread, DefinedClass, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol};

use super::{A11yPreferences, Provider, publish, signal::Signal, warn};

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Signal]
    struct Observer;

    impl Observer {
        #[unsafe(method(yardAccessibilityChanged:))]
        fn changed(&self, _: &NSNotification) {
            self.ivars().notify();
        }
    }
);

struct Subscription {
    center: Retained<NSNotificationCenter>,
    observer: Retained<Observer>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        // SAFETY: this is the observer registered with this center in start.
        unsafe { self.center.removeObserver(&self.observer) };
    }
}

pub(super) fn start(cx: &mut App) {
    let workspace = NSWorkspace::sharedWorkspace();
    let center = workspace.notificationCenter();
    let signal = Signal::default();
    let observer = Observer::alloc().set_ivars(signal.clone());
    // SAFETY: initializes the NSObject superclass and registers a selector
    // implemented by Observer with a notification argument.
    let observer: Retained<Observer> = unsafe { msg_send![super(observer), init] };
    // SAFETY: the observer is retained until the registration is removed.
    unsafe {
        center.addObserver_selector_name_object(
            &observer,
            sel!(yardAccessibilityChanged:),
            Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
            None,
        );
    }
    let subscription = Subscription { center, observer };
    read(cx, &workspace);
    let task = cx.spawn(async move |cx| {
        let _subscription = subscription;
        loop {
            signal.next().await;
            cx.update(|cx| read(cx, &workspace));
        }
    });
    cx.global_mut::<Provider>()._watch = Some(task);
}

fn read(cx: &mut App, workspace: &NSWorkspace) {
    let _group = tracing::info_span!("a11y-preferences", source = "macos").entered();
    let high_contrast =
        if workspace.respondsToSelector(sel!(accessibilityDisplayShouldIncreaseContrast)) {
            Some(workspace.accessibilityDisplayShouldIncreaseContrast())
        } else {
            warn(
                cx,
                "NSWorkspace increase contrast selector is unavailable".into(),
            );
            None
        };
    let reduce_motion =
        if workspace.respondsToSelector(sel!(accessibilityDisplayShouldReduceMotion)) {
            Some(workspace.accessibilityDisplayShouldReduceMotion())
        } else {
            warn(
                cx,
                "NSWorkspace reduce motion selector is unavailable".into(),
            );
            None
        };
    publish(
        cx,
        A11yPreferences {
            high_contrast,
            reduce_motion,
            text_scale: None,
        },
    );
}
