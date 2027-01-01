use super::{HttpError, HttpErrorKind, Url, bypass_proxy, parse_proxy};
use std::collections::HashMap;

fn normalize(value: &str) -> Option<String> {
    normalized_url(value).map(|url| url.as_str().trim_end_matches('/').to_owned())
}

fn normalized_url(value: &str) -> Option<Url> {
    let value = value.trim();
    let mut url = Url::parse(value)
        .ok()
        .filter(|url| url.has_host())
        .or_else(|| {
            (!value.is_empty() && !value.contains("://"))
                .then(|| Url::parse(&format!("http://{value}")).ok())
                .flatten()
        })?;
    if matches!(url.scheme(), "socks" | "socks5") {
        url.set_scheme("socks5h").ok()?;
    }
    if !matches!(
        url.scheme(),
        "http" | "https" | "socks4" | "socks4a" | "socks5h"
    ) {
        return None;
    }
    Some(url)
}

pub(super) fn excepted(url: &Url, setting: &str, environment: Option<&str>) -> bool {
    bypass_proxy(url, setting) || environment.is_some_and(|value| bypass_proxy(url, value))
}

fn environment_routes(
    setting: Option<&str>,
    no_proxy: &str,
    environment: &[(&str, &str)],
    url: &Url,
) -> Result<Option<Vec<String>>, HttpError> {
    let explicit = setting
        .filter(|value| !value.is_empty())
        .map(|setting| {
            parse_proxy(setting)
                .ok()
                .and_then(|url| normalize(url.as_str()))
                .ok_or_else(|| failure("invalid explicit proxy"))
        })
        .transpose()?;
    let env = |names: &[&str]| {
        names.iter().find_map(|name| {
            environment
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| *value)
        })
    };
    if excepted(url, no_proxy, env(&["NO_PROXY", "no_proxy"])) {
        return Ok(Some(vec!["DIRECT".into()]));
    }
    if let Some(proxy) = explicit {
        return Ok(Some(vec![proxy]));
    }
    let names = if url.scheme() == "https" {
        &["HTTPS_PROXY", "https_proxy"][..]
    } else if env(&["REQUEST_METHOD"]).is_none() {
        &["HTTP_PROXY", "http_proxy"][..]
    } else {
        &[]
    };
    if let Some(value) = env(names)
        .filter(|value| !value.is_empty())
        .or_else(|| env(&["ALL_PROXY", "all_proxy"]).filter(|value| !value.is_empty()))
    {
        return normalize(value)
            .map(|proxy| Some(vec![proxy]))
            .ok_or_else(|| failure("invalid environment proxy host or port"));
    }
    Ok(None)
}

fn routes(
    desktop: Option<(&str, &str)>,
    os_answer: Option<Result<&[&str], &str>>,
    url: &Url,
) -> Result<Vec<String>, HttpError> {
    if let Some((kind, text)) = desktop
        && let Some(routes) = desktop_routes(kind, text, url)
    {
        return routes;
    }
    let os_answer = match os_answer {
        None => return Ok(vec!["DIRECT".into()]),
        Some(Err(_)) => return Err(failure("OS proxy resolution failed or unavailable")),
        Some(Ok([])) => return Err(failure("empty OS proxy answer")),
        Some(Ok(answer)) => answer,
    };
    let routes: Vec<_> = os_answer
        .iter()
        .flat_map(|answer| answer.split(';'))
        .filter_map(|answer| {
            let answer = answer.trim();
            if answer.eq_ignore_ascii_case("DIRECT") {
                return Some("DIRECT".into());
            }
            let (kind, address) = answer.split_once(' ')?;
            let scheme = match kind.to_ascii_uppercase().as_str() {
                "PROXY" | "HTTP" => "http",
                "HTTPS" => "https",
                "SOCKS" | "SOCKS5" => "socks5h",
                "SOCKS4" => "socks4a",
                _ => return None,
            };
            normalize(&format!("{scheme}://{}", address.trim()))
        })
        .collect();
    if routes.is_empty() {
        Err(failure("invalid OS proxy answer"))
    } else {
        Ok(routes)
    }
}

pub(super) fn failure(cause: &'static str) -> HttpError {
    static WARNED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap();
    if !warned.contains(&cause) {
        warned.push(cause);
        log::warn!("HTTP proxy: {cause}; set network.proxy");
    }
    tracing::warn!("HTTP proxy: {cause}; set network.proxy");
    HttpError::new(
        HttpErrorKind::Proxy,
        format!("HTTP proxy: {cause}; set network.proxy"),
    )
}

