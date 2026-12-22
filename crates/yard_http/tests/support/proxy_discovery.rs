#![allow(dead_code)]

pub type OsAnswer<'a> = Option<Result<&'a [&'a str], &'a str>>;
pub type RouteResult = Result<Vec<String>, String>;
pub type DesktopSettings<'a> = Option<(&'a str, &'a str)>;

pub const URL: &str = "https://service.example/document";

pub struct FailedResolution {
    pub name: &'static str,
    pub desktop: DesktopSettings<'static>,
    pub os_answer: OsAnswer<'static>,
    pub cause_words: &'static [&'static str],
}

pub fn failed_resolutions() -> Vec<FailedResolution> {
    vec![
        FailedResolution {
            name: "gnome-auto",
            desktop: Some(("gnome", include_str!("../fixtures/proxy/gnome-pac.txt"))),
            os_answer: None,
            cause_words: &["pac"],
        },
        FailedResolution {
            name: "kde-pac",
            desktop: Some((
                "kde",
                "[Proxy Settings]\nProxyType=2\nProxy Config Script=http://pac.example/proxy.pac\n",
            )),
            os_answer: None,
            cause_words: &["pac"],
        },
        FailedResolution {
            name: "kde-wpad",
            desktop: Some(("kde", "[Proxy Settings]\nProxyType=3\n")),
            os_answer: None,
            cause_words: &["wpad"],
        },
        FailedResolution {
            name: "gnome-invalid-port",
            desktop: Some((
                "gnome",
                "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.https host 'proxy.example'\norg.gnome.system.proxy.https port 999999\n",
            )),
            os_answer: None,
            cause_words: &["invalid", "port"],
        },
        FailedResolution {
            name: "kde-invalid-port",
            desktop: Some((
                "kde",
                "[Proxy Settings]\nProxyType=1\nhttpsProxy=http://proxy.example:999999\n",
            )),
            os_answer: None,
            cause_words: &["invalid", "port"],
        },
        FailedResolution {
            name: "empty-os-answer",
            desktop: None,
            os_answer: Some(Ok(&[])),
            cause_words: &["empty"],
        },
        FailedResolution {
            name: "failed-os-answer",
            desktop: None,
            os_answer: Some(Err("OS proxy settings unavailable")),
            cause_words: &["unavailable", "failed"],
        },
    ]
}

// Assumed seam contract: absent configuration, an OS answer (even empty), and
// discovery failure are distinct inputs; failures return Err rather than DIRECT.
pub fn resolve(
    setting: Option<&str>,
    environment: &[(&str, &str)],
    desktop: DesktopSettings<'_>,
    os_answer: OsAnswer<'_>,
) -> RouteResult {
    yard_http::proxy_routes_for_tests(setting, environment, desktop, os_answer, URL)
}

// YARD#140: desktop settings that set no proxy for the request go direct.

pub const HTTP_URL: &str = "http://service.example/document";

/// Desktop settings and a destination that must resolve to `DIRECT`, with no
/// `WARN`.
pub struct DirectResolution {
    pub name: &'static str,
    pub desktop: (&'static str, &'static str),
    pub url: &'static str,
}

fn direct(
    name: &'static str,
    kind: &'static str,
    text: &'static str,
    url: &'static str,
) -> DirectResolution {
    DirectResolution {
        name,
        desktop: (kind, text),
        url,
    }
}

/// A KDE file without `ProxyType` in `[Proxy Settings]` means no proxy.
pub fn kde_without_proxy_type() -> Vec<DirectResolution> {
    let mut cases = Vec::new();
    for url in [URL, HTTP_URL] {
        cases.extend([
            direct("kde-empty-file", "kde", "", url),
            direct("kde-empty-section", "kde", "[Proxy Settings]\n", url),
            direct(
                "kde-comment-only",
                "kde",
                "[Proxy Settings]\n# httpsProxy[$e]=http://old.example 8443\n",
                url,
            ),
            direct(
                "kde-other-section-only",
                "kde",
                "[Other]\nProxyType=1\nhttpProxy=http://x.example 8080\nhttpsProxy=http://x.example 8080\n",
                url,
            ),
            direct(
                "kde-proxies-without-proxy-type",
                "kde",
                "[Proxy Settings]\nhttpProxy=http://x.example 8080\nhttpsProxy=http://x.example 8080\nsocksProxy=socks://x.example 1080\n",
                url,
            ),
        ]);
    }
    cases
}

