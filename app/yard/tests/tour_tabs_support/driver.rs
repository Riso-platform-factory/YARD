//! Capture public extension handles without adding a production test seam.
#![allow(dead_code)]
use gpui::{AnyWindowHandle, App, Global, TestAppContext};
use std::{cell::RefCell, collections::BTreeMap};
use yard_shell::Extension;
type Initializer = (&'static str, yard_app::Init);
thread_local! { static INITIALIZERS:RefCell<Vec<Initializer>>=const {RefCell::new(Vec::new())}; }
#[derive(Default)]
struct Handles(BTreeMap<String, Extension>);
impl Global for Handles {}
pub fn remember(cx: &mut App, name: &str, ext: &Extension) {
    cx.default_global::<Handles>()
        .0
        .insert(name.into(), ext.clone());
}
// Init is a function pointer, so each wrapper has a stable slot. Looking up
// by slot also works when startup skips a disabled extension or reorders work.
fn initialize<const SLOT: usize>(cx: &mut App, ext: &Extension) {
    let (name, init) = INITIALIZERS.with(|initializers| initializers.borrow()[SLOT]);
    remember(cx, name, ext);
    init(cx, ext);
}
macro_rules! wrappers { ($($slot:literal),*) => { [$(initialize::<$slot> as yard_app::Init),*] }; }
const WRAPPERS: [yard_app::Init; 128] = wrappers!(
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73,
    74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97,
    98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116,
    117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127
);
pub fn instrument_initializer(name: &'static str, init: yard_app::Init) -> yard_app::Init {
    instrument_extensions(&[(name, init)])[0].1
}
pub fn instrument_extensions(extensions: &[Initializer]) -> Vec<Initializer> {
    assert!(
        extensions.len() <= WRAPPERS.len(),
        "extend the fixture wrapper table"
    );
    INITIALIZERS.with(|initializers| *initializers.borrow_mut() = extensions.to_vec());
    extensions
        .iter()
        .enumerate()
        .map(|(slot, (name, _))| (*name, WRAPPERS[slot]))
        .collect()
}
pub fn open_page(window: AnyWindowHandle, cx: &mut TestAppContext, name: &str) {
    window
        .update(cx, |_, window, cx| {
            let ext = cx
                .global::<Handles>()
                .0
                .get(name)
                .unwrap_or_else(|| panic!("fixture did not retain {name}'s handle"))
                .clone();
            ext.open_page(window, cx, &format!("tour:{name}"));
        })
        .unwrap();
}
pub fn close_page(window: AnyWindowHandle, cx: &mut TestAppContext, name: &str) {
    window
        .update(cx, |_, window, cx| {
            let ext = cx
                .global::<Handles>()
                .0
                .get(name)
                .unwrap_or_else(|| panic!("fixture did not retain {name}'s handle"))
                .clone();
            ext.close_page(window, cx, &format!("tour:{name}"));
        })
        .unwrap();
}
