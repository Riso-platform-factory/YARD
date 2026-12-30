use super::Extension;
use gpui::{App, AppContext, ClipboardItem, Global, GpuSpecs, Window};
use tracing::Instrument as _;
use yard_product::Product;
use yard_ui::{Toast, ToastKind};

struct AppProduct(Product);
impl Global for AppProduct {}

/// Supplies the application identity used by Copy System Information.
pub fn set_product(cx: &mut App, product: Product) {
    cx.set_global(AppProduct(product));
}

pub(super) fn copy(window: Option<&mut Window>, cx: &mut App) {
    let gpu = window.as_deref().and_then(Window::gpu_specs);
    let handle = window.map(|window| window.window_handle());
    let span = tracing::info_span!("copy-system-info", gpu = gpu.is_some());
    let Some(&AppProduct(product)) = cx.try_global::<AppProduct>() else {
        span.in_scope(|| log::error!("application product has not been set"));
        return;
    };
    #[cfg(target_os = "macos")]
    let os = "macOS".to_owned();
    #[cfg(target_os = "windows")]
    let os = "Windows".to_owned();
    #[cfg(target_os = "linux")]
    let os = format!("Linux {}", cx.compositor_name());
    #[cfg(target_os = "freebsd")]
    let os = format!("FreeBSD {}", cx.compositor_name());

    let text =
        cx.background_spawn(async move { system_info(product, &os, gpu) }.instrument(span.clone()));
    cx.spawn(async move |cx| {
        async move {
            let text = text.await;
            cx.update(|cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                tracing::debug!("copied system information");
                if let Some(handle) = handle {
                    // The originating window may have closed while gathering the OS version.
                    handle
                        .update(cx, |_, window, cx| {
                            let toast = Toast::localized(ToastKind::Info, |cx| {
                                yard_i18n::t(cx, "yard_shell.system_info.copied")
                            });
                            Extension::shell().show_toast(toast, window, cx);
                        })
                        .ok();
                }
            });
        }
        .instrument(span)
        .await
    })
    .detach();
}

fn system_info(product: Product, os: &str, gpu: Option<GpuSpecs>) -> String {
    let version = os_version().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        log::warn!("could not read the operating system version");
        "unknown".to_owned()
    });
    let mut text = format!(
        "{} {}\nOS: {os} {version}\nArchitecture: {}",
        product.name,
        product.version,
        std::env::consts::ARCH
    );
    if let Some(gpu) = gpu {
        text.push_str(&format!(
            "\nGPU: {} || {} || {}",
            gpu.device_name, gpu.driver_name, gpu.driver_info
        ));
    }
    text
}

#[cfg(target_os = "macos")]
fn os_version() -> Option<String> {
    let version = objc2_foundation::NSProcessInfo::processInfo()
        .operatingSystemVersionString()
        .to_string();
    let version = version.trim_start_matches("Version ");
    Some(version.split(" (Build ").next()?.trim().to_owned())
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
fn os_version() -> Option<String> {
    for path in ["/etc/os-release", "/usr/lib/os-release"] {
        let Ok(contents) = std::fs::read_to_string(path) else {
            continue;
        };
        if let Some(name) = contents
            .lines()
            .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        {
            let name = name.trim().trim_matches(['"', '\'']).trim();
            if !name.is_empty() {
                return Some(name.to_owned());
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn os_version() -> Option<String> {
    use windows::Wdk::System::SystemServices::RtlGetVersion;
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: info is writable and its size identifies the structure to RtlGetVersion.
    let status = unsafe { RtlGetVersion(&mut info) };
    status.is_ok().then(|| {
        format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        )
    })
}
