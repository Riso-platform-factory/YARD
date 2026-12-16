//! Portable Windows decisions followed by the real production route normalizer.
#![cfg(feature = "test-support")]

use yard_http::{WindowsIeConfig, WindowsProxyAnswer};

type AutoResult = Option<Result<WindowsProxyAnswer, u32>>;
type RouteResult = Result<Vec<String>, String>;

const AUTODETECTION_FAILED: u32 = 12180;
const UNABLE_TO_DOWNLOAD_SCRIPT: u32 = 12167;
const BAD_AUTO_PROXY_SCRIPT: u32 = 12166;
const TIMEOUT: u32 = 12002;
const URL: &str = "http://service.example/items";

fn config(auto_detect: bool, manual: bool) -> WindowsIeConfig {
    WindowsIeConfig {
        auto_detect,
        pac_url: None,
        proxy: manual.then(|| "manual.example:8080".into()),
        bypass: "<local>;127.0.0.1;*.internal.example".into(),
    }
}

// Inject discovery only; both routing stages run their production implementations.
fn decide(
    ie: Option<WindowsIeConfig>,
    auto_result: AutoResult,
    machine: Option<WindowsProxyAnswer>,
    url: &str,
) -> RouteResult {
    let answer = yard_http::windows_proxy_decision_for_tests(ie, auto_result, machine, url);
    match answer {
        Ok(routes) => {
            let routes: Vec<_> = routes.iter().map(String::as_str).collect();
            yard_http::proxy_routes_for_tests(None, &[], None, Some(Ok(&routes)), url)
        }
        Err(error) => yard_http::proxy_routes_for_tests(None, &[], None, Some(Err(&error)), url),
    }
}

fn resolve(ie: WindowsIeConfig, auto_result: AutoResult, url: &str) -> RouteResult {
    decide(Some(ie), auto_result, None, url)
}

#[test]
fn missing_wpad_script_without_manual_proxy_is_direct() {
    for url in [URL, "http://127.0.0.1:49152/items"] {
        assert_eq!(
            resolve(config(true, false), Some(Err(AUTODETECTION_FAILED)), url).unwrap(),
            ["DIRECT"],
            "{url}"
        );
    }
}

#[test]
fn missing_wpad_script_falls_back_to_manual_proxy_and_its_bypass_list() {
    for (url, expected) in [
        (URL, "http://manual.example:8080"),
        ("http://127.0.0.1:49152/items", "DIRECT"),
        ("http://printer/items", "DIRECT"),
        ("http://api.internal.example/items", "DIRECT"),
    ] {
        assert_eq!(
            resolve(config(true, true), Some(Err(AUTODETECTION_FAILED)), url).unwrap(),
            [expected],
            "{url}"
        );
    }
}

#[test]
fn explicit_pac_failures_stay_closed_even_with_manual_or_machine_fallbacks() {
    for auto_detect in [false, true] {
        for code in [
            AUTODETECTION_FAILED,
            UNABLE_TO_DOWNLOAD_SCRIPT,
            BAD_AUTO_PROXY_SCRIPT,
            TIMEOUT,
            5,
        ] {
            let mut ie = config(auto_detect, true);
            ie.pac_url = Some("http://pac.example/proxy.pac".into());
            // Even a loopback bypass must not turn an explicit PAC failure
            // into a successful manual or DIRECT route.
            let result = decide(
                Some(ie),
                Some(Err(code)),
                Some(WindowsProxyAnswer::NoProxy),
                "http://127.0.0.1:49152/items",
            );
            assert!(
                result.is_err(),
                "autodetect={auto_detect}, code={code}: {result:?}"
            );
        }
    }
}

#[test]
fn autodetect_errors_other_than_no_script_stay_closed() {
    for code in [UNABLE_TO_DOWNLOAD_SCRIPT, BAD_AUTO_PROXY_SCRIPT, TIMEOUT] {
        let result = resolve(config(true, true), Some(Err(code)), URL);
        assert!(result.is_err(), "code={code}: {result:?}");
    }
}

#[test]
fn unavailable_user_profile_uses_machine_no_proxy() {
    assert_eq!(
        decide(None, None, Some(WindowsProxyAnswer::NoProxy), URL).unwrap(),
        ["DIRECT"]
    );
}