/// Manual mode where no proxy in the request's order is set.
pub fn manual_without_a_proxy_for_the_request() -> Vec<DirectResolution> {
    let mut cases = Vec::new();
    for url in [URL, HTTP_URL] {
        cases.extend([
            direct(
                "gnome-manual-nothing-set",
                "gnome",
                include_str!("../fixtures/proxy/gnome-manual-unset.txt"),
                url,
            ),
            // An empty host is not set, whatever its port says.
            direct(
                "gnome-manual-empty-hosts-with-ports",
                "gnome",
                "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.http host ''\norg.gnome.system.proxy.http port 8080\norg.gnome.system.proxy.https host ''\norg.gnome.system.proxy.https port 8443\norg.gnome.system.proxy.socks host ''\norg.gnome.system.proxy.socks port 1080\n",
                url,
            ),
            direct(
                "gnome-manual-mode-only",
                "gnome",
                "org.gnome.system.proxy mode 'manual'\n",
                url,
            ),
            direct(
                "kde-manual-no-proxy-keys",
                "kde",
                "[Proxy Settings]\nProxyType=1\n",
                url,
            ),
            direct(
                "kde-manual-commented-out-proxy",
                "kde",
                "[Proxy Settings]\nProxyType=1\n# httpsProxy[$e]=http://old.example 8443\n",
                url,
            ),
            direct(
                "kde-manual-empty-values",
                "kde",
                "[Proxy Settings]\nProxyType=1\nhttpProxy=\nhttpsProxy=\nsocksProxy=\nNoProxyFor=\n",
                url,
            ),
        ]);
    }
    cases.extend([
        // An HTTP request takes the HTTP proxy, then the SOCKS proxy: never
        // the HTTPS proxy, set, valid or not.
        direct(
            "gnome-https-only-http-request",
            "gnome",
            include_str!("../fixtures/proxy/gnome-https-only.txt"),
            HTTP_URL,
        ),
        direct(
            "gnome-https-only-without-use-same-proxy-http-request",
            "gnome",
            "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy use-same-proxy false\norg.gnome.system.proxy.https host 'b.example'\norg.gnome.system.proxy.https port 8443\n",
            HTTP_URL,
        ),
        direct(
            "gnome-invalid-https-only-http-request",
            "gnome",
            "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.https host 'proxy.example'\norg.gnome.system.proxy.https port 999999\n",
            HTTP_URL,
        ),
        // On KDE a request takes the proxy for its scheme, then the SOCKS proxy.
        direct(
            "kde-https-only-http-request",
            "kde",
            "[Proxy Settings]\nProxyType=1\nhttpsProxy=http://b.example 8443\n",
            HTTP_URL,
        ),
        direct(
            "kde-http-only-https-request",
            "kde",
            "[Proxy Settings]\nProxyType=1\nhttpProxy=http://a.example 8080\n",
            URL,
        ),
    ]);
    cases
}

pub fn direct_resolutions() -> Vec<DirectResolution> {
    let mut cases = kde_without_proxy_type();
    cases.extend(manual_without_a_proxy_for_the_request());
    cases
}

/// Resolves `url` with nothing but the desktop settings.
pub fn resolve_desktop(desktop: (&str, &str), url: &str) -> RouteResult {
    yard_http::proxy_routes_for_tests(None, &[], Some(desktop), None, url)
}

/// The cases of `cases` that do not resolve to `DIRECT`, each with what it gave.
pub fn not_direct(cases: &[DirectResolution]) -> Vec<String> {
    cases
        .iter()
        .filter_map(|case| {
            let result = resolve_desktop(case.desktop, case.url);
            (result.as_deref() != Ok(&[String::from("DIRECT")][..]))
                .then(|| format!("{} ({}): {result:?}", case.name, case.url))
        })
        .collect()
}
