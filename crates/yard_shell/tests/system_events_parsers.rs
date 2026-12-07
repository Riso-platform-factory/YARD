#![cfg(feature = "dev")]

//! Pure parser tests for the native `system_events` adapters across Windows,
//! macOS, and Linux, running on every host platform with known and invalid inputs.

use yard_shell::{
    NetworkStatus, PowerSource,
    system_events_parsers::{
        parse_macos_path_status, parse_macos_power_source, parse_network_manager_status,
        parse_power_profile_saver, parse_upower_on_battery, parse_windows_ac_line_status,
        parse_windows_nlm_connectivity, parse_windows_power_saver_flag,
        parse_windows_power_saver_payload, parse_windows_power_source_payload,
        reconcile_windows_power_source,
    },
};

#[test]
fn windows_system_power_status_ac_line_and_saver_flags() {
    assert_eq!(
        parse_windows_ac_line_status(0),
        Some(PowerSource::BatteryOrUps),
        "ACLineStatus=0 (offline from AC) must map to BatteryOrUps"
    );
    assert_eq!(
        parse_windows_ac_line_status(1),
        Some(PowerSource::External),
        "ACLineStatus=1 (online on AC) must map to External"
    );
    assert_eq!(
        parse_windows_ac_line_status(255),
        None,
        "ACLineStatus=255 (unknown) must map to None"
    );
    for invalid in [2u8, 3, 127, 128, 254] {
        assert_eq!(
            parse_windows_ac_line_status(invalid),
            None,
            "invalid ACLineStatus={invalid} must map to None"
        );
    }

    assert_eq!(
        parse_windows_power_saver_flag(0),
        Some(false),
        "SystemStatusFlag=0 must map to saver off"
    );
    assert_eq!(
        parse_windows_power_saver_flag(1),
        Some(true),
        "SystemStatusFlag=1 must map to saver on"
    );
    for invalid in [2u8, 3, 128, 255] {
        assert_eq!(
            parse_windows_power_saver_flag(invalid),
            None,
            "invalid SystemStatusFlag={invalid} must map to None"
        );
    }
}

