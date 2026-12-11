use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn dropping_a_confirmed_request_releases_its_grant(cx: &mut TestAppContext) {
    let backend = GlobalShortcutBackend::memory();
    backend.set_manual_register(true);
    let request = cx.update(|cx| {
        set_global_shortcuts_backend(cx, backend.clone());
        crate::Extension::new(cx, "capture")
            .unwrap()
            .register_global_shortcut(cx, "capture", "ctrl-alt-f9", |_| {
                panic!("an abandoned shortcut must never fire");
            })
    });
    let id = backend.take_pending_register().unwrap().confirm();
    cx.run_until_parked();
    let chord = GlobalShortcutChord::parse("ctrl-alt-f9").unwrap();
    assert_eq!(backend.native_id_for(&chord), Some(id));

    backend.press_chord("ctrl-alt-f9");
    drop(request);
    cx.run_until_parked();

    assert!(backend.active_chords().is_empty());
    assert_eq!(
        backend.operations(),
        [
            GlobalShortcutOp::Register {
                native_id: id,
                chord: chord.clone(),
            },
            GlobalShortcutOp::Unregister {
                native_id: id,
                chord,
            },
        ]
    );
}
