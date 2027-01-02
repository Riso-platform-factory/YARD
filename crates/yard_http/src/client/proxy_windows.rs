//! WinHTTP owns PAC and WPAD resolution for the current user's Internet Options.
use super::Url;
use crate::HttpError;
use std::net::IpAddr;

/// Current-user WinHTTP Internet Options proxy settings.
pub struct WindowsIeConfig {
    pub auto_detect: bool,
    pub pac_url: Option<String>,
    pub proxy: Option<String>,
    pub bypass: String,
}

/// Proxy answer returned by WinHTTP resolution.
pub enum WindowsProxyAnswer {
    NoProxy,
    Named { proxy: String, bypass: String },
}

fn decision(
    ie: Option<WindowsIeConfig>,
    auto_result: Option<Result<WindowsProxyAnswer, u32>>,
    default_config: Option<WindowsProxyAnswer>,
    url: &Url,
) -> Result<Vec<String>, HttpError> {
    let answer = match ie {
        None => {
            default_config.ok_or_else(|| super::failure("Windows proxy settings unavailable"))?
        }
        Some(ie) => {
            if ie.auto_detect || ie.pac_url.is_some() {
                match auto_result {
                    Some(Ok(answer)) => return answer_routes(answer, url),
                    Some(Err(12180)) if ie.auto_detect && ie.pac_url.is_none() => {}
                    Some(Err(code)) => {
                        return Err(super::failure(match code {
                            12167 => "Windows PAC script download failed (12167)",
                            12166 => "Windows PAC script invalid (12166)",
                            12002 => "Windows PAC resolution timed out (12002)",
                            _ => "Windows automatic proxy resolution failed",
                        }));
                    }
                    None => {
                        return Err(super::failure(
                            "Windows automatic proxy resolution unavailable",
                        ));
                    }
                }
            }
            match ie.proxy {
                Some(proxy) => WindowsProxyAnswer::Named {
                    proxy,
                    bypass: ie.bypass,
                },
                None => WindowsProxyAnswer::NoProxy,
            }
        }
    };
    answer_routes(answer, url)
}

