pub(crate) fn load(cx: &mut gpui::App, product: yard_product::Product) {
    let source = yard_settings::take_policy_source(cx, product);
    yard_settings::load_policies(cx, source.as_ref());
}
