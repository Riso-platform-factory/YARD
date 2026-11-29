use super::*;
use std::{
    collections::VecDeque,
    task::{Context, Waker},
};

fn ready<F: Future>(future: F) -> F::Output {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("scripted portal work should finish synchronously"),
    }
}

#[test]
fn portal_contrast_values() {
    assert_eq!(decode_portal_contrast(1), Some(true));
    assert_eq!(decode_portal_contrast(0), Some(false));
    assert_eq!(decode_portal_contrast(2), None);
    assert_eq!(decode_portal_contrast(u32::MAX), None);
}

#[test]
fn shared_failures_warn_once_and_clear_all_preferences() {
    for failing_key in [CONTRAST_KEY, REDUCED_MOTION_KEY] {
        let mut reads = Vec::new();
        let mut warnings = Vec::new();
        let snapshot = ready(read_preferences(
            async |key| {
                reads.push(key);
                if key == failing_key {
                    let call = zbus::Message::method_call(PORTAL_PATH, "Read")
                        .unwrap()
                        .build(&(APPEARANCE_NAMESPACE, key))
                        .unwrap();
                    let reply = zbus::fdo::Error::ServiceUnknown("portal absent".into())
                        .create_reply(&call.header())
                        .unwrap();
                    Err(ashpd::PortalError::from(zbus::Error::from(reply)).into())
                } else {
                    Ok(1)
                }
            },
            |cause| warnings.push(cause),
        ));
        assert_eq!(snapshot, A11yPreferences::default());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("portal absent"));
        assert_eq!(reads.last(), Some(&failing_key));
    }
}

#[test]
fn independent_failures_warn_for_each_key() {
    let mut warnings = Vec::new();
    let snapshot = ready(read_preferences(
        async |_| Err(ashpd::PortalError::Failed("key could not be read".into()).into()),
        |cause| warnings.push(cause),
    ));
    assert_eq!(snapshot, A11yPreferences::default());
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains(CONTRAST_KEY));
    assert!(warnings[1].contains(REDUCED_MOTION_KEY));
}

struct FakeStream<T>(VecDeque<Poll<Option<T>>>);

impl<T: Unpin> Stream for FakeStream<T> {
    type Item = T;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<T>> {
        self.0.pop_front().unwrap_or(Poll::Ready(None))
    }
}

#[test]
fn owner_loss_clears_preferences_and_return_resamples() {
    let mut owners = pin!(FakeStream(VecDeque::from([
        Poll::Ready(Some(None)),
        Poll::Pending,
        Poll::Ready(Some(Some(()))),
        Poll::Pending,
    ])));
    let setting_changed = || {
        zbus::Message::signal(PORTAL_PATH, SETTINGS_INTERFACE, "SettingChanged")
            .unwrap()
            .build(&(
                APPEARANCE_NAMESPACE,
                CONTRAST_KEY,
                zvariant::Value::from(1u32),
            ))
            .unwrap()
    };
    let mut changes = pin!(FakeStream(VecDeque::from([
        Poll::Ready(Some(setting_changed())),
        Poll::Ready(Some(setting_changed())),
    ])));
    let initial = A11yPreferences {
        high_contrast: Some(true),
        ..Default::default()
    };
    let recovered = A11yPreferences {
        high_contrast: Some(false),
        ..Default::default()
    };
    let updated = A11yPreferences {
        reduce_motion: Some(true),
        ..recovered
    };
    let mut reads = VecDeque::from([initial, recovered, updated]);
    let mut snapshots = Vec::new();
    ready(follow(
        async || next_change(owners.as_mut(), changes.as_mut(), is_preference_change).await,
        async || reads.pop_front().expect("unexpected sample"),
        |snapshot| snapshots.push(snapshot),
    ));
    assert!(reads.is_empty());
    assert_eq!(
        snapshots,
        [initial, A11yPreferences::default(), recovered, updated]
    );
}
