use super::ToastKind;
use gpui::Role;

#[test]
fn toast_kind_a11y_role_maps_warning_and_error_to_alert_and_info_to_status() {
    let info: Role = ToastKind::Info.a11y_role();
    assert_eq!(info, Role::Status);
    assert_eq!(ToastKind::Warning.a11y_role(), Role::Alert);
    assert_eq!(ToastKind::Error.a11y_role(), Role::Alert);
}

#[gpui::test]
fn the_live_region_identity_changes_on_promotion_only(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext;

    let layer = cx.new(|_| super::ToastLayer::new());
    cx.update_entity(&layer, |layer, cx| {
        layer.show_toast(super::Toast::new(ToastKind::Info, "information"), cx);
        let first_live_region = layer.id;
        layer.show_toast(super::Toast::new(ToastKind::Warning, "warning"), cx);
        layer.show_toast(super::Toast::new(ToastKind::Error, "error"), cx);
        assert_eq!(
            layer.id, first_live_region,
            "enqueuing must keep the visible message's AccessKit identity"
        );
        layer.hide_toast(super::ToastHideReason::HideToast, cx);
        let second_live_region = layer.id;
        assert_ne!(second_live_region, first_live_region);
        layer.hide_toast(super::ToastHideReason::HideToast, cx);
        assert_ne!(layer.id, first_live_region);
        assert_ne!(layer.id, second_live_region);
    });
}
