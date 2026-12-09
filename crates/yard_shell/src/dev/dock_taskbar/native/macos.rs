use super::super::{
    Diagnostics, DockTaskbarFailure, DockTaskbarResult, DockTaskbarUnavailable, TaskbarProgress,
    Write,
    attention::Scope,
    dock_taskbar_adapters::macos::{
        MacAttentionAdapter, MacAttentionApi, MacAttentionRequestId, MacAttentionType,
        MacDockAdapter, MacDockTileApi, MacTileColors, resolve_tile_colors,
    },
};
use block2::RcBlock;
use gpui::{AnyWindowHandle, App, AsyncApp, Task, Window};
use objc2::{
    DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::ProtocolObject,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDidBecomeActiveNotification,
    NSBezierPath, NSColor, NSColorSpace, NSDockTile, NSRequestUserAttentionType, NSView,
    NSWorkspace,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(in crate::dev::dock_taskbar) struct System(Rc<RefCell<State>>);

struct State {
    adapter: MacDockAdapter<AppKitTile>,
    attention: MacAttentionAdapter<AppKitAttention>,
    activation: Option<ActivationObserver>,
    animation: Option<Task<()>>,
}

impl System {
    pub(in crate::dev::dock_taskbar) const NAME: &str = "macos";

    pub(in crate::dev::dock_taskbar) fn new(
        _: &str,
        _: &mut App,
        _: std::sync::Arc<Diagnostics>,
    ) -> Self {
        Self(Rc::new(RefCell::new(State {
            adapter: MacDockAdapter::new(AppKitTile::default()),
            attention: MacAttentionAdapter::new(AppKitAttention),
            activation: None,
            animation: None,
        })))
    }

    pub(in crate::dev::dock_taskbar) async fn write(
        &self,
        write: Write,
        cx: &mut AsyncApp,
    ) -> DockTaskbarResult {
        match write {
            Write::Badge(count) => self.0.borrow_mut().adapter.set_badge(count),
            Write::Progress(progress) => {
                let (reduced_motion, colors) =
                    cx.update(|cx| (yard_ui::reduced_motion(cx), native_tile_colors(cx)));
                let mut state = self.0.borrow_mut();
                state.adapter.tile_mut().colors = colors;
                let result = state.adapter.set_progress(progress, reduced_motion);
                if result != DockTaskbarResult::Submitted {
                    return result;
                }
                if progress == TaskbarProgress::Indeterminate {
                    if state.animation.is_none() {
                        state.animation = Some(self.animate(cx));
                    }
                } else {
                    state.animation.take();
                }
                result
            }
        }
    }

    pub(in crate::dev::dock_taskbar) fn stop_animation(&self) {
        self.0.borrow_mut().animation.take();
    }

    pub(in crate::dev::dock_taskbar) async fn quit(&self) -> DockTaskbarResult {
        let mut state = self.0.borrow_mut();
        state.activation.take();
        let attention = state.attention.clear();
        let tile = state.adapter.clear();
        if attention == DockTaskbarResult::Submitted {
            tile
        } else {
            attention
        }
    }

    pub(in crate::dev::dock_taskbar) fn application_is_active(&self) -> bool {
        MainThreadMarker::new()
            .is_some_and(|marker| NSApplication::sharedApplication(marker).isActive())
    }

    pub(in crate::dev::dock_taskbar) fn on_application_activated(
        &self,
        callback: impl Fn() + 'static,
    ) {
        let Some(marker) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(marker);
        let center = NSNotificationCenter::defaultCenter();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
        // SAFETY: AppKit posts this notification on its main thread. Filtering
        // by this app keeps the main-thread-only callback with its sender.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSApplicationDidBecomeActiveNotification),
                Some(app.as_ref()),
                None,
                &block,
            )
        };
        self.0.borrow_mut().activation = Some(ActivationObserver { center, token });
    }

    pub(in crate::dev::dock_taskbar) fn attention_scope(
        &self,
        _: &Window,
    ) -> Result<Scope, DockTaskbarUnavailable> {
        Ok(Scope::Application)
    }

    pub(in crate::dev::dock_taskbar) async fn attention(
        &self,
        _: AnyWindowHandle,
        _: Scope,
        on: bool,
        _: &mut AsyncApp,
    ) -> DockTaskbarResult {
        let mut state = self.0.borrow_mut();
        if on {
            state
                .attention
                .request()
                .map_or_else(|result| result, |_| DockTaskbarResult::Submitted)
        } else {
            state.attention.clear()
        }
    }

    fn animate(&self, cx: &AsyncApp) -> Task<()> {
        let state = Rc::downgrade(&self.0);
        cx.spawn(async move |cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let Some(state) = state.upgrade() else { break };
                let (reduced_motion, colors) =
                    cx.update(|cx| (yard_ui::reduced_motion(cx), native_tile_colors(cx)));
                let now = Instant::now();
                let mut state = state.borrow_mut();
                state.adapter.tile_mut().colors = colors;
                state.adapter.tick_animation(now - last, reduced_motion);
                last = now;
            }
        })
    }
}