#[test]
fn unavailable_user_profile_uses_machine_proxy_and_bypass() {
    for (url, expected) in [
        (URL, "http://machine.example:8081"),
        ("http://127.0.0.1:49152/items", "DIRECT"),
        ("http://printer/items", "DIRECT"),
        ("http://api.internal.example/items", "DIRECT"),
    ] {
        let machine = WindowsProxyAnswer::Named {
            proxy: "machine.example:8081".into(),
            bypass: "<local>;127.0.0.1;*.internal.example".into(),
        };
        assert_eq!(
            decide(None, None, Some(machine), url).unwrap(),
            [expected],
            "{url}"
        );
    }
}

#[test]
fn user_configuration_takes_precedence_over_machine_configuration() {
    for (manual, expected) in [(false, "DIRECT"), (true, "http://manual.example:8080")] {
        assert_eq!(
            decide(
                Some(config(false, manual)),
                None,
                Some(WindowsProxyAnswer::Named {
                    proxy: "machine.example:8081".into(),
                    bypass: String::new(),
                }),
                URL,
            )
            .unwrap(),
            [expected]
        );
    }
}

#[test]
fn successful_winhttp_no_proxy_is_direct_even_with_manual_proxy() {
    let mut ie = config(true, true);
    ie.pac_url = Some("http://pac.example/proxy.pac".into());
    assert_eq!(
        resolve(ie, Some(Ok(WindowsProxyAnswer::NoProxy)), URL).unwrap(),
        ["DIRECT"]
    );
}

#[test]
fn successful_auto_proxy_answer_takes_precedence_over_manual_proxy() {
    assert_eq!(
        resolve(
            config(true, true),
            Some(Ok(WindowsProxyAnswer::Named {
                proxy: "http=auto.example:8082;https=secure.example:8083".into(),
                bypass: String::new(),
            })),
            URL,
        )
        .unwrap(),
        ["http://auto.example:8082"]
    );
}

#[test]
fn autodetect_off_without_manual_proxy_is_direct() {
    assert_eq!(
        resolve(config(false, false), None, URL).unwrap(),
        ["DIRECT"]
    );
}

#[derive(Clone, Copy, Debug)]
enum Source {
    Manual,
    MissingWpad,
    Machine,
    Automatic,
}

const SOURCES: [Source; 4] = [
    Source::Manual,
    Source::MissingWpad,
    Source::Machine,
    Source::Automatic,
];

fn named_routes(source: Source, proxy: &str, bypass: &str, url: &str) -> RouteResult {
    let named = || WindowsProxyAnswer::Named {
        proxy: proxy.into(),
        bypass: bypass.into(),
    };
    match source {
        Source::Manual | Source::MissingWpad => {
            let mut ie = config(matches!(source, Source::MissingWpad), true);
            ie.proxy = Some(proxy.into());
            ie.bypass = bypass.into();
            let automatic = ie.auto_detect.then_some(Err(AUTODETECTION_FAILED));
            resolve(ie, automatic, url)
        }
        Source::Machine => decide(None, None, Some(named()), url),
        Source::Automatic => resolve(config(true, true), Some(Ok(named())), url),
    }
}

fn assert_named_route(bypass: &str, url: &str, expected: &str) {
    for source in SOURCES {
        assert_eq!(
            named_routes(source, "manual.example:8080", bypass, url).unwrap(),
            [expected],
            "source={source:?}, bypass={bypass:?}, url={url}"
        );
    }
}

#[test]
fn exact_windows_bypass_name_does_not_include_subdomains() {
    assert_named_route("service.example", URL, "DIRECT");
    assert_named_route(
        "service.example",
        "http://child.service.example/items",
        "http://manual.example:8080",
    );
}

#[test]
fn wildcard_windows_bypass_name_does_not_include_apex() {
    assert_named_route("*.example", "http://a.example/items", "DIRECT");
    assert_named_route(
        "*.example",
        "http://example/items",
        "http://manual.example:8080",
    );
}

#[test]
fn windows_bypass_names_match_case_insensitively() {
    assert_named_route("SERVICE.EXAMPLE", URL, "DIRECT");
    assert_named_route("*.EXAMPLE", "http://A.ExAmPlE/items", "DIRECT");
    assert_named_route(
        "SERVICE.EXAMPLE",
        "http://CHILD.Service.Example/items",
        "http://manual.example:8080",
    );
}

