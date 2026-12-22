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

// YARD#140: GNOME and KDE manual proxy settings.

const HTTP_URL: &str = discovery::HTTP_URL;
const GNOME_SAME_PROXY: &str = include_str!("fixtures/proxy/gnome-same-proxy.txt");
const GNOME_HTTPS_ONLY: &str = include_str!("fixtures/proxy/gnome-https-only.txt");

/// One GNOME proxy as `gsettings` lists it: the protocol, the host, and the
/// port. An empty port leaves the port line out.
type GnomeProxy<'a> = (&'a str, &'a str, &'a str);

/// GNOME manual settings as `gsettings list-recursively` prints them.
fn gnome_manual(proxies: &[GnomeProxy<'_>]) -> String {
    let mut text = String::from(
        "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy use-same-proxy false\norg.gnome.system.proxy ignore-hosts ['localhost']\n",
    );
    for (protocol, host, port) in proxies {
        text.push_str(&format!(
            "org.gnome.system.proxy.{protocol} host '{host}'\n"
        ));
        if !port.is_empty() {
            text.push_str(&format!("org.gnome.system.proxy.{protocol} port {port}\n"));
        }
    }
    text
}

/// A KDE `kioslaverc` in manual mode with `lines` in `[Proxy Settings]`.
fn kde_manual(lines: &[&str]) -> String {
    let mut text = String::from("[Proxy Settings]\nProxyType=1\n");
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// What `url` resolves to with nothing but the desktop settings.
fn desktop_route(kind: &str, text: &str, url: &str) -> discovery::RouteResult {
    discovery::resolve_desktop((kind, text), url)
}

/// Asserts that the desktop settings refuse `url` with a proxy error.
fn assert_refused(name: &str, kind: &str, text: &str, url: &str) {
    let result = desktop_route(kind, text, url);
    let error = result
        .as_ref()
        .expect_err(&format!("{name} ({url}) must fail closed"));
    assert!(
        error.to_ascii_lowercase().contains("proxy"),
        "{name}: expected a proxy error, got {error:?}"
    );
}

#[test]
fn a_kde_file_without_proxy_type_means_no_proxy() {
    let failures = discovery::not_direct(&discovery::kde_without_proxy_type());
    assert!(
        failures.is_empty(),
        "a KDE file without `ProxyType` must go direct:\n{}",
        failures.join("\n")
    );
    // A `ProxyType` that is there and unknown is still refused.
    for url in [URL, HTTP_URL] {
        assert_refused(
            "kde-unknown-proxy-type",
            "kde",
            "[Proxy Settings]\nProxyType=9\n",
            url,
        );
    }
}

#[test]
fn manual_mode_with_no_proxy_set_for_the_request_goes_direct() {
    let failures = discovery::not_direct(&discovery::manual_without_a_proxy_for_the_request());
    assert!(
        failures.is_empty(),
        "manual mode with no proxy set in the request's order must go direct:\n{}",
        failures.join("\n")
    );
}

#[test]
fn gnome_https_takes_the_https_proxy_whatever_use_same_proxy_says() {
    assert_eq!(
        desktop_route("gnome", GNOME_SAME_PROXY, URL).unwrap(),
        ["http://b.example:8443"],
        "`use-same-proxy true` is ignored: HTTPS takes the HTTPS proxy"
    );
    assert_eq!(
        desktop_route("gnome", GNOME_SAME_PROXY, HTTP_URL).unwrap(),
        ["http://a.example:8080"]
    );
    // The exclusions still apply.
    assert_eq!(
        desktop_route("gnome", GNOME_SAME_PROXY, "https://intranet.example/").unwrap(),
        ["DIRECT"]
    );
}

#[test]
fn an_https_only_gnome_proxy_serves_https_and_sends_http_direct() {
    assert_eq!(
        desktop_route("gnome", GNOME_HTTPS_ONLY, URL).unwrap(),
        ["http://b.example:8443"],
        "the HTTPS proxy serves HTTPS though `use-same-proxy` is true and no HTTP proxy is set"
    );
    assert_eq!(
        desktop_route("gnome", GNOME_HTTPS_ONLY, HTTP_URL).unwrap(),
        ["DIRECT"],
        "an HTTP request has no proxy set: direct"
    );
}

#[test]
fn gnome_https_falls_back_to_the_http_proxy_then_to_the_socks_proxy() {
    let unset = ("https", "", "0");
    let http = ("http", "a.example", "8080");
    let socks = ("socks", "s.example", "1080");
    // HTTPS: the HTTPS proxy, then the HTTP proxy, then the SOCKS proxy.
    assert_eq!(
        desktop_route("gnome", &gnome_manual(&[http, unset, socks]), URL).unwrap(),
        ["http://a.example:8080"],
        "with no HTTPS proxy set, HTTPS takes the HTTP proxy before the SOCKS proxy"
    );
    assert_eq!(
        desktop_route("gnome", &gnome_manual(&[http, unset]), URL).unwrap(),
        ["http://a.example:8080"]
    );
    // An empty host is not set, whatever its port says.
    assert_eq!(
        desktop_route("gnome", &gnome_manual(&[http, ("https", "", "8443")]), URL).unwrap(),
        ["http://a.example:8080"]
    );
    assert_eq!(
        desktop_route(
            "gnome",
            &gnome_manual(&[("http", "", "0"), unset, socks]),
            URL
        )
        .unwrap(),
        ["socks5h://s.example:1080"]
    );
    // HTTP: the HTTP proxy, then the SOCKS proxy; never the HTTPS proxy.
    let https = ("https", "b.example", "8443");
    assert_eq!(
        desktop_route("gnome", &gnome_manual(&[http, https, socks]), HTTP_URL).unwrap(),
        ["http://a.example:8080"]
    );
    assert_eq!(
        desktop_route(
            "gnome",
            &gnome_manual(&[("http", "", "0"), https, socks]),
            HTTP_URL
        )
        .unwrap(),
        ["socks5h://s.example:1080"]
    );
}

#[test]
fn kde_takes_the_proxy_for_the_scheme_then_the_socks_proxy() {
    let both = kde_manual(&[
        "httpProxy=http://a.example 8080",
        "httpsProxy=http://b.example 8443",
        "socksProxy=socks://s.example 1080",
    ]);
    assert_eq!(
        desktop_route("kde", &both, URL).unwrap(),
        ["http://b.example:8443"]
    );
    assert_eq!(
        desktop_route("kde", &both, HTTP_URL).unwrap(),
        ["http://a.example:8080"]
    );
    let http_and_socks = kde_manual(&[
        "httpProxy=http://a.example 8080",
        "httpsProxy=",
        "socksProxy=socks://s.example 1080",
    ]);
    assert_eq!(
        desktop_route("kde", &http_and_socks, URL).unwrap(),
        ["socks5h://s.example:1080"],
        "on KDE an HTTPS request never takes the HTTP proxy"
    );
}

#[test]
fn a_proxy_that_is_set_but_invalid_refuses_the_request() {
    // GNOME: a port out of range, and a host that cannot be parsed.
    for https in [
        ("https", "proxy.example", "999999"),
        ("https", "bad host", "8443"),
    ] {
        assert_refused("gnome-invalid-https", "gnome", &gnome_manual(&[https]), URL);
        // The first proxy that is set applies: a valid HTTP proxy after an
        // invalid HTTPS proxy is not a fallback.
        assert_refused(
            "gnome-invalid-https-valid-http",
            "gnome",
            &gnome_manual(&[("http", "a.example", "8080"), https]),
            URL,
        );
    }
    assert_refused(
        "gnome-invalid-http",
        "gnome",
        &gnome_manual(&[("http", "proxy.example", "999999")]),
        HTTP_URL,
    );
    // KDE: a port out of range, and a scheme that is no proxy.
    for https in [
        "httpsProxy=http://proxy.example:999999",
        "httpsProxy=http://proxy.example 999999",
        "httpsProxy=ftp://proxy.example 8080",
    ] {
        assert_refused("kde-invalid-https", "kde", &kde_manual(&[https]), URL);
        assert_refused(
            "kde-invalid-https-valid-http",
            "kde",
            &kde_manual(&["httpProxy=http://a.example 8080", https]),
            URL,
        );
    }
}

#[test]
fn an_invalid_proxy_is_not_skipped_for_a_later_valid_one() {
    let socks = ("socks", "s.example", "1080");
    for (name, proxies, url) in [
        (
            "gnome-invalid-https-valid-socks",
            [("https", "proxy.example", "999999"), socks],
            URL,
        ),
        (
            "gnome-unparsable-https-host-valid-socks",
            [("https", "bad host", "8443"), socks],
            URL,
        ),
        (
            "gnome-invalid-http-valid-socks",
            [("http", "proxy.example", "999999"), socks],
            HTTP_URL,
        ),
    ] {
        assert_refused(name, "gnome", &gnome_manual(&proxies), url);
    }
    // HTTPS with no HTTPS proxy set and an invalid HTTP proxy: the HTTP proxy
    // is the first one set, and it is invalid.
    assert_refused(
        "gnome-https-unset-invalid-http-valid-socks",
        "gnome",
        &gnome_manual(&[
            ("https", "", "0"),
            ("http", "proxy.example", "999999"),
            socks,
        ]),
        URL,
    );
    for (name, line, url) in [
        (
            "kde-invalid-https-valid-socks",
            "httpsProxy=http://proxy.example:999999",
            URL,
        ),
        (
            "kde-invalid-scheme-valid-socks",
            "httpsProxy=ftp://proxy.example 8080",
            URL,
        ),
        (
            "kde-invalid-http-valid-socks",
            "httpProxy=http://proxy.example 999999",
            HTTP_URL,
        ),
    ] {
        assert_refused(
            name,
            "kde",
            &kde_manual(&[line, "socksProxy=socks://s.example 1080"]),
            url,
        );
    }
}

#[test]
fn a_host_with_an_empty_or_zero_port_is_set_but_invalid() {
    let socks = ("socks", "s.example", "1080");
    for (name, proxies, url) in [
        (
            "gnome-https-host-port-0",
            vec![("https", "proxy.example", "0")],
            URL,
        ),
        (
            "gnome-https-host-port-0-valid-http-and-socks",
            vec![
                ("https", "proxy.example", "0"),
                ("http", "a.example", "8080"),
                socks,
            ],
            URL,
        ),
        (
            "gnome-https-host-no-port-valid-socks",
            vec![("https", "proxy.example", ""), socks],
            URL,
        ),
        (
            "gnome-http-host-port-0-valid-socks",
            vec![("http", "proxy.example", "0"), socks],
            HTTP_URL,
        ),
        (
            "gnome-socks-host-port-0",
            vec![("socks", "s.example", "0")],
            URL,
        ),
    ] {
        assert_refused(name, "gnome", &gnome_manual(&proxies), url);
    }
    for (name, lines, url) in [
        (
            "kde-https-host-port-0",
            vec!["httpsProxy=http://proxy.example 0"],
            URL,
        ),
        (
            "kde-https-host-port-0-valid-socks",
            vec![
                "httpsProxy=http://proxy.example 0",
                "socksProxy=socks://s.example 1080",
            ],
            URL,
        ),
        (
            "kde-http-host-port-0",
            vec!["httpProxy=http://proxy.example:0"],
            HTTP_URL,
        ),
    ] {
        assert_refused(name, "kde", &kde_manual(&lines), url);
    }
}

// A port that is its scheme's default is a port like any other: set and valid.
#[test]
fn a_proxy_on_its_schemes_default_port_is_set_and_valid() {
    assert_eq!(
        desktop_route(
            "gnome",
            &gnome_manual(&[("http", "a.example", "80"), ("https", "b.example", "80")]),
            HTTP_URL
        )
        .unwrap(),
        ["http://a.example"]
    );
    assert_eq!(
        desktop_route(
            "gnome",
            &gnome_manual(&[("http", "a.example", "80"), ("https", "b.example", "80")]),
            URL
        )
        .unwrap(),
        ["http://b.example"]
    );
    let kde = kde_manual(&[
        "httpProxy=http://a.example 80",
        "httpsProxy=https://b.example 443",
    ]);
    assert_eq!(
        desktop_route("kde", &kde, HTTP_URL).unwrap(),
        ["http://a.example"]
    );
    assert_eq!(
        desktop_route("kde", &kde, URL).unwrap(),
        ["https://b.example"]
    );
}

// A KDE proxy URL without a port uses its scheme's default port, as before
// this change: `http://proxy.example` is the proxy on port 80. A route is a
// URL, and a URL leaves its scheme's default port out, so port 80 reads
// `http://proxy.example`, the same route as the value with `80` written.
#[test]
fn a_kde_proxy_url_without_a_port_uses_port_80() {
    for (name, lines, with_port_80, url) in [
        (
            "kde-https-host-no-port",
            vec!["httpsProxy=http://proxy.example"],
            vec!["httpsProxy=http://proxy.example 80"],
            URL,
        ),
        // The HTTPS proxy is set and valid: it wins over the SOCKS proxy.
        (
            "kde-https-host-no-port-valid-socks",
            vec![
                "httpsProxy=http://proxy.example",
                "socksProxy=socks://s.example 1080",
            ],
            vec![
                "httpsProxy=http://proxy.example:80",
                "socksProxy=socks://s.example 1080",
            ],
            URL,
        ),
        (
            "kde-http-host-no-port",
            vec!["httpProxy=http://proxy.example"],
            vec!["httpProxy=http://proxy.example 80"],
            HTTP_URL,
        ),
    ] {
        let route = desktop_route("kde", &kde_manual(&lines), url);
        assert_eq!(
            route.as_deref(),
            Ok(&[String::from("http://proxy.example")][..]),
            "{name}: a KDE proxy URL without a port is the proxy on port 80"
        );
        assert_eq!(
            route,
            desktop_route("kde", &kde_manual(&with_port_80), url),
            "{name}: the same route as with port 80 written"
        );
    }
}

#[test]
fn the_bypass_list_still_sends_a_listed_host_direct() {
    // With a proxy set, with none set, and on both desktops.
    for (kind, text) in [
        ("gnome", GNOME_SAME_PROXY),
        ("gnome", GNOME_HTTPS_ONLY),
        (
            "gnome",
            include_str!("fixtures/proxy/gnome-manual-unset.txt"),
        ),
        ("kde", KDE),
        (
            "kde",
            "[Proxy Settings]\nProxyType=1\nNoProxyFor=localhost,intranet.example,.intranet.example\n",
        ),
    ] {
        for url in ["https://intranet.example/", "http://intranet.example/"] {
            assert_eq!(
                desktop_route(kind, text, url).unwrap(),
                ["DIRECT"],
                "{kind}: {url} is on the bypass list"
            );
        }
    }
}

// YARD#140, review 1: the KDE file's byte-order mark, its `[$…]` markers, and
// the format of a proxy value.

/// The text of the cause "`kioslaverc` cannot be read", as the settings
/// source gives it for a file that exists and cannot be read.
fn unreadable_settings_text() -> String {
    yard_http::desktop_source_for_tests(
        "KDE",
        false,
        yard_http::KdeFile::Unreadable,
        yard_http::GsettingsRun::ProgramMissing,
    )
    .expect_err("an unreadable kioslaverc fails closed")
}

// Fails before the fix: the mark hides `[Proxy Settings]`, so the file reads
// as one without `ProxyType` and both requests go direct.
#[test]
fn a_kde_file_may_start_with_a_byte_order_mark() {
    let mut failures = Vec::new();
    let manual = "\u{feff}[Proxy Settings]\nProxyType=1\nhttpProxy=http://proxy.example 8080\nhttpsProxy=http://proxy.example 8443\n";
    for (url, expected) in [
        (URL, "http://proxy.example:8443"),
        (HTTP_URL, "http://proxy.example:8080"),
    ] {
        let result = desktop_route("kde", manual, url);
        if result.as_deref() != Ok(&[String::from(expected)][..]) {
            failures.push(format!(
                "manual ({url}): expected {expected}, got {result:?}"
            ));
        }
    }
    // A PAC file is refused as without the mark, never sent direct.
    let pac =
        "\u{feff}[Proxy Settings]\nProxyType=2\nProxy Config Script=http://pac.example/proxy.pac\n";
    for url in [URL, HTTP_URL] {
        let without_mark = desktop_route("kde", pac.trim_start_matches('\u{feff}'), url);
        let error = without_mark
            .as_ref()
            .expect_err("a KDE PAC file fails closed");
        assert!(error.to_ascii_lowercase().contains("pac"), "{error:?}");
        let result = desktop_route("kde", pac, url);
        if result != without_mark {
            failures.push(format!(
                "pac ({url}): expected the PAC refusal, got {result:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "a byte-order mark before `[Proxy Settings]` does not hide the section:\n{}",
        failures.join("\n")
    );
}

// Fails before the fix: a section or a key with `[$i]` is compared by its
// whole text, is not found, and the request goes direct.
#[test]
fn kde_immutable_markers_are_read_as_if_absent() {
    let mut failures = Vec::new();
    for (name, text, url, expected) in [
        (
            "section",
            "[Proxy Settings][$i]\nProxyType=1\nhttpsProxy=http://proxy.example 8443\n",
            URL,
            "http://proxy.example:8443",
        ),
        (
            "proxy-type",
            "[Proxy Settings]\nProxyType[$i]=1\nhttpsProxy=http://proxy.example 8443\n",
            URL,
            "http://proxy.example:8443",
        ),
        (
            "https-proxy",
            "[Proxy Settings]\nProxyType=1\nhttpsProxy[$i]=http://proxy.example 8443\n",
            URL,
            "http://proxy.example:8443",
        ),
        (
            "http-proxy",
            "[Proxy Settings]\nProxyType=1\nhttpProxy[$i]=http://proxy.example 8080\n",
            HTTP_URL,
            "http://proxy.example:8080",
        ),
        (
            "socks-proxy",
            "[Proxy Settings]\nProxyType=1\nsocksProxy[$i]=socks://proxy.example 1080\n",
            URL,
            "socks5h://proxy.example:1080",
        ),
        (
            "section-and-keys",
            "[Proxy Settings][$i]\nProxyType[$i]=1\nhttpsProxy[$i]=http://proxy.example 8443\n",
            URL,
            "http://proxy.example:8443",
        ),
        // The bypass list is a key like the others.
        (
            "no-proxy-for",
            "[Proxy Settings]\nProxyType=1\nhttpsProxy=http://proxy.example 8443\nNoProxyFor[$i]=service.example\n",
            URL,
            "DIRECT",
        ),
    ] {
        let result = desktop_route("kde", text, url);
        if result.as_deref() != Ok(&[String::from(expected)][..]) {
            failures.push(format!("{name}: expected {expected}, got {result:?}"));
        }
    }
    // An immutable PAC mode is a PAC mode: refused, never direct.
    for (name, text) in [
        (
            "pac-proxy-type",
            "[Proxy Settings]\nProxyType[$i]=2\nProxy Config Script=http://pac.example/proxy.pac\n",
        ),
        (
            "pac-section",
            "[Proxy Settings][$i]\nProxyType=2\nProxy Config Script=http://pac.example/proxy.pac\n",
        ),
    ] {
        match desktop_route("kde", text, URL) {
            Err(error) if error.to_ascii_lowercase().contains("pac") => {}
            result => failures.push(format!("{name}: expected the PAC refusal, got {result:?}")),
        }
    }
    assert!(
        failures.is_empty(),
        "`[$i]` on the section or a key is read as if absent:\n{}",
        failures.join("\n")
    );
}

// Fails before the fix: the key with its marker is not found, so no proxy is
// set and the request goes direct.
#[test]
fn another_marker_on_a_kde_proxy_key_makes_the_file_unreadable() {
    let unreadable = unreadable_settings_text();
    let mut failures = Vec::new();
    for (name, line) in [
        ("https-proxy", "httpsProxy[$e]=http://proxy.example 8443"),
        (
            "locale-then-marker",
            "httpsProxy[en][$e]=http://proxy.example 8443",
        ),
        (
            "marker-then-locale",
            "httpsProxy[$e][en]=http://proxy.example 8443",
        ),
        ("locale-only", "httpsProxy[en]=http://proxy.example 8443"),
        ("http-proxy", "httpProxy[$e]=http://proxy.example 8080"),
        ("socks-proxy", "socksProxy[$e]=socks://proxy.example 1080"),
    ] {
        // The file is unreadable, whichever proxy the request would take.
        for url in [URL, HTTP_URL] {
            let result = desktop_route("kde", &kde_manual(&[line]), url);
            if result.as_ref() != Err(&unreadable) {
                failures.push(format!("{name} ({url}): {result:?}"));
            }
        }
    }
    // A proxy that is set and valid beside it does not make the file readable.
    let result = desktop_route(
        "kde",
        &kde_manual(&[
            "httpsProxy[$e]=http://proxy.example 8443",
            "socksProxy=socks://s.example 1080",
        ]),
        URL,
    );
    if result.as_ref() != Err(&unreadable) {
        failures.push(format!("https-proxy-valid-socks: {result:?}"));
    }
    assert!(
        failures.is_empty(),
        "a bracketed suffix other than `[$i]` on a proxy key fails closed with {unreadable:?}:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_commented_kde_proxy_with_an_unsupported_marker_is_ignored() {
    let text = kde_manual(&[
        "httpsProxy=http://proxy.example 8080",
        "# httpsProxy[$e]=http://old.example 8443",
    ]);
    assert_eq!(
        desktop_route("kde", &text, URL),
        Ok(vec![String::from("http://proxy.example:8080")])
    );
}

#[test]
fn kde_ignores_spaces_around_the_equals_sign() {
    let lines = [
        "httpsProxy= http://proxy.example 8080",
        "httpsProxy = http://proxy.example 8080",
    ];
    let routes = lines.map(|line| desktop_route("kde", &kde_manual(&[line]), URL));
    let expected = Ok(vec![String::from("http://proxy.example:8080")]);
    assert_eq!(routes, [expected.clone(), expected], "{lines:?}");
}

/// KDE manual settings with `value` as the HTTPS proxy and as the HTTP proxy,
/// each with a request that takes it.
fn kde_proxy_values(value: &str) -> [(String, &'static str); 2] {
    [
        (kde_manual(&[&format!("httpsProxy={value}")]), URL),
        (kde_manual(&[&format!("httpProxy={value}")]), HTTP_URL),
    ]
}

// Fails before the fix: every space becomes a colon, so a path swallows the
// port (`http://proxy.example/ 0` is used on port 80), and a tab joins the
// port to the host name (`proxy.example8443`). The rows the code refuses
// already are named in the test's handoff.
#[test]
fn a_kde_proxy_value_is_a_url_then_one_space_and_a_port_of_digits() {
    let mut failures = Vec::new();
    for value in [
        // A path after the host, with a port the URL would refuse.
        "http://proxy.example/ 0",
        "http://proxy.example/ 65536",
        "http://proxy.example/path 8080",
        // A port out of range.
        "http://proxy.example 65536",
        // A tab is not the one space.
        "http://proxy.example\t8443",
        // A second value, and a second space.
        "http://proxy.example 8080 9090",
        "http://proxy.example  8080",
        " http://proxy.example  8080",
    ] {
        for (text, url) in kde_proxy_values(value) {
            match desktop_route("kde", &text, url) {
                Err(error) if error.to_ascii_lowercase().contains("invalid") => {}
                result => failures.push(format!("{value:?} ({url}): {result:?}")),
            }
            // Set but invalid: a valid SOCKS proxy after it is no fallback.
            let with_socks = format!("{text}socksProxy=socks://s.example 1080\n");
            if let Ok(routes) = desktop_route("kde", &with_socks, url) {
                failures.push(format!("{value:?} with a SOCKS proxy ({url}): {routes:?}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a KDE proxy value that is not a URL and one optional port is set but invalid:\n{}",
        failures.join("\n")
    );
}

// Guard: passes before the fix. The two ways to write a port stay valid.
#[test]
fn a_kde_proxy_value_with_its_port_after_a_space_or_a_colon_is_used() {
    for value in ["http://proxy.example 8080", "http://proxy.example:8080"] {
        for (text, url) in kde_proxy_values(value) {
            assert_eq!(
                desktop_route("kde", &text, url).as_deref(),
                Ok(&[String::from("http://proxy.example:8080")][..]),
                "{value:?} is the proxy on port 8080 ({url})"
            );
        }
    }
}

// Fails before the fix: `http://proxy.example/ 8080` is used on port 80.
// Whether a lone `/` after the host counts as a path is the lead's to say
// (see the handoff), so both readings pass: refused, or used on 8080. The
// port after the space is never dropped.
#[test]
fn a_slash_after_the_host_never_swallows_a_kde_port() {
    for (text, url) in kde_proxy_values("http://proxy.example/ 8080") {
        let result = desktop_route("kde", &text, url);
        assert!(
            match &result {
                Ok(routes) => routes == &["http://proxy.example:8080"],
                Err(error) => error.to_ascii_lowercase().contains("invalid"),
            },
            "refused as invalid, or used on port 8080, never on another port ({url}): {result:?}"
        );
    }
}