struct ActivationObserver {
    center: Retained<NSNotificationCenter>,
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Drop for ActivationObserver {
    fn drop(&mut self) {
        // SAFETY: The retained token came from this notification center.
        unsafe { self.center.removeObserver(self.token.as_ref()) };
    }
}

struct AppKitAttention;

impl MacAttentionApi for AppKitAttention {
    fn has_dock_tile(&self) -> bool {
        AppKitTile::tile().is_some()
    }

    fn request_user_attention(
        &mut self,
        kind: MacAttentionType,
    ) -> Result<MacAttentionRequestId, DockTaskbarFailure> {
        let marker = MainThreadMarker::new().ok_or(DockTaskbarFailure::Attention)?;
        let kind = match kind {
            MacAttentionType::Informational => NSRequestUserAttentionType::InformationalRequest,
        };
        Ok(NSApplication::sharedApplication(marker).requestUserAttention(kind))
    }

    fn cancel_user_attention_request(
        &mut self,
        id: MacAttentionRequestId,
    ) -> Result<(), DockTaskbarFailure> {
        let marker = MainThreadMarker::new().ok_or(DockTaskbarFailure::Attention)?;
        NSApplication::sharedApplication(marker).cancelUserAttentionRequest(id);
        Ok(())
    }
}

#[derive(Default)]
struct AppKitTile {
    view: Option<Retained<ProgressView>>,
    previous: Option<Retained<NSView>>,
    colors: MacTileColors,
}

impl AppKitTile {
    fn tile() -> Option<Retained<NSDockTile>> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
        (app.activationPolicy() == NSApplicationActivationPolicy::Regular).then(|| app.dockTile())
    }
}

impl MacDockTileApi for AppKitTile {
    fn has_dock_tile(&self) -> bool {
        Self::tile().is_some()
    }

    fn set_badge_label(&mut self, label: Option<&str>) -> Result<(), DockTaskbarFailure> {
        let tile = Self::tile().ok_or(DockTaskbarFailure::Badge)?;
        let label = label.map(NSString::from_str);
        tile.setBadgeLabel(label.as_deref());
        Ok(())
    }

    fn install_progress_view(&mut self) -> Result<(), DockTaskbarFailure> {
        let mtm = MainThreadMarker::new().ok_or(DockTaskbarFailure::Progress)?;
        let tile = Self::tile().ok_or(DockTaskbarFailure::Progress)?;
        let view = ProgressView::new(mtm, tile.size());
        self.previous = tile.contentView(mtm);
        tile.setContentView(Some(&view));
        self.view = Some(view);
        Ok(())
    }

    fn restore_default_view(&mut self) -> Result<(), DockTaskbarFailure> {
        let tile = Self::tile().ok_or(DockTaskbarFailure::Progress)?;
        tile.setContentView(self.previous.as_deref());
        self.previous = None;
        self.view = None;
        tile.display();
        Ok(())
    }

