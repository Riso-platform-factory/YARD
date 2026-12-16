use super::{Url, bypass_proxy, parse_proxy};
use std::collections::HashMap;

fn normalize(value: &str) -> Option<String> {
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
    Some(url.as_str().trim_end_matches('/').to_owned())
}

pub(super) fn routes(
    setting: Option<&str>,
    environment: &[(&str, &str)],
    desktop: Option<(&str, &str)>,
    os_answer: Option<Result<&[&str], &str>>,
    url: &Url,
) -> Result<Vec<String>, String> {
    if let Some(setting) = setting.filter(|value| !value.is_empty()) {
        return parse_proxy(setting)
            .ok()
            .and_then(|url| normalize(url.as_str()))
            .map(|proxy| vec![proxy])
            .ok_or_else(|| failure("invalid explicit proxy"));
    }
    let env = |names: &[&str]| {
        names.iter().find_map(|name| {
            environment
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| *value)
        })
    };
    if env(&["NO_PROXY", "no_proxy"]).is_some_and(|value| bypass_proxy(url, value)) {
        return Ok(vec!["DIRECT".into()]);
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
            .map(|proxy| vec![proxy])
            .ok_or_else(|| failure("invalid environment proxy host or port"));
    }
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

pub(super) fn failure(cause: &'static str) -> String {
    static WARNED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut warned = WARNED.lock().unwrap();
    if !warned.contains(&cause) {
        warned.push(cause);
        log::warn!("HTTP proxy: {cause}; set network.proxy");
    }
    tracing::warn!("HTTP proxy: {cause}; set network.proxy");
    format!("HTTP proxy: {cause}; set network.proxy")
}

fn desktop_routes(kind: &str, text: &str, url: &Url) -> Option<Result<Vec<String>, String>> {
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
        let mut active = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                active = line == "[Proxy Settings]";
            } else if active && let Some((key, value)) = line.split_once('=') {
                values.insert(key.to_owned(), value.trim().to_owned());
            }
        }
    } else {
        return None;
    }
    let get = |key: &str| values.get(key).map(String::as_str).unwrap_or("");
    let mode = if kind == "gnome" {
        get("org.gnome.system.proxy.mode")
    } else {
        get("ProxyType")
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
        get("org.gnome.system.proxy.ignore-hosts")
            .replace(['[', ']', '\'', ' '], "")
            .replace("*.", ".")
    } else {
        get("NoProxyFor").to_owned()
    };
    if bypass_proxy(url, &exclusions) {
        return Some(Ok(vec!["DIRECT".into()]));
    }
    let proxy = if kind == "gnome" {
        let protocol = if get("org.gnome.system.proxy.use-same-proxy") == "true" {
            "http"
        } else {
            url.scheme()
        };
        let gnome = |protocol: &str, scheme: &str| {
            let host_key = format!("org.gnome.system.proxy.{protocol}.host");
            let port_key = format!("org.gnome.system.proxy.{protocol}.port");
            let host = get(&host_key);
            let port = get(&port_key);
            (!host.is_empty() && port != "0" && !port.is_empty())
                .then(|| normalize(&format!("{scheme}://{host}:{port}")))
                .flatten()
        };
        gnome(protocol, "http").or_else(|| gnome("socks", "socks5h"))
    } else {
        let key = format!("{}Proxy", url.scheme());
        let kde = |value: &str| normalize(&value.replace(' ', ":"));
        kde(get(&key)).or_else(|| kde(get("socksProxy")))
    };
    Some(proxy.map(|proxy| vec![proxy]).ok_or_else(|| {
        failure(if kind == "gnome" {
            "invalid GNOME manual proxy host or port"
        } else {
            "invalid KDE manual proxy host or port"
        })
    }))
}

pub(super) fn next_route<'a>(routes: &'a [String], cursor: &mut usize) -> Option<&'a str> {
    let route = routes.get(*cursor)?;
    *cursor += 1;
    Some(route)
}

#[derive(Default)]
pub(super) struct Resolver {
    #[cfg(windows)]
    windows: windows::Resolver,
}

impl Resolver {
    pub(super) fn discover(&self, url: &Url) -> Result<Vec<String>, String> {
        let environment: Vec<_> = std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        let environment: Vec<_> = environment
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        // Resolve desktop/OS settings only after explicit environment routes are exhausted.
        let selected = routes(None, &environment, None, None, url);
        if !matches!(&selected, Ok(routes) if routes == &["DIRECT"])
            || environment.iter().any(|(key, value)| {
                matches!(*key, "NO_PROXY" | "no_proxy") && bypass_proxy(url, value)
            })
        {
            return selected;
        }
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
                .map_err(String::as_str)
        });
        routes(
            None,
            &environment,
            desktop.as_ref().map(|(kind, text)| (*kind, text.as_str())),
            answers
                .as_ref()
                .map(|answer| answer.as_ref().map(Vec::as_slice).map_err(|cause| *cause)),
            url,
        )
    }
}

#[cfg(target_os = "linux")]
fn desktop_settings() -> Result<Option<(&'static str, String)>, String> {
    let kde = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("kde");
    let read_kde = || {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
            })?;
        std::fs::read_to_string(base.join("kioslaverc"))
            .ok()
            .map(|text| ("kde", text))
    };
    if kde && let Some(settings) = read_kde() {
        return Ok(Some(settings));
    }
    let output = (|| {
        let mut child = std::process::Command::new("gsettings")
            .args(["list-recursively", "org.gnome.system.proxy"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let deadline = std::time::Instant::now() + super::CONNECT_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => return child.wait_with_output().ok(),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    })();
    if let Some(output) = output.filter(|output| output.status.success()) {
        return Ok(Some((
            "gnome",
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )));
    }
    if let Some(settings) = read_kde() {
        return Ok(Some(settings));
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if kde || desktop.contains("gnome") {
        Err(failure(
            "Linux desktop proxy settings unavailable or timed out",
        ))
    } else {
        Ok(None)
    }
}
#[cfg(not(target_os = "linux"))]
fn desktop_settings() -> Result<Option<(&'static str, String)>, String> {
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
    Url::parse(url)
        .map_err(|_| failure("invalid proxy destination"))
        .and_then(|url| routes(setting, environment, desktop, os_answer, &url))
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
