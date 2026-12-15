# Notifications

An extension can post a system notification, with buttons, and learn which one the user chose.

```rust
use gpui::{App, SystemNotification};
use yard_shell::Extension;

fn post(ext: &Extension, cx: &mut App) {
    ext.show_notification(
        SystemNotification {
            tag: "export".into(),
            title: "Notes".into(),
            body: "Export complete".into(),
            actions: vec![],
        },
        cx,
    );
}
```

- **Tags** are the extension's own: a new notification with the same tag replaces the old one, and `dismiss_notification(tag, cx)` removes it (where the system can; see below).
- `on_notification_response(cx, |response, cx| …)` registers the extension's one handler: it receives the tag and the chosen button's id, or no id when the notification itself was clicked.
- Posting is fire and forget: YARD does not know whether the system showed it.

## Systems

- **macOS:** needs a bundled application with its identifier, outside temporary folders; the system asks the user for permission the first time.
- **Windows:** uses the product's AppUserModelID; replace and dismiss work.
- **Linux:** the desktop's notification service; replacing by tag and dismissing do not work with the current GPUI.

There is no scheduling, sound, image, or badge (for a badge, see the roadmap's `dock-taskbar`).

## Logging

`notification{extension, kind}`, `notification-handler-register{extension}`, and `notification-response{extension, action}`. YARD logs neither the title nor the tag, so they may hold a document's or a person's name; the body and the button labels are not logged either ([log-privacy](../development/log-privacy.md)). The contract is [`os-notifications.md`](../development/os-notifications.md).