#[test]
fn windows_power_source_reconciliation_and_battery_flag_combinations() {
    const AC_OFFLINE: u8 = 0;
    const AC_ONLINE: u8 = 1;
    const AC_UNKNOWN: u8 = 255;

    const BAT_NORMAL: u8 = 0;
    const BAT_HIGH: u8 = 1;
    const BAT_LOW: u8 = 2;
    const BAT_CRITICAL: u8 = 4;
    const BAT_CHARGING: u8 = 8;
    const BAT_NO_SYSTEM_BATTERY: u8 = 128;
    const BAT_UNKNOWN: u8 = 255;

    // Fresh detailed subtype wins over coarse BatteryOrUps on wake when AC is offline or unknown.
    for flag in [
        BAT_NORMAL,
        BAT_HIGH,
        BAT_LOW,
        BAT_CRITICAL,
        BAT_CHARGING,
        BAT_HIGH | BAT_CHARGING,
        BAT_LOW | BAT_CRITICAL,
        BAT_LOW | BAT_CHARGING,
        BAT_CRITICAL | BAT_CHARGING,
        BAT_UNKNOWN,
    ] {
        assert_eq!(
            reconcile_windows_power_source(AC_OFFLINE, flag, Some(PowerSource::Battery)),
            Some(PowerSource::Battery),
            "fresh Battery subtype must win over coarse status for BatteryFlag={flag}"
        );
        assert_eq!(
            reconcile_windows_power_source(AC_OFFLINE, flag, Some(PowerSource::Ups)),
            Some(PowerSource::Ups),
            "fresh Ups subtype must win over coarse status for BatteryFlag={flag}"
        );
    }
    assert_eq!(
        reconcile_windows_power_source(AC_OFFLINE, BAT_NO_SYSTEM_BATTERY, Some(PowerSource::Ups)),
        Some(PowerSource::Ups),
        "fresh Ups subtype must be kept when BatteryFlag=128 (no system battery)"
    );
    assert_eq!(
        reconcile_windows_power_source(AC_UNKNOWN, BAT_NORMAL, Some(PowerSource::Battery)),
        Some(PowerSource::Battery)
    );
    assert_eq!(
        reconcile_windows_power_source(AC_UNKNOWN, BAT_NO_SYSTEM_BATTERY, Some(PowerSource::Ups)),
        Some(PowerSource::Ups)
    );
    assert_eq!(
        reconcile_windows_power_source(
            AC_UNKNOWN,
            BAT_NO_SYSTEM_BATTERY,
            Some(PowerSource::External)
        ),
        Some(PowerSource::External)
    );

    // Coarse BatteryOrUps only when no usable subtype is available; missing battery (128)
    // alone is never proof of a UPS.
    for flag in [
        BAT_NORMAL,
        BAT_HIGH,
        BAT_LOW,
        BAT_NO_SYSTEM_BATTERY,
        BAT_UNKNOWN,
    ] {
        assert_eq!(
            reconcile_windows_power_source(AC_OFFLINE, flag, None),
            Some(PowerSource::BatteryOrUps),
            "without a subtype, AC offline with BatteryFlag={flag} must map to BatteryOrUps"
        );
    }
    assert_eq!(
        reconcile_windows_power_source(
            AC_OFFLINE,
            BAT_NO_SYSTEM_BATTERY,
            Some(PowerSource::Battery)
        ),
        Some(PowerSource::BatteryOrUps),
        "BatteryFlag=128 contradicts a Battery subtype and must fall back to BatteryOrUps, not Ups or Battery"
    );
    assert_eq!(
        reconcile_windows_power_source(
            AC_UNKNOWN,
            BAT_NO_SYSTEM_BATTERY,
            Some(PowerSource::Battery)
        ),
        None,
        "AC unknown with BatteryFlag=128 contradicting Battery subtype must be unavailable"
    );

    // AC online reports External regardless of BatteryFlag=0/128/255 or stale offline subtype.
    for flag in [
        BAT_NORMAL,
        BAT_HIGH,
        BAT_CHARGING,
        BAT_NO_SYSTEM_BATTERY,
        BAT_UNKNOWN,
    ] {
        for detailed in [
            None,
            Some(PowerSource::External),
            Some(PowerSource::Battery),
            Some(PowerSource::Ups),
        ] {
            assert_eq!(
                reconcile_windows_power_source(AC_ONLINE, flag, detailed),
                Some(PowerSource::External),
                "AC online with BatteryFlag={flag} and detailed={detailed:?} must map to External"
            );
        }
    }

    // AC unknown without a subtype is unavailable for 0, 128, and 255.
    for flag in [BAT_NORMAL, BAT_NO_SYSTEM_BATTERY, BAT_UNKNOWN] {
        assert_eq!(
            reconcile_windows_power_source(AC_UNKNOWN, flag, None),
            None,
            "AC unknown without a subtype and BatteryFlag={flag} must map to None"
        );
    }

    // Malformed BatteryFlag combinations (mutually exclusive High + Low/Critical, reserved bits,
    // or NoSystemBattery combined with charge/level bits) must be rejected as None.
    for malformed_flag in [
        BAT_HIGH | BAT_LOW,
        BAT_HIGH | BAT_CRITICAL,
        BAT_HIGH | BAT_LOW | BAT_CRITICAL,
        BAT_HIGH | BAT_LOW | BAT_CHARGING,
        BAT_HIGH | BAT_CRITICAL | BAT_CHARGING,
        BAT_HIGH | BAT_LOW | BAT_CRITICAL | BAT_CHARGING,
        16,
        32,
        64,
        BAT_NO_SYSTEM_BATTERY | BAT_HIGH,
        BAT_NO_SYSTEM_BATTERY | BAT_LOW,
        BAT_NO_SYSTEM_BATTERY | BAT_CRITICAL,
        BAT_NO_SYSTEM_BATTERY | BAT_CHARGING,
        254,
    ] {
        for ac in [AC_OFFLINE, AC_ONLINE, AC_UNKNOWN] {
            for detailed in [None, Some(PowerSource::Battery), Some(PowerSource::Ups)] {
                assert_eq!(
                    reconcile_windows_power_source(ac, malformed_flag, detailed),
                    None,
                    "malformed BatteryFlag={malformed_flag} (ac={ac}, detailed={detailed:?}) must map to None"
                );
            }
        }
    }

    // Invalid ACLineStatus values must be rejected even when BatteryFlag and detailed are valid.
    for invalid_ac in [2u8, 3, 128, 254] {
        for detailed in [None, Some(PowerSource::Battery), Some(PowerSource::Ups)] {
            assert_eq!(
                reconcile_windows_power_source(invalid_ac, BAT_NORMAL, detailed),
                None,
                "invalid ACLineStatus={invalid_ac} (detailed={detailed:?}) must map to None"
            );
        }
    }
}