fn answer_routes(answer: WindowsProxyAnswer, url: &Url) -> Result<Vec<String>, HttpError> {
    let result = match answer {
        WindowsProxyAnswer::NoProxy => vec!["DIRECT".into()],
        WindowsProxyAnswer::Named { proxy, bypass } => routes(&proxy, &bypass, url),
    };
    if result.is_empty() {
        Err(super::failure("Windows proxy answer empty"))
    } else {
        Ok(result)
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn windows_proxy_decision_for_tests(
    ie: Option<WindowsIeConfig>,
    auto_result: Option<Result<WindowsProxyAnswer, u32>>,
    default_config: Option<WindowsProxyAnswer>,
    url: &str,
) -> Result<Vec<String>, String> {
    let url =
        Url::parse(url).map_err(|_| super::failure("invalid proxy destination").to_string())?;
    decision(ie, auto_result, default_config, &url).map_err(|error| error.to_string())
}

fn autoproxy_options(auto_detect: bool, pac_url: bool) -> (u32, u32) {
    if pac_url {
        (2, 0)
    } else if auto_detect {
        (1, 3)
    } else {
        (0, 0)
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn windows_autoproxy_options_for_tests(auto_detect: bool, pac_url: bool) -> (u32, u32) {
    autoproxy_options(auto_detect, pac_url)
}

#[cfg(windows)]
pub(super) use native::Resolver;

fn bypasses(bypass: &str, url: &Url) -> bool {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    let host_ip = host.parse::<IpAddr>().ok();
    bypass
        .split(|c: char| c == ';' || c.is_whitespace())
        .any(|pattern| {
            let pattern = pattern.to_ascii_lowercase();
            if pattern == "<local>" {
                return !host.is_empty() && !host.contains('.') && host_ip.is_none();
            }
            let literal = pattern
                .strip_prefix('[')
                .and_then(|pattern| pattern.strip_suffix(']'))
                .unwrap_or(&pattern);
            if let Ok(address) = literal.parse::<IpAddr>() {
                return host_ip == Some(address);
            }
            // Match '*' against hostnames and IP literals without NO_PROXY's suffix rules.
            let mut remaining = host.as_str();
            let mut parts = pattern.split('*');
            let first = parts.next().unwrap_or("");
            if !remaining.starts_with(first) {
                return false;
            }
            remaining = &remaining[first.len()..];
            let parts: Vec<_> = parts.collect();
            if parts.is_empty() {
                return remaining.is_empty() && !pattern.is_empty();
            }
            for part in &parts[..parts.len() - 1] {
                let Some(index) = remaining.find(part) else {
                    return false;
                };
                remaining = &remaining[index + part.len()..];
            }
            remaining.ends_with(parts[parts.len() - 1])
        })
}

fn routes(proxy: &str, bypass: &str, url: &Url) -> Vec<String> {
    let mut result = Vec::new();
    let mut socks = Vec::new();
    let mut valid = false;
    for entry in proxy
        .split(|c: char| c == ';' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
    {
        valid = true;
        if entry.eq_ignore_ascii_case("DIRECT") {
            result.push("DIRECT".into());
            continue;
        }
        let (kind, address) = match entry.split_once('=') {
            Some(("", _)) => return Vec::new(),
            Some(entry) => entry,
            None => ("", entry),
        };
        let kind = kind.to_ascii_lowercase();
        // Protocol-map keys can name protocols YARD does not send (for example FTP).
        // Validate their syntax and endpoint before skipping unrelated protocols below.
        let valid_kind = kind.is_empty()
            || (kind.as_bytes()[0].is_ascii_alphabetic()
                && kind
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')));
        if !valid_kind || address.is_empty() {
            return Vec::new();
        }
        let address = if address.contains("://") {
            address.to_owned()
        } else {
            format!(
                "{}://{address}",
                if kind == "socks" { "socks5h" } else { "http" }
            )
        };
        let Ok(endpoint) = Url::parse(&address) else {
            return Vec::new();
        };
        if !endpoint.has_host()
            || endpoint.path() != "/" && !endpoint.path().is_empty()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Vec::new();
        }
        if !kind.is_empty() && kind != url.scheme() && kind != "socks" {
            continue;
        }
        // Unrelated Windows entries may use their own schemes (such as ftp://).
        // Restrict transports only for routes YARD will actually use.
        if !matches!(
            endpoint.scheme(),
            "http" | "https" | "socks" | "socks5" | "socks5h" | "socks4" | "socks4a"
        ) {
            return Vec::new();
        }
        let protocol = match endpoint.scheme() {
            "https" => "HTTPS",
            "socks" | "socks5" | "socks5h" => "SOCKS5",
            "socks4" | "socks4a" => "SOCKS4",
            _ => "PROXY",
        };
        let address = &endpoint.as_str()[endpoint.scheme().len() + 3..];
        let address = address.trim_end_matches('/');
        if kind == "socks" {
            socks.push(format!("{protocol} {address}"));
        } else {
            result.push(format!("{protocol} {address}"));
        }
    }
    if !valid {
        return Vec::new();
    }
    if bypasses(bypass, url) {
        return vec!["DIRECT".into()];
    }
    if result.is_empty() {
        result = socks;
    }
    if result.is_empty() {
        result.push("DIRECT".into());
    }
    result
}

#[cfg(windows)]
mod native {
    use super::{Url, WindowsIeConfig, WindowsProxyAnswer, autoproxy_options, decision};
    use std::ffi::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Config {
        autodetect: i32,
        pac: *mut u16,
        proxy: *mut u16,
        bypass: *mut u16,
    }
    #[repr(C)]
    struct Options {
        flags: u32,
        detect: u32,
        pac: *const u16,
        reserved: *mut c_void,
        reserved_flags: u32,
        autologon: i32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        access: u32,
        proxy: *mut u16,
        bypass: *mut u16,
    }
    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpGetIEProxyConfigForCurrentUser(config: *mut Config) -> i32;
        fn WinHttpGetDefaultProxyConfiguration(info: *mut Info) -> i32;
        fn WinHttpOpen(
            agent: *const u16,
            access: u32,
            proxy: *const u16,
            bypass: *const u16,
            flags: u32,
        ) -> *mut c_void;
        fn WinHttpSetTimeouts(
            session: *mut c_void,
            resolve: i32,
            connect: i32,
            send: i32,
            receive: i32,
        ) -> i32;
        fn WinHttpGetProxyForUrl(
            session: *mut c_void,
            url: *const u16,
            options: *const Options,
            info: *mut Info,
        ) -> i32;
        fn WinHttpCloseHandle(session: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalFree(memory: *mut c_void) -> *mut c_void;
    }
    fn text(value: *const u16) -> String {
        if value.is_null() {
            return String::new();
        }
        unsafe {
            let mut len = 0;
            while *value.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(value, len))
        }
    }
    fn free(value: *mut u16) {
        if !value.is_null() {
            unsafe {
                GlobalFree(value.cast());
            }
        }
    }

    fn answer(info: &Info) -> WindowsProxyAnswer {
        if info.access == 1 {
            WindowsProxyAnswer::NoProxy
        } else {
            WindowsProxyAnswer::Named {
                proxy: text(info.proxy),
                bypass: text(info.bypass),
            }
        }
    }
    fn last_error() -> u32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
    }
    struct Session(*mut c_void);
    // The resolver mutex serializes all use; WinHTTP sessions may move between threads.
    unsafe impl Send for Session {}

    impl Drop for Session {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }

    #[derive(Default)]
    pub(crate) struct Resolver {
        // Owned by the client's routes; request cancellation keeps in-flight use alive.
        session: std::sync::Mutex<Option<Session>>,
    }

    fn open_session() -> Result<Session, u32> {
        let session =
            unsafe { WinHttpOpen(std::ptr::null(), 1, std::ptr::null(), std::ptr::null(), 0) };
        if session.is_null() {
            return Err(last_error());
        }
        unsafe {
            WinHttpSetTimeouts(session, 10000, 10000, 10000, 10000);
        }
        Ok(Session(session))
    }
    fn automatic(
        resolver: &Resolver,
        config: &Config,
        url: &Url,
    ) -> Result<WindowsProxyAnswer, u32> {
        let mut cached = resolver.session.lock().unwrap();
        if cached.is_none() {
            *cached = Some(open_session()?);
        }
        let session = cached.as_ref().unwrap().0;
        let (flags, detect) = autoproxy_options(config.autodetect != 0, !config.pac.is_null());
        let options = Options {
            flags,
            detect,
            pac: config.pac,
            reserved: std::ptr::null_mut(),
            reserved_flags: 0,
            autologon: 0,
        };
        let wide: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
        let mut info = Info::default();
        let ok = unsafe { WinHttpGetProxyForUrl(session, wide.as_ptr(), &options, &mut info) } != 0;
        // Capture GetLastError before freeing returned memory.
        let result = if ok {
            Ok(answer(&info))
        } else {
            Err(last_error())
        };
        free(info.proxy);
        free(info.bypass);
        result
    }
    impl Resolver {
        pub(crate) fn resolve(&self, url: &Url) -> Option<Result<Vec<String>, crate::HttpError>> {
            let mut config = Config::default();
            let available = unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) } != 0;
            let (ie, auto_result, default_config) = if available {
                let ie = WindowsIeConfig {
                    auto_detect: config.autodetect != 0,
                    pac_url: (!config.pac.is_null()).then(|| text(config.pac)),
                    proxy: (!config.proxy.is_null()).then(|| text(config.proxy)),
                    bypass: text(config.bypass),
                };
                let auto_result =
                    (ie.auto_detect || ie.pac_url.is_some()).then(|| automatic(self, &config, url));
                (Some(ie), auto_result, None)
            } else {
                let mut info = Info::default();
                let ok = unsafe { WinHttpGetDefaultProxyConfiguration(&mut info) } != 0;
                let default_config = ok.then(|| answer(&info));
                free(info.proxy);
                free(info.bypass);
                (None, None, default_config)
            };
            free(config.pac);
            free(config.proxy);
            free(config.bypass);
            Some(decision(ie, auto_result, default_config, url))
        }
    }
}