fn desktop_routes(kind: &str, text: &str, url: &Url) -> Option<Result<Vec<String>, HttpError>> {
    let mut values = HashMap::new();
    if kind == "gnome" {
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let mut parts = line.splitn(3, ' ');
            let (Some(schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next())
            else {
                return Some(Err(failure("invalid GNOME proxy settings answer")));
            };
            let value = value.trim().trim_matches('\'');
            values.insert(format!("{schema}.{key}"), value.to_owned());
        }
    } else if kind == "kde" {
        if let Err(error) = kde_settings(text, &mut values) {
            return Some(Err(error));
        }
    } else {
        return None;
    }
    let get = |key: &str| values.get(key).map(String::as_str).unwrap_or("");
    let mode = if kind == "gnome" {
        get("org.gnome.system.proxy.mode")
    } else {
        values.get("ProxyType").map(String::as_str).unwrap_or("0")
    };
    if matches!(mode, "auto" | "2" | "3") {
        return Some(Err(failure(if mode == "3" {
            "KDE WPAD proxy resolution is unsupported"
        } else if kind == "gnome" {
            "GNOME auto PAC proxy resolution is unsupported"
        } else {
            "KDE PAC proxy resolution is unsupported"
        })));
    }
    if matches!(mode, "none" | "0" | "4") {
        return Some(Ok(vec!["DIRECT".into()]));
    }
    if !matches!(mode, "manual" | "1") {
        return Some(Err(failure("empty or unsupported desktop proxy settings")));
    }
    let exclusions = if kind == "gnome" {
        get("org.gnome.system.proxy.ignore-hosts").replace(['[', ']', '\'', ' '], "")
    } else {
        get("NoProxyFor").to_owned()
    };
    if bypass_proxy(url, &exclusions) {
        return Some(Ok(vec!["DIRECT".into()]));
    }
    // Select before validating. A broken higher-priority proxy must never
    // fall through to a lower-priority proxy or to a direct connection.
    let proxy = if kind == "gnome" {
        let protocols = if url.scheme() == "https" {
            &["https", "http", "socks"][..]
        } else {
            &["http", "socks"][..]
        };
        protocols.iter().find_map(|&protocol| {
            let host = get(&format!("org.gnome.system.proxy.{protocol}.host"));
            if host.is_empty() {
                return None;
            }
            let port = get(&format!("org.gnome.system.proxy.{protocol}.port"));
            let scheme = if protocol == "socks" {
                "socks5h"
            } else {
                "http"
            };
            Some(
                gnome_proxy(scheme, host, port)
                    .ok_or_else(|| failure("invalid GNOME manual proxy host or port")),
            )
        })
    } else {
        [get(&format!("{}Proxy", url.scheme())), get("socksProxy")]
            .into_iter()
            .find(|value| !value.is_empty())
            .map(|value| {
                kde_proxy(value).ok_or_else(|| failure("invalid KDE manual proxy host or port"))
            })
    };
    Some(match proxy {
        None => Ok(vec!["DIRECT".into()]),
        Some(result) => result.map(|url| vec![url.as_str().trim_end_matches('/').to_owned()]),
    })
}

const KDE_UNREADABLE: &str = "kioslaverc could not be read";

fn kde_settings(text: &str, values: &mut HashMap<String, String>) -> Result<(), HttpError> {
    let mut active = false;
    for line in text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_start)
    {
        if line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let section = line.trim_end().trim_end_matches("[$i]");
            if section.starts_with("[Proxy Settings][$") {
                return Err(failure(KDE_UNREADABLE));
            }
            active = section == "[Proxy Settings]";
        } else if active {
            let mut fields = line.splitn(2, '=');
            let raw_key = fields.next().unwrap_or_default().trim();
            // Locale and option suffixes can appear in either order. Only
            // immutable markers may follow a proxy key, even on another scheme.
            let key = raw_key.split('[').next().unwrap_or_default().trim_end();
            if raw_key.trim_end_matches("[$i]") != key
                && (key.ends_with("Proxy")
                    || matches!(
                        key,
                        "ProxyType" | "NoProxyFor" | "Proxy Config Script" | "ReversedException"
                    ))
            {
                return Err(failure(KDE_UNREADABLE));
            }
            if let Some(value) = fields.next() {
                // Preserve the port separator and any trailing junk for validation.
                let value = if key.ends_with("Proxy") {
                    value.trim_start()
                } else {
                    value.trim()
                };
                values.insert(key.to_owned(), value.to_owned());
            }
        }
    }
    Ok(())
}

fn kde_proxy(value: &str) -> Option<Url> {
    let (address, port) = match value.split_once(' ') {
        Some((address, port)) => (address, Some(port)),
        None => (value, None),
    };
    // Check the original authority before URL parsing can discard tabs,
    // canonicalize a path or hide an explicit default port.
    let (_, authority) = address.split_once("://")?;
    if address.contains(char::is_whitespace)
        || address.contains(char::is_control)
        || authority.contains(['/', '\\', '?', '#'])
        || authority.ends_with(':')
    {
        return None;
    }
    let mut url = normalized_url(address)?;
    if let Some(port) = port {
        let host = authority.rsplit('@').next()?;
        // A bracketed IPv6 literal can contain colons of its own.
        let inline_port = host.contains(':') && !host.ends_with(']');
        if inline_port || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port.parse::<std::num::NonZeroU16>().ok()?;
        url.set_port(Some(port.get())).ok()?;
    }
    (url.port() != Some(0)).then_some(url)
}

