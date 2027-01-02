//! Normalize operating system values before they reach the service.

use super::{NetworkStatus, PowerSource};

#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn parse_windows_ac_line_status(value: u8) -> Option<PowerSource> {
    match value {
        0 => Some(PowerSource::BatteryOrUps),
        1 => Some(PowerSource::External),
        _ => None,
    }
}

/// Reconcile a live directed setting with the coarse system snapshot.
#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn reconcile_windows_power_source(
    ac_line_status: u8,
    battery_flag: u8,
    detailed: Option<PowerSource>,
) -> Option<PowerSource> {
    let battery_known = battery_flag < 16 && !(battery_flag & 1 != 0 && battery_flag & 6 != 0);
    let battery_missing = battery_flag == 128;
    if !battery_known && !battery_missing && battery_flag != 255 {
        return None;
    }
    match (ac_line_status, detailed) {
        (1, _) => Some(PowerSource::External),
        (0 | 255, Some(PowerSource::Battery)) if !battery_missing => Some(PowerSource::Battery),
        (0 | 255, Some(PowerSource::Ups)) => Some(PowerSource::Ups),
        (255, Some(PowerSource::External)) => Some(PowerSource::External),
        (0, _) => Some(PowerSource::BatteryOrUps),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn parse_windows_power_saver_flag(value: u8) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn parse_windows_power_source_payload(payload: &[u8]) -> Option<PowerSource> {
    match u32::from_le_bytes(payload.try_into().ok()?) {
        0 => Some(PowerSource::External),
        1 => Some(PowerSource::Battery),
        2 => Some(PowerSource::Ups),
        _ => None,
    }
}

#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn parse_windows_power_saver_payload(payload: &[u8]) -> Option<bool> {
    let value = u32::from_le_bytes(payload.try_into().ok()?);
    parse_windows_power_saver_flag(value.try_into().ok()?)
}

#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn parse_windows_nlm_connectivity(flags: u32) -> Option<NetworkStatus> {
    const INTERNET: u32 = 0x0440;
    const KNOWN: u32 = INTERNET | 0x0333;
    if flags & !KNOWN != 0 {
        None
    } else if flags & INTERNET != 0 {
        Some(NetworkStatus::Online)
    } else if flags != 0 {
        Some(NetworkStatus::Limited)
    } else {
        Some(NetworkStatus::Offline)
    }
}

#[cfg(any(target_os = "macos", test, feature = "test-support"))]
pub fn parse_macos_path_status(status: i32) -> Option<NetworkStatus> {
    match status {
        1 => Some(NetworkStatus::Online),
        2 => Some(NetworkStatus::Offline),
        3 => Some(NetworkStatus::Limited),
        _ => None,
    }
}

#[cfg(any(target_os = "macos", test, feature = "test-support"))]
pub fn parse_macos_power_source(value: &str) -> Option<PowerSource> {
    match value {
        "AC Power" => Some(PowerSource::External),
        "Battery Power" => Some(PowerSource::Battery),
        "UPS Power" => Some(PowerSource::Ups),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn parse_upower_on_battery(on_battery: bool) -> PowerSource {
    if on_battery {
        PowerSource::Battery
    } else {
        PowerSource::NotOnBattery
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn parse_power_profile_saver(profile: &str) -> Option<bool> {
    match profile {
        "power-saver" => Some(true),
        "balanced" | "performance" => Some(false),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn parse_network_manager_status(state: u32, connectivity: u32) -> Option<NetworkStatus> {
    use NetworkStatus::{Limited, Offline, Online};

    match (state, connectivity) {
        (10 | 20, 0..=4) | (70, 1) => Some(Offline),
        (30 | 40 | 50 | 60, 0..=4) | (70, 2 | 3) => Some(Limited),
        (70, 0 | 4) => Some(Online),
        _ => None,
    }
}
