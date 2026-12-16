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
