use std::sync::{Arc, Mutex};

use futures::{
    StreamExt as _,
    channel::mpsc,
    future::{Either, select},
};
use gpui::{BackgroundExecutor, Task};
use ksni::{
    Icon, OfflineReason, ToolTip, TrayMethods as _,
    menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu},
};

use super::{Event, Events, TrayError, TrayIcon, TrayMenuItemSnapshot as Item, TrayStatus};

pub(super) struct NativeTray {
    sender: Option<mpsc::UnboundedSender<Notifier>>,
    task: Option<Task<()>>,
}

struct Notifier {
    title: String,
    tooltip: String,
    icon: Icon,
    items: Vec<Item>,
    alternate_layout: bool,
    events: Events,
    watcher_online: Arc<Mutex<bool>>,
}

impl NativeTray {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn set(
        slot: &mut Option<Self>,
        product: &str,
        tooltip: &str,
        _icon: &TrayIcon,
        image: &image::DynamicImage,
        items: &[Item],
        events: Events,
        executor: &BackgroundExecutor,
    ) -> Result<(), TrayError> {
        let mut pixels = image.to_rgba8().into_raw();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        let notifier = Notifier {
            title: product.into(),
            tooltip: tooltip.into(),
            icon: Icon {
                width: image.width() as i32,
                height: image.height() as i32,
                data: pixels,
            },
            items: items.to_vec(),
            alternate_layout: false,
            events,
            watcher_online: Arc::new(Mutex::new(true)),
        };

        if let Some(sender) = slot.as_ref().and_then(|tray| tray.sender.as_ref()) {
            return sender
                .unbounded_send(notifier)
                .map_err(|_| TrayError::Failed);
        }

        let (sender, receiver) = mpsc::unbounded();
        sender
            .unbounded_send(notifier)
            .map_err(|_| TrayError::Failed)?;
        let task = executor.spawn(run(receiver));
        *slot = Some(Self {
            sender: Some(sender),
            task: Some(task),
        });
        Ok(())
    }

    pub(super) fn shutdown(mut self) -> Option<Task<()>> {
        self.sender.take();
        self.task.take()
    }
}

impl Drop for NativeTray {
    fn drop(&mut self) {
        self.sender.take();
        // Detach so remove_tray and app drop never wait; the task closes the connection on its own.
        if let Some(task) = self.task.take() {
            task.detach();
        }
    }
}

async fn run(mut rx: mpsc::UnboundedReceiver<Notifier>) {
    let mut next: Option<Notifier> = None;
    let mut handle: Option<ksni::Handle<Notifier>> = None;

    'outer: loop {
        let mut notifier = match next.take() {
            Some(notifier) => notifier,
            None => match rx.next().await {
                Some(notifier) => notifier,
                None => break,
            },
        };
        loop {
            match rx.try_recv() {
                Ok(newer) => notifier = newer,
                Err(mpsc::TryRecvError::Closed) => break 'outer,
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }

        if handle.as_ref().is_some_and(ksni::Handle::is_closed) {
            handle = None;
        }

        if let Some(current) = handle.take() {
            let events = notifier.events.clone();
            let (update_ok, closed_channel) = {
                let update = Box::pin(current.update(|tray| {
                    notifier.alternate_layout = !tray.alternate_layout;
                    notifier.watcher_online = Arc::clone(&tray.watcher_online);
                    *tray = notifier;
                }));
                match select(update, rx.next()).await {
                    Either::Left((Some(()), _)) => (true, false),
                    Either::Left((None, _)) => (false, false),
                    Either::Right((Some(newer), _)) => {
                        next = Some(newer);
                        (true, false)
                    }
                    Either::Right((None, _)) => (true, true),
                }
            };
            if closed_channel {
                current.shutdown().await;
                break 'outer;
            }
            if update_ok {
                handle = Some(current);
            } else {
                events.send_status(
                    TrayStatus::Failed,
                    Some("tray service closed".into()),
                    false,
                );
            }
            continue;
        }

        let events = notifier.events.clone();
        let online = Arc::clone(&notifier.watcher_online);
        let spawned = {
            let mut spawn = Box::pin(notifier.assume_sni_available(true).spawn());
            loop {
                match select(spawn.as_mut(), rx.next()).await {
                    Either::Left((result, _)) => break result,
                    Either::Right((Some(newer), _)) => {
                        next = Some(newer);
                    }
                    Either::Right((None, _)) => break 'outer,
                }
            }
        };
        match spawned {
            Ok(new_handle) => {
                {
                    let online = online.lock().unwrap_or_else(|e| e.into_inner());
                    if *online {
                        events.send_status(TrayStatus::Shown, None, false);
                    }
                }
                handle = Some(new_handle);
            }
            Err(error) => {
                events.send_status(TrayStatus::Failed, Some(error.to_string()), false);
            }
        }
    }

    if let Some(handle) = handle {
        handle.shutdown().await;
    }
}

impl ksni::Tray for Notifier {
    fn id(&self) -> String {
        self.title.clone()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.events.send(Event::Activate);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut menu = build_menu(&self.items, &self.events, &mut Vec::new());
        if !menu.is_empty() {
            // ksni only replaces native IDs when the tree structure changes.
            // Toggle a child on an invisible first entry so even identical
            // visible trees have different layouts.
            let hidden = || StandardItem {
                visible: false,
                enabled: false,
                ..Default::default()
            };
            let marker = if self.alternate_layout {
                SubMenu {
                    visible: false,
                    enabled: false,
                    submenu: vec![hidden().into()],
                    ..Default::default()
                }
                .into()
            } else {
                hidden().into()
            };
            menu.insert(0, marker);
        }
        menu
    }

    fn watcher_online(&self) {
        let mut online = self
            .watcher_online
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *online = true;
        self.events.send_status(TrayStatus::Shown, None, false);
    }

    fn watcher_offline(&self, reason: OfflineReason) -> bool {
        let mut online = self
            .watcher_online
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *online = false;
        let no_watcher = matches!(
            reason,
            OfflineReason::Error(ksni::Error::Watcher(_) | ksni::Error::WontShow)
        );
        self.events
            .send_status(TrayStatus::Waiting, None, no_watcher);
        true
    }
}

fn build_menu(items: &[Item], events: &Events, path: &mut Vec<usize>) -> Vec<MenuItem<Notifier>> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            path.push(index);
            let item = match item {
                Item::Separator => MenuItem::Separator,
                Item::Submenu {
                    label,
                    disabled,
                    items,
                } => SubMenu {
                    label: label.replace("_", "__"),
                    enabled: !disabled,
                    submenu: build_menu(items, events, path),
                    ..Default::default()
                }
                .into(),
                Item::Action {
                    label,
                    disabled,
                    checked,
                    ..
                } => {
                    let events = events.clone();
                    let path = path.clone();
                    let activate = Box::new(move |_: &mut Notifier| {
                        events.send(Event::Menu(path.clone(), None))
                    });
                    if *checked {
                        CheckmarkItem {
                            label: label.replace("_", "__"),
                            enabled: !disabled,
                            checked: true,
                            activate,
                            ..Default::default()
                        }
                        .into()
                    } else {
                        StandardItem {
                            label: label.replace("_", "__"),
                            enabled: !disabled,
                            activate,
                            ..Default::default()
                        }
                        .into()
                    }
                }
            };
            path.pop();
            item
        })
        .collect()
}