#[test]
fn windows_power_setting_notification_payloads() {
    // GUID_ACDC_POWER_SOURCE: PoAc=0, PoDc=1, PoHot=2 (short-term backup / UPS).
    assert_eq!(
        parse_windows_power_source_payload(&0u32.to_le_bytes()),
        Some(PowerSource::External)
    );
    assert_eq!(
        parse_windows_power_source_payload(&1u32.to_le_bytes()),
        Some(PowerSource::Battery)
    );
    assert_eq!(
        parse_windows_power_source_payload(&2u32.to_le_bytes()),
        Some(PowerSource::Ups)
    );
    for invalid in [3u32, 4, 255, u32::MAX] {
        assert_eq!(
            parse_windows_power_source_payload(&invalid.to_le_bytes()),
            None,
            "unknown SYSTEM_POWER_CONDITION {invalid} must map to None"
        );
    }
    for bad_len in [
        &[][..],
        &[0],
        &[0, 0],
        &[0, 0, 0],
        &[0, 0, 0, 0, 0],
        &[1, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert_eq!(
            parse_windows_power_source_payload(bad_len),
            None,
            "power source payload of length {} must be rejected",
            bad_len.len()
        );
    }

    // GUID_POWER_SAVING_STATUS: 0=off, 1=on.
    assert_eq!(
        parse_windows_power_saver_payload(&0u32.to_le_bytes()),
        Some(false)
    );
    assert_eq!(
        parse_windows_power_saver_payload(&1u32.to_le_bytes()),
        Some(true)
    );
    for invalid in [2u32, 3, 255, u32::MAX] {
        assert_eq!(
            parse_windows_power_saver_payload(&invalid.to_le_bytes()),
            None,
            "invalid GUID_POWER_SAVING_STATUS value {invalid} must map to None"
        );
    }
    for bad_len in [&[][..], &[1], &[1, 0], &[1, 0, 0], &[1, 0, 0, 0, 0]] {
        assert_eq!(
            parse_windows_power_saver_payload(bad_len),
            None,
            "power saver payload of length {} must be rejected",
            bad_len.len()
        );
    }
}

#[test]
fn windows_network_list_manager_connectivity_flags() {
    const DISCONNECTED: u32 = 0x0000;
    const IPV4_NOTRAFFIC: u32 = 0x0001;
    const IPV6_NOTRAFFIC: u32 = 0x0002;
    const IPV4_SUBNET: u32 = 0x0010;
    const IPV4_LOCAL: u32 = 0x0020;
    const IPV4_INTERNET: u32 = 0x0040;
    const IPV6_SUBNET: u32 = 0x0100;
    const IPV6_LOCAL: u32 = 0x0200;
    const IPV6_INTERNET: u32 = 0x0400;

    assert_eq!(
        parse_windows_nlm_connectivity(DISCONNECTED),
        Some(NetworkStatus::Offline)
    );

    for online in [
        IPV4_INTERNET,
        IPV6_INTERNET,
        IPV4_INTERNET | IPV6_INTERNET,
        IPV4_INTERNET | IPV4_LOCAL,
        IPV6_INTERNET | IPV4_NOTRAFFIC,
        IPV4_INTERNET | IPV6_SUBNET,
    ] {
        assert_eq!(
            parse_windows_nlm_connectivity(online),
            Some(NetworkStatus::Online),
            "NLM flags 0x{online:04x} with an Internet bit must map to Online"
        );
    }

    for limited in [
        IPV4_NOTRAFFIC,
        IPV6_NOTRAFFIC,
        IPV4_SUBNET,
        IPV4_LOCAL,
        IPV6_SUBNET,
        IPV6_LOCAL,
        IPV4_NOTRAFFIC | IPV6_NOTRAFFIC,
        IPV4_SUBNET | IPV4_LOCAL,
        IPV4_LOCAL | IPV6_LOCAL,
    ] {
        assert_eq!(
            parse_windows_nlm_connectivity(limited),
            Some(NetworkStatus::Limited),
            "NLM non-Internet recognized flags 0x{limited:04x} must map to Limited"
        );
    }

    for invalid in [
        0x0004,
        0x0008,
        0x0080,
        0x0800,
        0x1000,
        IPV4_INTERNET | 0x0004,
        0x8000_0000,
        u32::MAX,
    ] {
        assert_eq!(
            parse_windows_nlm_connectivity(invalid),
            None,
            "unknown NLM connectivity bits 0x{invalid:08x} must map to None"
        );
    }
}

#[test]
fn macos_nw_path_status_and_iokit_power_source_values() {
    // nw_path_status_t: invalid=0, satisfied=1, unsatisfied=2, satisfiable=3.
    assert_eq!(parse_macos_path_status(0), None);
    assert_eq!(parse_macos_path_status(1), Some(NetworkStatus::Online));
    assert_eq!(parse_macos_path_status(2), Some(NetworkStatus::Offline));
    assert_eq!(
        parse_macos_path_status(3),
        Some(NetworkStatus::Limited),
        "nw_path_status_satisfiable (requires connection) must map to Limited"
    );
    for invalid in [i32::MIN, -1, 4, 5, 99, i32::MAX] {
        assert_eq!(
            parse_macos_path_status(invalid),
            None,
            "invalid nw_path_status_t {invalid} must map to None"
        );
    }

    // IOPSGetProvidingPowerSourceType strings.
    assert_eq!(
        parse_macos_power_source("AC Power"),
        Some(PowerSource::External)
    );
    assert_eq!(
        parse_macos_power_source("Battery Power"),
        Some(PowerSource::Battery)
    );
    assert_eq!(
        parse_macos_power_source("UPS Power"),
        Some(PowerSource::Ups)
    );
    for invalid in ["", "ac power", "AC Power ", "Solar Power", "Off Line"] {
        assert_eq!(
            parse_macos_power_source(invalid),
            None,
            "unknown IOKit power source {invalid:?} must map to None"
        );
    }
}

#[test]
fn linux_upower_and_power_profiles_values() {
    assert_eq!(parse_upower_on_battery(true), PowerSource::Battery);
    assert_eq!(parse_upower_on_battery(false), PowerSource::NotOnBattery);

    assert_eq!(parse_power_profile_saver("power-saver"), Some(true));
    assert_eq!(parse_power_profile_saver("balanced"), Some(false));
    assert_eq!(parse_power_profile_saver("performance"), Some(false));
    for invalid in ["", "unknown", "Power-Saver", "power_saver", "custom"] {
        assert_eq!(
            parse_power_profile_saver(invalid),
            None,
            "unrecognized power profile {invalid:?} must map to None"
        );
    }
}

#[test]
fn linux_network_manager_state_and_connectivity_values() {
    // NMState
    const STATE_UNKNOWN: u32 = 0;
    const STATE_ASLEEP: u32 = 10;
    const STATE_DISCONNECTED: u32 = 20;
    const STATE_DISCONNECTING: u32 = 30;
    const STATE_CONNECTING: u32 = 40;
    const STATE_CONNECTED_LOCAL: u32 = 50;
    const STATE_CONNECTED_SITE: u32 = 60;
    const STATE_CONNECTED_GLOBAL: u32 = 70;

    // NMConnectivityState
    const CONN_UNKNOWN: u32 = 0;
    const CONN_NONE: u32 = 1;
    const CONN_PORTAL: u32 = 2;
    const CONN_LIMITED: u32 = 3;
    const CONN_FULL: u32 = 4;

    // Full / global online states.
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_FULL),
        Some(NetworkStatus::Online)
    );
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_UNKNOWN),
        Some(NetworkStatus::Online),
        "global connection with disabled connectivity check (UNKNOWN) must not report Offline"
    );

    // Portal, limited, local, and site states map to Limited.
    for (state, conn) in [
        (STATE_CONNECTED_GLOBAL, CONN_PORTAL),
        (STATE_CONNECTED_GLOBAL, CONN_LIMITED),
        (STATE_CONNECTED_LOCAL, CONN_UNKNOWN),
        (STATE_CONNECTED_LOCAL, CONN_LIMITED),
        (STATE_CONNECTED_LOCAL, CONN_PORTAL),
        (STATE_CONNECTED_SITE, CONN_UNKNOWN),
        (STATE_CONNECTED_SITE, CONN_LIMITED),
        (STATE_CONNECTED_SITE, CONN_PORTAL),
    ] {
        assert_eq!(
            parse_network_manager_status(state, conn),
            Some(NetworkStatus::Limited),
            "NM state={state}, connectivity={conn} must map to Limited"
        );
    }

    // Explicit disconnect / asleep / none connectivity map to Offline,
    // even when the connectivity check itself is disabled (UNKNOWN).
    for (state, conn) in [
        (STATE_DISCONNECTED, CONN_NONE),
        (STATE_DISCONNECTED, CONN_UNKNOWN),
        (STATE_ASLEEP, CONN_NONE),
        (STATE_ASLEEP, CONN_UNKNOWN),
        (STATE_CONNECTED_GLOBAL, CONN_NONE),
    ] {
        assert_eq!(
            parse_network_manager_status(state, conn),
            Some(NetworkStatus::Offline),
            "NM state={state}, connectivity={conn} must map to Offline"
        );
    }

    // Unknown connectivity with an unknown connection state maps to Unavailable (None).
    assert_eq!(
        parse_network_manager_status(STATE_UNKNOWN, CONN_UNKNOWN),
        None,
        "NM state={STATE_UNKNOWN} with UNKNOWN connectivity must map to None"
    );
    // Disconnecting and connecting states map to Limited even when connectivity is UNKNOWN.
    for transitional_state in [STATE_DISCONNECTING, STATE_CONNECTING] {
        assert_eq!(
            parse_network_manager_status(transitional_state, CONN_UNKNOWN),
            Some(NetworkStatus::Limited),
            "NM state={transitional_state} with UNKNOWN connectivity must map to Limited"
        );
    }

    // Out-of-range / invalid enum values map to Unavailable (None).
    for (state, conn) in [
        (1, CONN_FULL),
        (25, CONN_NONE),
        (80, CONN_FULL),
        (u32::MAX, CONN_FULL),
        (STATE_CONNECTED_GLOBAL, 5),
        (STATE_CONNECTED_GLOBAL, 99),
        (STATE_DISCONNECTED, u32::MAX),
    ] {
        assert_eq!(
            parse_network_manager_status(state, conn),
            None,
            "invalid NM (state={state}, connectivity={conn}) must map to None"
        );
    }
}

