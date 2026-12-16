//! WinHTTP owns PAC and WPAD resolution for the current user's Internet Options.
use super::Url;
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
fn routes(proxy: &str, bypass: &str, url: &Url) -> Vec<String> {
    let exclusions = bypass.replace(';', ",").replace("*.", ".");
    if super::super::bypass_proxy(url, &exclusions)
        || (bypass.contains("<local>") && !url.host_str().unwrap_or("").contains('.'))
    {
        return vec!["DIRECT".into()];
    }
    let mut result = Vec::new();
    let mut socks = Vec::new();
    for entry in proxy.split([';', ' ']).filter(|entry| !entry.is_empty()) {
        if entry.eq_ignore_ascii_case("DIRECT") {
            result.push("DIRECT".into());
            continue;
        }
        let (kind, address) = entry.split_once('=').unwrap_or(("", entry));
        if !kind.is_empty() && kind != url.scheme() && kind != "socks" {
            continue;
        }
        let protocol = if kind == "socks" { "SOCKS5" } else { "PROXY" };
        if kind == "socks" {
            socks.push(format!("{protocol} {address}"));
        } else {
            result.push(format!("{protocol} {address}"));
        }
    }
    if result.is_empty() { socks } else { result }
}
pub(super) fn resolve(url: &Url) -> Option<Result<Vec<String>, String>> {
    let mut config = Config::default();
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) } == 0 {
        return Some(Err("OS proxy settings unavailable".into()));
    }
    let automatic = config.autodetect != 0 || !config.pac.is_null();
    let result = if automatic {
        let session =
            unsafe { WinHttpOpen(std::ptr::null(), 1, std::ptr::null(), std::ptr::null(), 0) };
        if session.is_null() {
            Vec::new()
        } else {
            unsafe {
                WinHttpSetTimeouts(session, 10000, 10000, 10000, 10000);
            }
            let options = Options {
                flags: u32::from(config.autodetect != 0) | if config.pac.is_null() { 0 } else { 2 },
                detect: 3,
                pac: config.pac,
                reserved: std::ptr::null_mut(),
                reserved_flags: 0,
                autologon: 0,
            };
            let wide: Vec<u16> = url.as_str().encode_utf16().chain([0]).collect();
            let mut info = Info::default();
            let ok =
                unsafe { WinHttpGetProxyForUrl(session, wide.as_ptr(), &options, &mut info) } != 0;
            unsafe {
                WinHttpCloseHandle(session);
            }
            let result = if ok && info.access == 1 {
                vec!["DIRECT".into()]
            } else if ok {
                routes(&text(info.proxy), &text(info.bypass), url)
            } else {
                Vec::new()
            };
            free(info.proxy);
            free(info.bypass);
            result
        }
    } else if config.proxy.is_null() {
        vec!["DIRECT".into()]
    } else {
        routes(&text(config.proxy), &text(config.bypass), url)
    };
    free(config.pac);
    free(config.proxy);
    free(config.bypass);
    if result.is_empty() {
        Some(Err("OS proxy answer empty or resolution failed".into()))
    } else {
        Some(Ok(result))
    }
}
