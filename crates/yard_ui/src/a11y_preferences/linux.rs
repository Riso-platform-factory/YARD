use ashpd::{
    desktop::settings::{APPEARANCE_NAMESPACE, CONTRAST_KEY, REDUCED_MOTION_KEY, Settings},
    zbus::{self, DBusError, export::futures_core::Stream, zvariant},
};
use gpui::App;
use std::{
    future::poll_fn,
    pin::{Pin, pin},
    task::Poll,
};
use tracing::Instrument;

use super::{A11yPreferences, Provider, publish, warn};

const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS_INTERFACE: &str = "org.freedesktop.portal.Settings";

pub(super) fn start(cx: &mut App) {
    let task = cx.spawn(async move |cx| {
        let result = async {
            let connection = zbus::Connection::session().await?;
            // Subscribe directly on the bus before opening Settings, so an absent or
            // outdated portal can be discovered when its owner is replaced.
            let proxy =
                zbus::Proxy::new(&connection, PORTAL_NAME, PORTAL_PATH, SETTINGS_INTERFACE).await?;
            let mut owners = pin!(proxy.receive_owner_changed().await?);
            let mut changes = pin!(
                proxy
                    .receive_signal_with_args("SettingChanged", &[(0, APPEARANCE_NAMESPACE)],)
                    .await?
            );

            let mut settings = None;
            follow(
                async || next_change(owners.as_mut(), changes.as_mut(), is_preference_change).await,
                async || {
                    if settings.is_none() {
                        match Settings::with_connection(connection.clone()).await {
                            Ok(portal) => settings = Some(portal),
                            Err(error) => {
                                cx.update(|cx| {
                                    warn(cx, format!("opening desktop settings portal: {error}"))
                                });
                                return A11yPreferences::default();
                            }
                        }
                    }
                    let settings = settings.as_ref().expect("desktop settings initialized");
                    read_preferences(
                        async |key| settings.read(APPEARANCE_NAMESPACE, key).await,
                        |cause| cx.update(|cx| warn(cx, cause)),
                    )
                    .await
                },
                |snapshot| cx.update(|cx| publish(cx, snapshot)),
            )
            .await;
            Ok::<_, zbus::Error>(())
        }
        .await;

        let _group = preferences_span().entered();
        let cause = match result {
            Ok(()) => "desktop settings watch ended".into(),
            Err(error) => format!("subscribing to desktop settings: {error}"),
        };
        cx.update(|cx| {
            warn(cx, cause);
            publish(cx, A11yPreferences::default());
        });
    });
    cx.global_mut::<Provider>()._watch = Some(task);
}

fn preferences_span() -> tracing::Span {
    tracing::info_span!("a11y-preferences", source = "portal")
}

fn is_preference_change(message: &zbus::Message) -> bool {
    matches!(
        message
            .body()
            .deserialize::<(&str, &str, zvariant::Value<'_>)>(),
        Ok((APPEARANCE_NAMESPACE, CONTRAST_KEY | REDUCED_MOTION_KEY, _))
    )
}

enum Change {
    Owner(bool),
    Preference,
}

async fn next_change<Owner, Setting>(
    mut owners: Pin<&mut impl Stream<Item = Option<Owner>>>,
    mut changes: Pin<&mut impl Stream<Item = Setting>>,
    relevant: impl Fn(&Setting) -> bool,
) -> Option<Change> {
    poll_fn(|cx| {
        if let Poll::Ready(owner) = owners.as_mut().poll_next(cx) {
            return Poll::Ready(owner.map(|owner| Change::Owner(owner.is_some())));
        }
        loop {
            match changes.as_mut().poll_next(cx) {
                Poll::Ready(Some(setting)) if relevant(&setting) => {
                    return Poll::Ready(Some(Change::Preference));
                }
                Poll::Ready(Some(_)) => continue,
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    })
    .await
}

async fn follow(
    mut next: impl AsyncFnMut() -> Option<Change>,
    mut sample: impl AsyncFnMut() -> A11yPreferences,
    mut publish: impl FnMut(A11yPreferences),
) {
    // The startup read also lets D-Bus activate a portal that is installed but stopped.
    let mut owner = true;
    let mut change = Change::Owner(true);
    loop {
        async {
            if let Change::Owner(present) = change {
                owner = present;
            } else if !owner {
                return;
            }
            publish(if owner {
                sample().await
            } else {
                A11yPreferences::default()
            });
        }
        .instrument(preferences_span())
        .await;
        let Some(next) = next().await else { return };
        change = next;
    }
}

async fn read_preferences(
    mut read: impl AsyncFnMut(&'static str) -> Result<u32, ashpd::Error>,
    mut warn: impl FnMut(String),
) -> A11yPreferences {
    let mut snapshot = A11yPreferences::default();
    for (key, detected) in [
        (CONTRAST_KEY, &mut snapshot.high_contrast),
        (REDUCED_MOTION_KEY, &mut snapshot.reduce_motion),
    ] {
        match read(key).await {
            Ok(value) => *detected = decode_portal_contrast(value),
            Err(ashpd::Error::Portal(ashpd::PortalError::NotFound(_))) => {}
            Err(error) if shared_failure(&error) => {
                warn(format!("reading desktop settings portal: {error}"));
                return A11yPreferences::default();
            }
            Err(error) => warn(format!("reading desktop setting {key}: {error}")),
        }
    }
    snapshot
}

fn shared_failure(error: &ashpd::Error) -> bool {
    let error = match error {
        ashpd::Error::IO(_) => return true,
        ashpd::Error::Zbus(error) | ashpd::Error::Portal(ashpd::PortalError::ZBus(error)) => error,
        _ => return false,
    };
    let name = match error {
        zbus::Error::InputOutput(_) | zbus::Error::Connection(..) => return true,
        zbus::Error::MethodError(name, _, _) => name.as_str(),
        zbus::Error::FDO(error) => return is_service_error(error.name().as_str()),
        _ => return false,
    };
    is_service_error(name)
}

fn is_service_error(name: &str) -> bool {
    matches!(
        name.strip_prefix("org.freedesktop.DBus.Error."),
        Some(
            "ServiceUnknown"
                | "NameHasNoOwner"
                | "Disconnected"
                | "IOError"
                | "NoReply"
                | "NoServer"
                | "Timeout"
                | "TimedOut"
                | "UnknownInterface"
                | "UnknownMethod"
                | "UnknownObject"
        )
    )
}

fn decode_portal_contrast(raw: u32) -> Option<bool> {
    match raw {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