#[test]
fn linux_network_manager_non_global_states_with_stale_full_check_and_unknown_connectivity() {
    const STATE_UNKNOWN: u32 = 0;
    const STATE_ASLEEP: u32 = 10;
    const STATE_DISCONNECTED: u32 = 20;
    const STATE_DISCONNECTING: u32 = 30;
    const STATE_CONNECTING: u32 = 40;
    const STATE_CONNECTED_LOCAL: u32 = 50;
    const STATE_CONNECTED_SITE: u32 = 60;
    const STATE_CONNECTED_GLOBAL: u32 = 70;

    const CONN_UNKNOWN: u32 = 0;
    const CONN_NONE: u32 = 1;
    const CONN_PORTAL: u32 = 2;
    const CONN_LIMITED: u32 = 3;
    const CONN_FULL: u32 = 4;

    // A stale Connectivity=FULL from an earlier check must never promote
    // disconnecting (30), connecting (40), local-only (50), or site-only (60) to Online.
    for state in [
        STATE_DISCONNECTING,
        STATE_CONNECTING,
        STATE_CONNECTED_LOCAL,
        STATE_CONNECTED_SITE,
    ] {
        assert_eq!(
            parse_network_manager_status(state, CONN_FULL),
            Some(NetworkStatus::Limited),
            "NM state={state} with stale CONN_FULL must map to Limited, never Online"
        );
        assert_eq!(
            parse_network_manager_status(state, CONN_UNKNOWN),
            Some(NetworkStatus::Limited),
            "NM state={state} with CONN_UNKNOWN must map to Limited"
        );
    }

    // Only global-connectivity state (70) maps to Online, with FULL or UNKNOWN connectivity.
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_FULL),
        Some(NetworkStatus::Online)
    );
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_UNKNOWN),
        Some(NetworkStatus::Online)
    );
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_LIMITED),
        Some(NetworkStatus::Limited)
    );
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_PORTAL),
        Some(NetworkStatus::Limited)
    );
    assert_eq!(
        parse_network_manager_status(STATE_CONNECTED_GLOBAL, CONN_NONE),
        Some(NetworkStatus::Offline)
    );

    // Asleep and disconnected remain Offline even with a stale FULL check or UNKNOWN check.
    for state in [STATE_ASLEEP, STATE_DISCONNECTED] {
        for conn in [
            CONN_UNKNOWN,
            CONN_NONE,
            CONN_PORTAL,
            CONN_LIMITED,
            CONN_FULL,
        ] {
            assert_eq!(
                parse_network_manager_status(state, conn),
                Some(NetworkStatus::Offline),
                "NM state={state} with connectivity={conn} must map to Offline"
            );
        }
    }

    // STATE_UNKNOWN never reports Online even with a stale FULL connectivity value.
    for conn in [
        CONN_UNKNOWN,
        CONN_NONE,
        CONN_PORTAL,
        CONN_LIMITED,
        CONN_FULL,
    ] {
        assert_eq!(
            parse_network_manager_status(STATE_UNKNOWN, conn),
            None,
            "NM STATE_UNKNOWN with connectivity={conn} must map to None"
        );
    }
}
