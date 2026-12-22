//! YARD#140: where the Linux desktop's proxy settings come from, through the
//! seam `yard_http::desktop_source_for_tests`:
//!
//! ```ignore
//! pub fn desktop_source_for_tests(
//!     desktop: &str,              // the value of `XDG_CURRENT_DESKTOP`
//!     flatpak: bool,              // whether `/.flatpak-info` exists
//!     kde_file: KdeFile<'_>,      // Text(&str) | Missing | Unreadable
//!     gsettings: GsettingsRun<'_>, // Output(&str) | ProgramMissing | NoSchema | TimedOut | Failed
//! ) -> Result<Option<(&'static str, String)>, String>
//! ```
//!
//! `Ok(Some((kind, text)))` is what `proxy_routes_for_tests` takes as
//! `desktop`; `Ok(None)` is no settings source; `Err` is the proxy error.
#![allow(dead_code)]

/// What the seam returns: the settings' kind and text, no source, or a refusal.
pub type SourceResult = Result<Option<(&'static str, String)>, String>;

/// The `kioslaverc` a readable KDE file holds. Its host must never be logged.
pub const KDE_TEXT: &str =
    "[Proxy Settings]\nProxyType=1\nhttpsProxy=http://secret-kde-host.example 8443\n";
/// What a successful `gsettings` run prints. Its host must never be logged.
pub const GNOME_TEXT: &str = "org.gnome.system.proxy mode 'manual'\norg.gnome.system.proxy.https host 'secret-gnome-host.example'\norg.gnome.system.proxy.https port 8443\n";

/// What reading `kioslaverc` gave.
#[derive(Clone, Copy, Debug)]
pub enum Kde {
    Text,
    Missing,
    Unreadable,
}

/// What running `gsettings list-recursively org.gnome.system.proxy` gave.
#[derive(Clone, Copy, Debug)]
pub enum Gsettings {
    Output,
    ProgramMissing,
    NoSchema,
    TimedOut,
    Failed,
}

/// Why the settings could not be used. Each cause has its own text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    GsettingsTimedOut,
    GsettingsFailed,
    KdeFileUnreadable,
    FlatpakWithoutSource,
}