    fn draw_progress(
        &mut self,
        progress: TaskbarProgress,
        phase: f32,
        reduced_motion: bool,
    ) -> Result<(), DockTaskbarFailure> {
        let tile = Self::tile().ok_or(DockTaskbarFailure::Progress)?;
        let view = self.view.as_ref().ok_or(DockTaskbarFailure::Progress)?;
        let segment = if reduced_motion {
            0.5
        } else {
            f64::from(phase)
        };
        view.ivars().set((progress, segment, self.colors));
        view.setNeedsDisplay(true);
        tile.display();
        Ok(())
    }
}

fn native_tile_colors(cx: &App) -> MacTileColors {
    let space = NSColorSpace::sRGBColorSpace();
    let rgba = |color: Retained<NSColor>, fallback: [u8; 4]| {
        color
            .colorUsingColorSpace(&space)
            .map_or(fallback, |color| {
                [
                    color.redComponent(),
                    color.greenComponent(),
                    color.blueComponent(),
                    color.alphaComponent(),
                ]
                .map(|component| (component.clamp(0.0, 1.0) * 255.0).round() as u8)
            })
    };
    resolve_tile_colors(
        cx,
        NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast(),
        MacTileColors {
            track: rgba(NSColor::windowBackgroundColor(), [0, 0, 0, 255]),
            accent: rgba(NSColor::controlAccentColor(), [0, 122, 255, 255]),
            warning: rgba(NSColor::systemYellowColor(), [255, 204, 0, 255]),
            error: rgba(NSColor::systemRedColor(), [255, 59, 48, 255]),
        },
    )
}

fn native_color(bytes: [u8; 4]) -> Retained<NSColor> {
    let [r, g, b, a] = bytes.map(|byte| f64::from(byte) / 255.0);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

define_class!(
    // SAFETY: The view is main-thread-only and uses NSView's designated initializer.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<(TaskbarProgress, f64, MacTileColors)>]
    struct ProgressView;

    unsafe impl NSObjectProtocol for ProgressView {}

    impl ProgressView {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _: NSRect) {
            let bounds = self.bounds();
            let app = NSApplication::sharedApplication(self.mtm());
            if let Some(icon) = app.applicationIconImage() {
                icon.drawInRect(bounds);
            }

            let (progress, phase, colors) = self.ivars().get();
            let (color, start, fraction) = match progress {
                TaskbarProgress::None => return,
                TaskbarProgress::Indeterminate => (native_color(colors.accent), phase * 0.7, 0.3),
                TaskbarProgress::Normal(value) => (native_color(colors.accent), 0.0, f64::from(value) / 100.0),
                TaskbarProgress::Paused(value) => (native_color(colors.warning), 0.0, f64::from(value) / 100.0),
                TaskbarProgress::Error(value) => (native_color(colors.error), 0.0, f64::from(value) / 100.0),
            };
            let x = bounds.size.width * 0.13;
            let y = bounds.size.height * 0.14;
            let width = bounds.size.width * 0.74;
            let height = bounds.size.height * 0.12;
            native_color(colors.track).setFill();
            fill_rounded(x, y, width, height);
            if matches!(progress, TaskbarProgress::Paused(_) | TaskbarProgress::Error(_)) {
                color.colorWithAlphaComponent(0.35).setFill();
                fill_rounded(x, y, width, height);
            }
            if fraction > 0.0 {
                color.setFill();
                fill_rounded(x + start * width, y, fraction * width, height);
            }
        }
    }
);

impl ProgressView {
    fn new(mtm: MainThreadMarker, size: NSSize) -> Retained<Self> {
        let view = Self::alloc(mtm).set_ivars(Cell::new((
            TaskbarProgress::None,
            0.0,
            MacTileColors::default(),
        )));
        // SAFETY: The allocated object has initialized ivars. NSView owns the initializer.
        unsafe { msg_send![super(view), initWithFrame: NSRect::new(NSPoint::ZERO, size)] }
    }
}

fn fill_rounded(x: f64, y: f64, width: f64, height: f64) {
    let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
    let radius = width.min(height) / 2.0;
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius).fill();
}
