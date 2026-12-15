// Fixed system palette fixtures, in Windows role order.
pub const AQUATIC: [u32; 8] = [
    0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0xA6A6A6, 0x75E9FC,
];
/// Windows 11 built-in contrast theme "Desert" (`hcwhite.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const DESERT: [u32; 8] = [
    0xFFFAEF, 0x3D3D3D, 0xFFFAEF, 0x202020, 0x903909, 0xFFF5E3, 0x676767, 0x1C5E75,
];
/// Windows 11 built-in contrast theme "Dusk" (`hc1.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const DUSK: [u32; 8] = [
    0x2D3236, 0xFFFFFF, 0x2D3236, 0xB6F6F0, 0xA1BFDE, 0x212D3B, 0xA6A6A6, 0x70EBDE,
];
/// Windows 11 built-in contrast theme "Night sky" (`hc2.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const NIGHT_SKY: [u32; 8] = [
    0x000000, 0xFFFFFF, 0x000000, 0xFFEE32, 0xD6B4FD, 0x2B2B2B, 0xA6A6A6, 0x8080FF,
];
/// A custom high-contrast palette where `ButtonFace` differs from `Window` and
/// `ButtonText` differs from `WindowText`, with every pair meeting WCAG AA.
pub const CUSTOM: [u32; 8] = [
    0x0B1020, 0xF5F2E8, 0x141C33, 0xE2F4FF, 0xFFE066, 0x101010, 0x9AA4B2, 0x7CC6FE,
];
