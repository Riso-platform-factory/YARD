#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub mod linux;
#[cfg(any(target_os = "macos", test, feature = "test-support"))]
pub mod macos;
#[cfg(any(windows, test, feature = "test-support"))]
pub mod windows;

#[cfg(any(target_os = "macos", windows, test, feature = "test-support"))]
fn badge_label(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

#[cfg(any(target_os = "macos", windows, test, feature = "test-support"))]
fn rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    u32::from(gpui::Rgba::from(color)).to_be_bytes()
}