fn gnome_proxy(scheme: &str, host: &str, port: &str) -> Option<Url> {
    let port = port.parse::<std::num::NonZeroU16>().ok()?;
    // The host is a separate setting. Do not let URL syntax turn part of
    // it into credentials, a path or a query that swallows the port.
    if host.contains(['/', '\\', '@', '?', '#']) || host.contains(char::is_whitespace) {
        return None;
    }
    normalized_url(&format!("{scheme}://{host}:{port}"))
}

pub(super) fn next_route<'a>(routes: &'a [String], cursor: &mut usize) -> Option<&'a str> {
    let route = routes.get(*cursor)?;
    *cursor += 1;
    Some(route)
}

pub(super) struct Resolver {
    no_proxy: String,
    #[cfg(feature = "test-support")]
    pub(super) injected: std::sync::OnceLock<super::ProxyResolver>,
    #[cfg(target_os = "linux")]
    desktop: linux::SharedRead<Option<(&'static str, String)>, HttpError>,
    #[cfg(windows)]
    windows: windows::Resolver,
}

impl Resolver {
    pub(super) fn new(no_proxy: String) -> Self {
        Self {
            no_proxy,
            #[cfg(feature = "test-support")]
            injected: std::sync::OnceLock::new(),
            #[cfg(target_os = "linux")]
            desktop: linux::SharedRead::new(),
            #[cfg(windows)]
            windows: windows::Resolver::default(),
        }
    }

    pub(super) fn discover(&self, url: &Url) -> Result<Vec<String>, HttpError> {
        let environment: Vec<_> = std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        let environment: Vec<_> = environment
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        // Resolve desktop/OS settings only after explicit environment routes are exhausted.
        if let Some(selected) = environment_routes(None, &self.no_proxy, &environment, url)? {
            return Ok(selected);
        }
        #[cfg(feature = "test-support")]
        if let Some(resolve) = self.injected.get() {
            return resolve(url).map_err(|reason| HttpError::new(HttpErrorKind::Proxy, reason));
        }
        #[cfg(target_os = "linux")]
        let desktop = self
            .desktop
            .get(std::time::Instant::now, linux::desktop_settings)?;
        #[cfg(not(target_os = "linux"))]
        let desktop = desktop_settings()?;
        let os = if desktop.is_none() {
            #[cfg(windows)]
            {
                self.windows.resolve(url)
            }
            #[cfg(not(windows))]
            system::resolve(url)
        } else {
            None
        };
        #[cfg(windows)]
        if let Some(Err(cause)) = &os {
            return Err(cause.clone());
        }
        let answers = os.as_ref().map(|answer| {
            answer
                .as_ref()
                .map(|routes| routes.iter().map(String::as_str).collect::<Vec<_>>())
                .map_err(|_| "")
        });
        routes(
            desktop.as_ref().map(|(kind, text)| (*kind, text.as_str())),
            answers
                .as_ref()
                .map(|answer| answer.as_ref().map(Vec::as_slice).map_err(|cause| *cause)),
            url,
        )
    }
}

#[cfg(any(target_os = "linux", feature = "test-support"))]
#[path = "proxy_linux.rs"]
mod linux;
#[cfg(all(target_os = "linux", feature = "test-support"))]
#[doc(hidden)]
pub use linux::gsettings_program_for_tests;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use linux::{
    GsettingsRun, KdeFile, SharedRead as SharedReadForTests, desktop_source_for_tests,
};

#[cfg(not(target_os = "linux"))]
fn desktop_settings() -> Result<Option<(&'static str, String)>, HttpError> {
    Ok(None)
}

#[cfg(target_os = "macos")]
#[path = "proxy_macos.rs"]
mod system;
#[cfg(any(windows, feature = "test-support"))]
#[path = "proxy_windows.rs"]
mod windows;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use windows::{
    WindowsIeConfig, WindowsProxyAnswer, windows_autoproxy_options_for_tests,
    windows_proxy_decision_for_tests,
};
#[cfg(not(any(target_os = "macos", windows)))]
mod system {
    pub(super) fn resolve(_: &super::Url) -> Option<Result<Vec<String>, String>> {
        None
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn proxy_routes_for_tests(
    setting: Option<&str>,
    environment: &[(&str, &str)],
    desktop: Option<(&str, &str)>,
    os_answer: Option<Result<&[&str], &str>>,
    url: &str,
) -> Result<Vec<String>, String> {
    let url = Url::parse(url).map_err(|_| failure("invalid proxy destination").to_string())?;
    let result = match environment_routes(setting, "", environment, &url) {
        Ok(Some(selected)) => Ok(selected),
        Ok(None) => routes(desktop, os_answer, &url),
        Err(error) => Err(error),
    };
    result.map_err(|error| error.to_string())
}
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn try_proxy_routes_for_tests(
    routes: &[String],
    mut attempt: impl FnMut(&str) -> bool,
) -> Option<String> {
    let mut cursor = 0;
    while let Some(route) = next_route(routes, &mut cursor) {
        if attempt(route) {
            return Some(route.to_owned());
        }
    }
    None
}
