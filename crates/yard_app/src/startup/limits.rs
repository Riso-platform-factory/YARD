use std::io::{self, Write as _};
use yard_product::Product;

pub(super) fn refuse_root(product: Product) {
    let variable = product.allow_root_variable();
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let is_root = unsafe { libc::geteuid() } == 0;
    if root_refusal(is_root, std::env::var(&variable).ok().as_deref()) {
        // `eprintln!` panics when nothing reads standard error, which would
        // change the exit code.
        writeln!(
            io::stderr(),
            "{} cannot run as root. Set {variable}=true to allow it.",
            product.name
        )
        .ok();
        std::process::exit(1);
    }
}

pub fn root_refusal(is_root: bool, allow: Option<&str>) -> bool {
    is_root && allow != Some("true")
}

pub fn target_limit(soft: u64, hard: u64, macos: bool) -> Option<u64> {
    let target = hard.min(if macos { 10_240 } else { 65_536 });
    (soft < target).then_some(target)
}

pub fn raise_open_file_limit() {
    let _group = tracing::info_span!("open-file-limit").entered();
    let mut limits = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: limits is writable for the duration of the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) } != 0 {
        log::warn!(
            "could not read the open file limit: {}",
            io::Error::last_os_error()
        );
        return;
    }
    raise(limits.rlim_cur as _, limits.rlim_max as _, |target| {
        limits.rlim_cur = target as libc::rlim_t;
        // SAFETY: limits is initialized, with the original hard limit.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limits) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    });
}

#[cfg(feature = "test-support")]
pub fn raise_open_file_limit_with(soft: u64, hard: u64, set: impl FnOnce(u64) -> io::Result<()>) {
    let _group = tracing::info_span!("open-file-limit").entered();
    raise(soft, hard, set);
}

fn raise(soft: u64, hard: u64, set: impl FnOnce(u64) -> io::Result<()>) {
    let Some(target) = target_limit(soft, hard, cfg!(target_os = "macos")) else {
        tracing::debug!(soft, "kept");
        return;
    };
    match set(target) {
        Ok(()) => tracing::debug!(from = soft, to = target, "raised"),
        Err(error) => log::warn!("could not raise the open file limit: {error}"),
    }
}
