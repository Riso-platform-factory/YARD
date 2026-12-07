pub mod linux;
pub mod macos;
pub mod windows;

fn badge_label(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

fn rgba_bytes(color: gpui::Hsla) -> [u8; 4] {
    u32::from(gpui::Rgba::from(color)).to_be_bytes()
}
