use super::{Diagnostics, DockTaskbarResult, DockTaskbarUnavailable, Write, attention::Scope};
use DockTaskbarResult::Submitted;
use gpui::{AnyWindowHandle, App, AsyncApp, Window};
use std::fmt;
#[cfg(any(test, feature = "test-support"))]
use std::{cell::RefCell, rc::Rc};

#[cfg(any(test, feature = "test-support"))]
mod memory;
#[cfg(any(test, feature = "test-support"))]
pub use memory::{DockTaskbarNativeDetails, DockTaskbarOp};

#[cfg(target_os = "linux")]
#[path = "native/linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "native/macos.rs"]
mod platform;
#[cfg(windows)]
use super::dock_taskbar_adapters::windows::native as platform;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::{
        AnyWindowHandle, App, AsyncApp, Diagnostics, DockTaskbarResult, DockTaskbarUnavailable,
        Scope, Submitted, Window, Write,
    };
    use DockTaskbarResult::Unavailable;

    #[derive(Clone)]
    pub(super) struct System;

    impl System {
        pub(super) const NAME: &str = "unsupported";

        pub(super) fn new(_: &str, _: &mut App, _: std::sync::Arc<Diagnostics>) -> Self {
            Self
        }

        pub(super) async fn write(&self, _: Write, _: &mut AsyncApp) -> DockTaskbarResult {
            Unavailable(DockTaskbarUnavailable::NoSurface)
        }

        pub(super) async fn quit(&self) -> DockTaskbarResult {
            Submitted
        }

        pub(super) fn attention_scope(&self, _: &Window) -> Result<Scope, DockTaskbarUnavailable> {
            Err(DockTaskbarUnavailable::NoSurface)
        }

        pub(super) async fn attention(
            &self,
            _: AnyWindowHandle,
            _: Scope,
            _: bool,
            _: &mut AsyncApp,
        ) -> DockTaskbarResult {
            Unavailable(DockTaskbarUnavailable::NoSurface)
        }
    }
}

#[derive(Clone)]
pub struct DockTaskbarBackend(Backend);

#[derive(Clone)]
enum Backend {
    System(String),
    #[cfg(any(test, feature = "test-support"))]
    Memory(Rc<RefCell<memory::Memory>>),
}

impl fmt::Debug for DockTaskbarBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DockTaskbarBackend")
            .field(&self.code())
            .finish()
    }
}

impl DockTaskbarBackend {
    pub fn system(identifier: &str) -> Self {
        Self(Backend::System(identifier.to_owned()))
    }

    pub(super) fn code(&self) -> &'static str {
        match self.0 {
            Backend::System(_) => platform::System::NAME,
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(_) => "memory",
        }
    }

    pub(super) fn connect(&self, cx: &mut App, diagnostics: std::sync::Arc<Diagnostics>) -> Native {
        match &self.0 {
            Backend::System(identifier) => {
                Native::System(platform::System::new(identifier, cx, diagnostics))
            }
            #[cfg(any(test, feature = "test-support"))]
            Backend::Memory(state) => Native::Memory(state.clone()),
        }
    }
}

#[derive(Clone)]
pub(super) enum Native {
    #[cfg(any(test, feature = "test-support"))]
    Memory(Rc<RefCell<memory::Memory>>),
    System(platform::System),
}

impl Native {
    pub(super) fn drains_writes_on_quit(&self) -> bool {
        cfg!(target_os = "linux") && matches!(self, Self::System(_))
    }

    pub(super) fn start_quit(&self, _span: &tracing::Span) {
        match self {
            #[cfg(target_os = "linux")]
            Self::System(system) => system.start_quit(),
            #[cfg(target_os = "macos")]
            Self::System(system) => system.stop_animation(),
            #[cfg(windows)]
            Self::System(system) => system.start_quit(_span.clone()),
            #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
            Self::System(_) => {}
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(_) => {}
        }
    }

    pub(super) async fn write(&self, write: Write, cx: &mut AsyncApp) -> DockTaskbarResult {
        match self {
            Self::System(system) => system.write(write, cx).await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(state) => state.borrow_mut().write(write),
        }
    }

    pub(super) async fn wait_for_memory_delay(&self, _executor: gpui::BackgroundExecutor) {
        #[cfg(any(test, feature = "test-support"))]
        if let Self::Memory(state) = self {
            memory::Memory::wait_for_delay(state, _executor).await;
        }
    }

    pub(super) fn has_native_application_activation(&self) -> bool {
        cfg!(target_os = "macos") && matches!(self, Self::System(_))
    }

    pub(super) fn may_need_attention_cleanup(&self, scope: Scope) -> bool {
        cfg!(target_os = "linux") && matches!(self, Self::System(_)) && scope == Scope::Application
    }

    pub(super) fn end_attention(&self, _scope: Scope) {
        #[cfg(target_os = "linux")]
        match self {
            Self::System(system) if _scope == Scope::Application => system.end_urgency(),
            _ => {}
        }
    }

    pub(super) fn attention_scope(&self, window: &Window) -> Result<Scope, DockTaskbarUnavailable> {
        match self {
            Self::System(system) => system.attention_scope(window),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(state) => Ok(state.borrow().attention_scope()),
        }
    }

    pub(super) fn attention_is_active(&self, scope: Scope, window: &Window, _cx: &App) -> bool {
        if scope == Scope::Window {
            return window.is_window_active();
        }
        match self {
            #[cfg(target_os = "macos")]
            Self::System(system) => system.application_is_active(),
            #[cfg(not(target_os = "macos"))]
            #[allow(
                clippy::disallowed_methods,
                reason = "application-scope attention checks whether any window is active"
            )]
            Self::System(_) => _cx.active_window().is_some(),
            #[cfg(any(test, feature = "test-support"))]
            #[allow(
                clippy::disallowed_methods,
                reason = "application-scope attention checks whether any window is active"
            )]
            Self::Memory(_) => _cx.active_window().is_some(),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn on_application_activated(&self, callback: impl Fn() + 'static) {
        match self {
            Self::System(system) => system.on_application_activated(callback),
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(_) => {}
        }
    }

    pub(super) async fn attention(
        &self,
        window: AnyWindowHandle,
        scope: Scope,
        on: bool,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        match self {
            Self::System(system) => system.attention(window, scope, on, cx).await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(state) => state.borrow_mut().attention(on),
        }
    }

    pub(super) fn stop_window_attention_for_quit(
        &self,
        _window: AnyWindowHandle,
        _scope: Scope,
        _cx: &mut App,
    ) -> DockTaskbarResult {
        #[cfg(target_os = "linux")]
        match self {
            Self::System(system) if _scope == Scope::Window => {
                return system.clear_x11_attention(_window, _cx);
            }
            _ => {}
        }
        Submitted
    }

    pub(super) async fn quit(&self) -> DockTaskbarResult {
        match self {
            Self::System(system) => system.quit().await,
            #[cfg(any(test, feature = "test-support"))]
            Self::Memory(state) => state.borrow_mut().quit(),
        }
    }
}
