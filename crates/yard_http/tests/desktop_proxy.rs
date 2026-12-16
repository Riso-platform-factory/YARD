//! #18. Seams must call production parsing, precedence and route-attempt code;
//! injected sources replace OS/environment discovery, never routing decisions.
//! desktop tags: gnome = gsettings list-recursively output; kde = kioslaverc.
//! OS answers use PAC syntax; failed discovery must never become DIRECT.
#![cfg(feature = "test-support")]
#[path = "support/proxy_discovery.rs"]
mod discovery;
use yard_http::try_proxy_routes_for_tests;

// Keep the success cases concise while exercising the result-returning seam.
fn proxy_routes_for_tests(
    setting: Option<&str>,
    environment: &[(&str, &str)],
    desktop: discovery::DesktopSettings<'_>,
    os_answer: &[&str],
    url: &str,
) -> Vec<String> {
    let os_answer = (!os_answer.is_empty()).then_some(Ok(os_answer));
    yard_http::proxy_routes_for_tests(setting, environment, desktop, os_answer, url)
        .expect("configured route must resolve")
}

const URL: &str = "https://service.example/document";
const GNOME: &str = include_str!("fixtures/proxy/gnome-manual.txt");
const KDE: &str = include_str!("fixtures/proxy/kioslaverc");

#[test]
fn explicit_setting_then_environment_then_desktop_or_os() {
    for desktop in [Some(("gnome", GNOME)), Some(("kde", KDE)), None] {
        let os = ["SOCKS5 os.example:1080", "DIRECT"];
        assert_eq!(
            proxy_routes_for_tests(
                Some("http://setting.example:8000"),
                &[("HTTPS_PROXY", "http://env.example:8001")],
                desktop,
                &os,
                URL
            ),
            ["http://setting.example:8000"]
        );
        assert_eq!(
            proxy_routes_for_tests(
                None,
                &[("HTTPS_PROXY", "http://env.example:8001")],
                desktop,
                &os,
                URL
            ),
            ["http://env.example:8001"]
        );
        let expected = if desktop.is_some() {
            vec!["http://desktop.example:8443"]
        } else {
            vec!["socks5h://os.example:1080", "DIRECT"]
        };
        assert_eq!(
            proxy_routes_for_tests(None, &[], desktop, &os, URL),
            expected
        );
    }
}

#[test]
fn desktop_fixtures_parse_http_https_socks_and_exclusions_without_a_desktop() {
    for fixture in [("gnome", GNOME), ("kde", KDE)] {
        for (url, expected) in [
            ("http://service.example/", "http://desktop.example:8080"),
            (URL, "http://desktop.example:8443"),
            ("https://intranet.example/", "DIRECT"),
        ] {
            assert_eq!(
                proxy_routes_for_tests(None, &[], Some(fixture), &[], url),
                [expected]
            );
        }
    }
    for fixture in [
        ("gnome", include_str!("fixtures/proxy/gnome-socks.txt")),
        ("kde", include_str!("fixtures/proxy/kioslaverc-socks")),
    ] {
        assert_eq!(
            proxy_routes_for_tests(None, &[], Some(fixture), &[], URL),
            ["socks5h://desktop.example:1080"]
        );
    }
}

#[test]
fn environment_all_proxy_and_no_proxy_take_precedence_over_os() {
    let os = ["SOCKS5 os.example:1080"];
    assert_eq!(
        proxy_routes_for_tests(
            None,
            &[("ALL_PROXY", "socks5h://env.example:1081")],
            None,
            &os,
            URL
        ),
        ["socks5h://env.example:1081"]
    );
    assert_eq!(
        proxy_routes_for_tests(
            None,
            &[
                ("HTTPS_PROXY", "http://env.example:8001"),
                ("NO_PROXY", "service.example")
            ],
            None,
            &os,
            URL
        ),
        ["DIRECT"]
    );
}

#[test]
fn pac_answer_is_attempted_in_order_and_stops_after_first_success() {
    let routes = proxy_routes_for_tests(
        None,
        &[],
        None,
        &[
            "PROXY first.example:8080",
            "SOCKS5 second.example:1080",
            "DIRECT",
        ],
        URL,
    );
    assert_eq!(
        routes,
        [
            "http://first.example:8080",
            "socks5h://second.example:1080",
            "DIRECT"
        ]
    );
    for success in 0..=3 {
        let mut attempted = Vec::new();
        let chosen = try_proxy_routes_for_tests(&routes, |route| {
            attempted.push(route.to_owned());
            attempted.len() - 1 == success
        });
        let expected_count = (success + 1).min(3);
        assert_eq!(attempted, routes[..expected_count]);
        assert_eq!(chosen, routes.get(success).cloned());
    }
}

#[test]
fn unavailable_proxy_without_direct_does_not_invent_a_direct_fallback() {
    let routes = proxy_routes_for_tests(None, &[], None, &["PROXY unavailable.example:8080"], URL);
    let mut attempted = Vec::new();
    assert_eq!(
        try_proxy_routes_for_tests(&routes, |route| {
            attempted.push(route.to_owned());
            false
        }),
        None
    );
    assert_eq!(attempted, ["http://unavailable.example:8080"]);
}

#[test]
fn unsupported_invalid_or_failed_resolution_returns_a_proxy_error() {
    for case in discovery::failed_resolutions() {
        let error =
            discovery::resolve(None, &[], case.desktop, case.os_answer).expect_err(case.name);
        assert!(
            error.to_ascii_lowercase().contains("proxy"),
            "{}: expected a proxy error, got {error:?}",
            case.name
        );
    }
}

#[test]
fn absent_configuration_and_os_authorized_direct_are_successful() {
    for (desktop, os_answer) in [
        (None, None),
        (
            Some(("gnome", "org.gnome.system.proxy mode 'none'\n")),
            None,
        ),
        (Some(("kde", "[Proxy Settings]\nProxyType=0\n")), None),
        (None, Some(Ok(&["DIRECT"][..]))),
    ] {
        assert_eq!(
            discovery::resolve(None, &[], desktop, os_answer).unwrap(),
            ["DIRECT"]
        );
    }
}
