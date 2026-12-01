#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/keyboard_layouts.rs"]
mod support;

use gpui::{App, KeybindingKeystroke, Keystroke, TestAppContext};
use support::{First, TestPaths, bindings, start};
use yard_keymap::{BindingSource, BindingSpec, rebuild_bindings_with_mapper, register_bindings};
use yard_shell::{Extension, ToggleZoom};

// The doc-hidden mapper seam accepts this per-keystroke mapping callback.
// GPUI's PlatformKeyboardMapper also exposes a hash-map type that this crate
// cannot name through its existing dependencies.
fn map_bracket(keystroke: Keystroke, use_key_equivalents: bool) -> KeybindingKeystroke {
    let mut binding = KeybindingKeystroke::from_keystroke(keystroke);
    if use_key_equivalents && binding.key() == "[" {
        binding.set_key("ö".into());
    }
    binding
}

fn bind_bracket(cx: &mut App, extension: &Extension) {
    extension.bind_keys(cx, &[("ctrl-[", Box::new(First), "LayoutExtension")]);
}

#[gpui::test]
fn the_mapper_receives_each_bindings_equivalent_policy(cx: &mut TestAppContext) {
    let test = TestPaths::with_keymap(
        r#"[
            {"context":"LayoutExact","bindings":{"ctrl-[":"layout_probe::Survivor"}},
            {"context":"LayoutMapped","use_key_equivalents":true,"bindings":{"ctrl-[":"layout_probe::Survivor"}}
        ]"#,
    );
    cx.update(|cx| {
        start(cx, &test.paths, &[("layout_probe", bind_bracket)]);
        // The stock shell defaults do not use a bare bracket in every build.
        // A shell spec with the same input gives every source the same mapping probe.
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-[",
                Box::new(ToggleZoom),
                Some("LayoutDefault"),
                BindingSource::Shell,
            )],
        );

        let binding_keys = |cx: &App| {
            bindings(cx)
                .into_iter()
                .filter_map(|binding| {
                    let context = binding.context?;
                    if !context.starts_with("Layout") {
                        return None;
                    }
                    assert_eq!(binding.keys.len(), 1);
                    let key = &binding.keys[0];
                    assert!(key.modifiers().control);
                    assert_eq!(key.key(), key.inner().key);
                    Some((context, key.key().to_owned()))
                })
                .collect::<Vec<_>>()
        };
        let contexts = [
            "LayoutDefault",
            "LayoutExtension",
            "LayoutExact",
            "LayoutMapped",
        ];
        assert_eq!(
            binding_keys(cx),
            contexts.map(|context| (context.to_owned(), "[".to_owned()))
        );

        rebuild_bindings_with_mapper(cx, &map_bracket);

        assert_eq!(
            binding_keys(cx),
            contexts
                .into_iter()
                .zip(["ö", "ö", "[", "ö"])
                .map(|(context, key)| (context.to_owned(), key.to_owned()))
                .collect::<Vec<_>>()
        );
    });
}
