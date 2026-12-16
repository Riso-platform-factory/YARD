//! CFNetwork owns PAC evaluation and system proxy discovery. No script runs in YARD.
use super::Url;
use std::ffi::{CString, c_char, c_void};
type CF = *const c_void;
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CF);
    fn CFRetain(value: CF) -> CF;
    fn CFStringCreateWithCString(allocator: CF, text: *const c_char, encoding: u32) -> CF;
    fn CFStringGetCString(value: CF, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFURLCreateWithString(allocator: CF, text: CF, base: CF) -> CF;
    fn CFArrayGetCount(array: CF) -> isize;
    fn CFArrayGetValueAtIndex(array: CF, index: isize) -> CF;
    fn CFDictionaryGetValue(dictionary: CF, key: CF) -> CF;
    fn CFEqual(left: CF, right: CF) -> bool;
    fn CFNumberGetValue(number: CF, kind: isize, value: *mut i32) -> bool;
    fn CFRunLoopGetCurrent() -> CF;
    fn CFRunLoopAddSource(run_loop: CF, source: CF, mode: CF);
    fn CFRunLoopRemoveSource(run_loop: CF, source: CF, mode: CF);
    fn CFRunLoopRunInMode(mode: CF, seconds: f64, return_after_source: bool) -> i32;
    fn CFRunLoopSourceInvalidate(source: CF);
    static kCFRunLoopDefaultMode: CF;
}
#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: CF,
    release: CF,
    description: CF,
}
#[link(name = "CFNetwork", kind = "framework")]
unsafe extern "C" {
    fn CFNetworkCopySystemProxySettings() -> CF;
    fn CFNetworkCopyProxiesForURL(url: CF, settings: CF) -> CF;
    fn CFNetworkExecuteProxyAutoConfigurationURL(
        pac: CF,
        url: CF,
        callback: unsafe extern "C" fn(*mut c_void, CF, CF),
        context: *mut Context,
    ) -> CF;
    fn CFNetworkExecuteProxyAutoConfigurationScript(
        script: CF,
        url: CF,
        callback: unsafe extern "C" fn(*mut c_void, CF, CF),
        context: *mut Context,
    ) -> CF;
    static kCFProxyAutoConfigurationJavaScriptKey: CF;
    static kCFProxyTypeAutoConfigurationJavaScript: CF;
    static kCFProxyTypeKey: CF;
    static kCFProxyHostNameKey: CF;
    static kCFProxyPortNumberKey: CF;
    static kCFProxyAutoConfigurationURLKey: CF;
    static kCFProxyTypeNone: CF;
    static kCFProxyTypeHTTP: CF;
    static kCFProxyTypeHTTPS: CF;
    static kCFProxyTypeSOCKS: CF;
    static kCFProxyTypeAutoConfigurationURL: CF;
}
struct Owned(CF);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) }
        }
    }
}
fn string(value: CF) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let mut bytes = [0u8; 4096];
    if !unsafe {
        CFStringGetCString(
            value,
            bytes.as_mut_ptr().cast(),
            bytes.len() as isize,
            0x08000100,
        )
    } {
        return None;
    }
    let end = bytes.iter().position(|byte| *byte == 0)?;
    String::from_utf8(bytes[..end].to_vec()).ok()
}
unsafe extern "C" fn pac_result(info: *mut c_void, proxies: CF, _: CF) {
    let result = unsafe { &mut *info.cast::<Option<Owned>>() };
    *result = Some(Owned(if proxies.is_null() {
        proxies
    } else {
        unsafe { CFRetain(proxies) }
    }));
}
pub(super) fn resolve(url: &Url) -> Option<Result<Vec<String>, String>> {
    // All CF objects and the callback's context live on this blocking resolver thread.
    unsafe {
        let Ok(text) = CString::new(url.as_str()) else {
            return Some(Err("OS proxy settings unavailable".into()));
        };
        let text = Owned(CFStringCreateWithCString(
            std::ptr::null(),
            text.as_ptr(),
            0x08000100,
        ));
        if text.0.is_null() {
            return Some(Err("OS proxy settings unavailable".into()));
        }
        let target = Owned(CFURLCreateWithString(
            std::ptr::null(),
            text.0,
            std::ptr::null(),
        ));
        let settings = Owned(CFNetworkCopySystemProxySettings());
        if target.0.is_null() || settings.0.is_null() {
            return Some(Err("OS proxy settings unavailable".into()));
        }
        let proxies = Owned(CFNetworkCopyProxiesForURL(target.0, settings.0));
        let routes = parse(proxies.0, target.0, true);
        if routes.is_empty() {
            Some(Err("OS proxy answer empty or PAC resolution failed".into()))
        } else {
            Some(Ok(routes))
        }
    }
}
unsafe fn parse(array: CF, target: CF, allow_pac: bool) -> Vec<String> {
    if array.is_null() {
        return Vec::new();
    }
    let mut routes = Vec::new();
    for index in 0..unsafe { CFArrayGetCount(array) } {
        let proxy = unsafe { CFArrayGetValueAtIndex(array, index) };
        let kind = unsafe { CFDictionaryGetValue(proxy, kCFProxyTypeKey) };
        if kind.is_null() {
            continue;
        }
        if unsafe { CFEqual(kind, kCFProxyTypeNone) } {
            routes.push("DIRECT".into());
            continue;
        }
        if allow_pac
            && unsafe {
                CFEqual(kind, kCFProxyTypeAutoConfigurationURL)
                    || CFEqual(kind, kCFProxyTypeAutoConfigurationJavaScript)
            }
        {
            let script = unsafe { CFEqual(kind, kCFProxyTypeAutoConfigurationJavaScript) };
            let pac = unsafe {
                CFDictionaryGetValue(
                    proxy,
                    if script {
                        kCFProxyAutoConfigurationJavaScriptKey
                    } else {
                        kCFProxyAutoConfigurationURLKey
                    },
                )
            };
            if pac.is_null() {
                continue;
            }
            let mut result: Option<Owned> = None;
            let mut context = Context {
                version: 0,
                info: (&mut result as *mut Option<Owned>).cast(),
                retain: std::ptr::null(),
                release: std::ptr::null(),
                description: std::ptr::null(),
            };
            let source = Owned(unsafe {
                if script {
                    CFNetworkExecuteProxyAutoConfigurationScript(
                        pac,
                        target,
                        pac_result,
                        &mut context,
                    )
                } else {
                    CFNetworkExecuteProxyAutoConfigurationURL(pac, target, pac_result, &mut context)
                }
            });
            if source.0.is_null() {
                continue;
            }
            let run_loop = unsafe { CFRunLoopGetCurrent() };
            unsafe { CFRunLoopAddSource(run_loop, source.0, kCFRunLoopDefaultMode) };
            let deadline = std::time::Instant::now() + super::super::CONNECT_TIMEOUT;
            while result.is_none() && std::time::Instant::now() < deadline {
                unsafe {
                    CFRunLoopRunInMode(
                        kCFRunLoopDefaultMode,
                        deadline
                            .saturating_duration_since(std::time::Instant::now())
                            .as_secs_f64(),
                        true,
                    )
                };
            }
            unsafe {
                CFRunLoopSourceInvalidate(source.0);
                CFRunLoopRemoveSource(run_loop, source.0, kCFRunLoopDefaultMode);
            }
            if let Some(result) = result {
                routes.extend(unsafe { parse(result.0, target, false) });
            }
            continue;
        }
        let protocol = if unsafe { CFEqual(kind, kCFProxyTypeSOCKS) } {
            "SOCKS5"
        } else if unsafe { CFEqual(kind, kCFProxyTypeHTTPS) || CFEqual(kind, kCFProxyTypeHTTP) } {
            "PROXY"
        } else {
            continue;
        };
        let Some(host) = string(unsafe { CFDictionaryGetValue(proxy, kCFProxyHostNameKey) }) else {
            continue;
        };
        let port = unsafe { CFDictionaryGetValue(proxy, kCFProxyPortNumberKey) };
        let mut number = 0;
        if !port.is_null()
            && unsafe { CFNumberGetValue(port, 3, &mut number) }
            && (1..=65535).contains(&number)
        {
            let host = if host.contains(':') {
                format!("[{host}]")
            } else {
                host
            };
            routes.push(format!("{protocol} {host}:{number}"));
        }
    }
    routes
}