impl Cause {
    /// Words of which the cause's text holds at least one, in lowercase.
    pub fn words(self) -> &'static [&'static str] {
        match self {
            Self::GsettingsTimedOut => &["timed out", "timeout", "time out"],
            Self::GsettingsFailed => &["failed", "failure"],
            Self::KdeFileUnreadable => &["kioslaverc", "unreadable", "be read"],
            Self::FlatpakWithoutSource => &["flatpak", "sandbox"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    /// No settings source: no proxy is configured.
    NoSource,
    /// The KDE file, as read.
    KdeSettings,
    /// The `gsettings` output, as printed.
    GnomeSettings,
    /// The request fails closed.
    Refused(Cause),
}

#[derive(Clone, Copy, Debug)]
pub struct SourceCase {
    pub name: &'static str,
    pub desktop: &'static str,
    pub flatpak: bool,
    pub kde: Kde,
    pub gsettings: Gsettings,
    pub expected: Expected,
}

const fn case(
    name: &'static str,
    desktop: &'static str,
    flatpak: bool,
    kde: Kde,
    gsettings: Gsettings,
    expected: Expected,
) -> SourceCase {
    SourceCase {
        name,
        desktop,
        flatpak,
        kde,
        gsettings,
        expected,
    }
}

pub fn source_cases() -> Vec<SourceCase> {
    use Expected::{GnomeSettings, KdeSettings, NoSource, Refused};
    use Gsettings::{Failed, NoSchema, Output, ProgramMissing, TimedOut};
    use Kde::{Missing, Text, Unreadable};
    vec![
        // On a GNOME or KDE desktop, no `kioslaverc` and no `gsettings`
        // program or no `org.gnome.system.proxy` schema: no proxy configured.
        case(
            "kde-no-gsettings",
            "KDE",
            false,
            Missing,
            ProgramMissing,
            NoSource,
        ),
        case("kde-no-schema", "KDE", false, Missing, NoSchema, NoSource),
        case(
            "gnome-no-gsettings",
            "GNOME",
            false,
            Missing,
            ProgramMissing,
            NoSource,
        ),
        case(
            "gnome-no-schema",
            "GNOME",
            false,
            Missing,
            NoSchema,
            NoSource,
        ),
        case(
            "ubuntu-gnome-no-schema",
            "ubuntu:GNOME",
            false,
            Missing,
            NoSchema,
            NoSource,
        ),
        // Another desktop's settings are not read: unchanged.
        case(
            "xfce-no-gsettings",
            "XFCE",
            false,
            Missing,
            ProgramMissing,
            NoSource,
        ),
        case(
            "xfce-gsettings-failed",
            "XFCE",
            false,
            Missing,
            Failed,
            NoSource,
        ),
        case(
            "no-desktop-no-gsettings",
            "",
            false,
            Missing,
            ProgramMissing,
            NoSource,
        ),
        // A readable source is used.
        case("kde-file", "KDE", false, Text, ProgramMissing, KdeSettings),
        case(
            "kde-file-before-gsettings",
            "KDE",
            false,
            Text,
            Output,
            KdeSettings,
        ),
        case(
            "kde-file-with-gsettings-timed-out",
            "KDE",
            false,
            Text,
            TimedOut,
            KdeSettings,
        ),
        case(
            "kde-without-file-reads-gsettings",
            "KDE",
            false,
            Missing,
            Output,
            GnomeSettings,
        ),
        case(
            "gnome-gsettings",
            "GNOME",
            false,
            Missing,
            Output,
            GnomeSettings,
        ),
        case(
            "ubuntu-gnome-gsettings",
            "ubuntu:GNOME",
            false,
            Missing,
            Output,
            GnomeSettings,
        ),
        case(
            "gnome-gsettings-before-kde-file",
            "GNOME",
            false,
            Text,
            Output,
            GnomeSettings,
        ),
        // Settings that exist but cannot be read fail closed.
        case(
            "kde-gsettings-timed-out",
            "KDE",
            false,
            Missing,
            TimedOut,
            Refused(Cause::GsettingsTimedOut),
        ),
        case(
            "gnome-gsettings-timed-out",
            "GNOME",
            false,
            Missing,
            TimedOut,
            Refused(Cause::GsettingsTimedOut),
        ),
        case(
            "kde-gsettings-failed",
            "KDE",
            false,
            Missing,
            Failed,
            Refused(Cause::GsettingsFailed),
        ),
        case(
            "gnome-gsettings-failed",
            "GNOME",
            false,
            Missing,
            Failed,
            Refused(Cause::GsettingsFailed),
        ),
        case(
            "kde-file-unreadable",
            "KDE",
            false,
            Unreadable,
            ProgramMissing,
            Refused(Cause::KdeFileUnreadable),
        ),
        case(
            "kde-file-unreadable-no-schema",
            "KDE",
            false,
            Unreadable,
            NoSchema,
            Refused(Cause::KdeFileUnreadable),
        ),
        // The desktop's own source is read first, and the other one only when
        // the first is absent. A first source that cannot be read fails
        // closed: the other desktop's settings are no fallback.
        case(
            "gnome-gsettings-failed-with-kde-file",
            "GNOME",
            false,
            Text,
            Failed,
            Refused(Cause::GsettingsFailed),
        ),
        case(
            "gnome-gsettings-timed-out-with-kde-file",
            "GNOME",
            false,
            Text,
            TimedOut,
            Refused(Cause::GsettingsTimedOut),
        ),
        case(
            "kde-file-unreadable-with-gsettings",
            "KDE",
            false,
            Unreadable,
            Output,
            Refused(Cause::KdeFileUnreadable),
        ),
        case(
            "gnome-no-gsettings-reads-kde-file",
            "GNOME",
            false,
            Text,
            ProgramMissing,
            KdeSettings,
        ),
        case(
            "gnome-no-schema-reads-kde-file",
            "GNOME",
            false,
            Text,
            NoSchema,
            KdeSettings,
        ),
        // Inside a Flatpak the host's settings cannot be seen: no source
        // fails closed, and a readable source is used as outside.
        case(
            "flatpak-kde-no-gsettings",
            "KDE",
            true,
            Missing,
            ProgramMissing,
            Refused(Cause::FlatpakWithoutSource),
        ),
        case(
            "flatpak-kde-no-schema",
            "KDE",
            true,
            Missing,
            NoSchema,
            Refused(Cause::FlatpakWithoutSource),
        ),
        case(
            "flatpak-gnome-no-gsettings",
            "GNOME",
            true,
            Missing,
            ProgramMissing,
            Refused(Cause::FlatpakWithoutSource),
        ),
        case(
            "flatpak-gnome-no-schema",
            "GNOME",
            true,
            Missing,
            NoSchema,
            Refused(Cause::FlatpakWithoutSource),
        ),
        case(
            "flatpak-kde-file",
            "KDE",
            true,
            Text,
            ProgramMissing,
            KdeSettings,
        ),
        case(
            "flatpak-gnome-gsettings",
            "GNOME",
            true,
            Missing,
            Output,
            GnomeSettings,
        ),
    ]
}

/// The cases that fail closed.
pub fn refused_cases() -> Vec<(SourceCase, Cause)> {
    source_cases()
        .into_iter()
        .filter_map(|case| match case.expected {
            Expected::Refused(cause) => Some((case, cause)),
            _ => None,
        })
        .collect()
}

/// The cases that do not fail: a source, or none.
pub fn accepted_cases() -> Vec<SourceCase> {
    source_cases()
        .into_iter()
        .filter(|case| !matches!(case.expected, Expected::Refused(_)))
        .collect()
}

/// Runs the production source decision on the case's injected inputs.
pub fn source(case: &SourceCase) -> SourceResult {
    yard_http::desktop_source_for_tests(
        case.desktop,
        case.flatpak,
        match case.kde {
            Kde::Text => yard_http::KdeFile::Text(KDE_TEXT),
            Kde::Missing => yard_http::KdeFile::Missing,
            Kde::Unreadable => yard_http::KdeFile::Unreadable,
        },
        match case.gsettings {
            Gsettings::Output => yard_http::GsettingsRun::Output(GNOME_TEXT),
            Gsettings::ProgramMissing => yard_http::GsettingsRun::ProgramMissing,
            Gsettings::NoSchema => yard_http::GsettingsRun::NoSchema,
            Gsettings::TimedOut => yard_http::GsettingsRun::TimedOut,
            Gsettings::Failed => yard_http::GsettingsRun::Failed,
        },
    )
}

/// What is wrong with `text` as the text of `cause`, if anything: it names
/// the cause and the setting to use, and holds no host, path, or setting.
pub fn cause_text_problem(text: &str, cause: Cause) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if !lower.contains("proxy") || !lower.contains("set network.proxy") {
        return Some(format!(
            "not a proxy error naming `network.proxy`: {text:?}"
        ));
    }
    if !cause.words().iter().any(|word| lower.contains(word)) {
        return Some(format!(
            "does not name its cause (one of {:?}): {text:?}",
            cause.words()
        ));
    }
    // No path (`/.flatpak-info`, `~/.config/kioslaverc`), host, or content.
    for private in ["/", "\\", "secret", ".example", "8443", "~", "$"] {
        if lower.contains(private) {
            return Some(format!("holds {private:?}: {text:?}"));
        }
    }
    None
}