#[test]
fn valid_scheme_specific_map_without_destination_scheme_is_direct() {
    for source in SOURCES {
        for (proxy, url) in [
            ("http=manual.example:8080", "https://service.example/items"),
            ("https=secure.example:8443", URL),
        ] {
            assert_eq!(
                named_routes(source, proxy, "", url).unwrap(),
                ["DIRECT"],
                "source={source:?}, proxy={proxy}, url={url}"
            );
        }
    }
}

#[test]
fn matching_scheme_specific_entries_still_use_the_proxy() {
    for source in SOURCES {
        for (proxy, url, expected) in [
            (
                "http=manual.example:8080",
                URL,
                "http://manual.example:8080",
            ),
            (
                "https=secure.example:8443",
                "https://service.example/items",
                "http://secure.example:8443",
            ),
        ] {
            assert_eq!(
                named_routes(source, proxy, "", url).unwrap(),
                [expected],
                "source={source:?}, proxy={proxy}, url={url}"
            );
        }
    }
}

#[test]
fn valid_ftp_map_entry_preserves_http_and_https_routes() {
    for proxy in [
        "http=manual.example:8080;https=secure.example:8443;ftp=ftp.example:21",
        "http=manual.example:8080;https=secure.example:8443;ftp=ftp://ftp.example:21",
    ] {
        for source in SOURCES {
            for (url, expected) in [
                (URL, "http://manual.example:8080"),
                (
                    "https://service.example/items",
                    "http://secure.example:8443",
                ),
            ] {
                assert_eq!(
                    named_routes(source, proxy, "", url),
                    Ok(vec![expected.to_owned()]),
                    "source={source:?}, proxy={proxy}, url={url}"
                );
            }
        }
    }
}

