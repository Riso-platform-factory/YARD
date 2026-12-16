//! Values must come from the same helper that fills the native WinHTTP Options.
#![cfg(feature = "test-support")]

#[test]
fn native_options_use_explicit_pac_in_preference_to_wpad() {
    // WINHTTP_AUTOPROXY_AUTO_DETECT=1, CONFIG_URL=2, DHCP=1, DNS_A=2.
    for (auto_detect, pac_url, expected) in [
        (false, false, (0, 0)),
        (false, true, (2, 0)),
        (true, false, (1, 3)),
        (true, true, (2, 0)),
    ] {
        assert_eq!(
            yard_http::windows_autoproxy_options_for_tests(auto_detect, pac_url),
            expected,
            "auto_detect={auto_detect}, pac_url={pac_url}"
        );
    }
}