#[test]
fn malformed_ftp_map_entries_stay_closed_even_with_matching_bypass() {
    for entry in [
        "ftp=",
        "ftp=ftp://",
        "ftp=://",
        "ftp=ftp.example:bad",
        "ftp=ftp://ftp.example:bad",
        "ftp=ftp.example:65536",
        "ftp=ftp://ftp.example:65536",
        "ftp=ftp://ftp.example:21/unexpected-path",
        "=ftp://ftp.example:21",
        "1ftp=ftp.example:21",
        "ft@p=ftp.example:21",
    ] {
        // Invalid entries must fail before bypass, whether they precede or
        // follow otherwise valid routes for the destination.
        for proxy in [
            format!("{entry};http=manual.example:8080;https=secure.example:8443"),
            format!("http=manual.example:8080;https=secure.example:8443;{entry}"),
        ] {
            for source in SOURCES {
                for bypass in ["", "*", "<local>;127.0.0.1"] {
                    for url in [
                        URL,
                        "https://service.example/items",
                        "http://127.0.0.1/items",
                    ] {
                        let result = named_routes(source, &proxy, bypass, url);
                        assert!(
                            result.is_err(),
                            "source={source:?}, proxy={proxy:?}, bypass={bypass:?}, url={url}: {result:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn empty_or_malformed_named_answers_stay_closed() {
    for source in SOURCES {
        for proxy in [
            "",
            " ; \t ",
            "http=",
            "https=",
            "http=://",
            "https=://",
            "http=manual.example:bad",
            "https=secure.example:bad",
            "http=manual.example:8080;https=",
            "http=manual.example:8080;https=secure.example:bad",
            "http=;https=secure.example:8443",
            "http=manual.example:bad;https=secure.example:8443",
        ] {
            // Validate even an unmatched scheme: malformed is different from
            // a valid map deliberately leaving a destination unconfigured.
            for url in [URL, "https://service.example/items"] {
                let result = named_routes(source, proxy, "", url);
                assert!(
                    result.is_err(),
                    "source={source:?}, proxy={proxy:?}, url={url}: {result:?}"
                );
            }
        }
    }
}

#[test]
fn semicolons_and_whitespace_equally_separate_windows_bypass_entries() {
    for bypass in [
        "localhost;127.0.0.1;<local>;*.internal.example",
        "localhost 127.0.0.1 <local> *.internal.example",
        "localhost\t127.0.0.1\r\n<local>\n*.internal.example",
        " localhost;\t127.0.0.1 ; <local>\n*.internal.example; ",
    ] {
        for url in [
            "http://localhost/items",
            "http://127.0.0.1:49152/items",
            "http://printer/items",
            "http://api.internal.example/items",
        ] {
            assert_named_route(bypass, url, "DIRECT");
        }
        assert_named_route(bypass, URL, "http://manual.example:8080");
    }
}

#[test]
fn all_hosts_wildcard_also_bypasses_ip_destinations() {
    for url in [
        URL,
        "http://127.0.0.1:49152/items",
        "http://192.0.2.10/items",
        "http://[::1]:49152/items",
        "http://[2001:db8::10]/items",
    ] {
        assert_named_route("*", url, "DIRECT");
    }
}

#[test]
fn explicit_ipv4_and_ipv6_loopback_exclusions_match() {
    assert_named_route("127.0.0.1", "http://127.0.0.1:49152/items", "DIRECT");
    assert_named_route("::1", "http://[::1]:49152/items", "DIRECT");
    assert_named_route("127.0.0.1;::1", URL, "http://manual.example:8080");
}

#[test]
fn expanded_ipv6_exclusions_match_canonical_destination_addresses() {
    for (expanded, canonical) in [
        ("0:0:0:0:0:0:0:1", "::1"),
        ("2001:0db8:0000:0000:0000:0000:0000:0010", "2001:db8::10"),
    ] {
        let canonical_url = format!("http://[{canonical}]:49152/items");
        let expanded_url = format!("http://[{expanded}]:49152/items");
        assert_named_route(canonical, &canonical_url, "DIRECT");
        assert_named_route(expanded, &canonical_url, "DIRECT");
        assert_named_route(canonical, &expanded_url, "DIRECT");
        assert_named_route(expanded, &expanded_url, "DIRECT");
        assert_named_route(
            expanded,
            "http://[2001:db8::11]:49152/items",
            "http://manual.example:8080",
        );
    }
}

#[test]
fn bracketed_ipv6_exclusions_match_destination_addresses() {
    for (bypass, url) in [
        ("[::1]", "http://[::1]:49152/items"),
        ("[0:0:0:0:0:0:0:1]", "http://[::1]:49152/items"),
        ("[2001:db8::10]", "http://[2001:db8::10]:49152/items"),
        (
            "[2001:0db8:0000:0000:0000:0000:0000:0010]",
            "http://[2001:db8::10]:49152/items",
        ),
    ] {
        assert_named_route(bypass, url, "DIRECT");
        assert_named_route(
            bypass,
            "http://[2001:db8::11]:49152/items",
            "http://manual.example:8080",
        );
    }
}

#[test]
fn wildcard_ip_exclusions_match_only_the_configured_pattern() {
    assert_named_route("127.*", "http://127.0.0.1:49152/items", "DIRECT");
    assert_named_route(
        "127.*",
        "http://192.0.2.10/items",
        "http://manual.example:8080",
    );
}

#[test]
fn local_bypass_is_a_whole_token_for_short_hostnames() {
    assert_named_route("<local>", "http://printer/items", "DIRECT");
    assert_named_route("<local>", URL, "http://manual.example:8080");
    assert_named_route(
        "prefix<local>suffix",
        "http://printer/items",
        "http://manual.example:8080",
    );
}

#[test]
fn proxy_uri_schemes_and_bare_addresses_reach_the_correct_endpoint() {
    for source in SOURCES {
        for (proxy, url, expected) in [
            ("manual.example:8080", URL, "http://manual.example:8080"),
            (
                "http://manual.example:8080",
                URL,
                "http://manual.example:8080",
            ),
            (
                "http=http://manual.example:8080",
                URL,
                "http://manual.example:8080",
            ),
            (
                "https=https://secure.example:443",
                "https://service.example/items",
                "https://secure.example",
            ),
            (
                "http=http://manual.example:8080;https=https://secure.example:443",
                "https://service.example/items",
                "https://secure.example",
            ),
        ] {
            // Exact normalized URLs also pin the host: a route to host "http"
            // or "https" with the real endpoint in its path must fail here.
            assert_eq!(
                named_routes(source, proxy, "", url).unwrap(),
                [expected],
                "source={source:?}, proxy={proxy}, url={url}"
            );
        }
    }
}
