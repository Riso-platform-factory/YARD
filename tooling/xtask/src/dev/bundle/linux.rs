//! `cargo xtask bundle linux`: makes `<name>-<version>-linux-<arch>.tar.gz`,
//! holding `<name>.app/` with the app, its `.desktop` file, its icons, and
//! `install.sh`, from a product config. Laid out as Zed's `script/bundle-linux`
//! lays out `zed.app`; the scripts are YARD's own.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use yard_build_config::BuildConfig;

mod packages;
pub use packages::*;
mod flatpak;
pub use flatpak::*;
mod metainfo;
use metainfo::render_metainfo;

use super::signing::shell_quote;
use super::{
    Arch, Failure, Interrupt, PackageSystem, Runner, Staging, arguments, env_pairs,
    interrupted_at_end, linux_archive_name, make_executable, not_interrupted, package_checks,
    read_product, resolve_package, set_mode, sha256, step, xml_escape,
};

/// The options of `cargo xtask bundle linux`.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct LinuxArgs {
    /// Package format.
    #[arg(long, value_enum, default_value = "tarball")]
    pub format: LinuxFormat,
    /// Generate the manifest and metadata without the source generator.
    #[arg(long)]
    pub manifest_only: bool,
    /// The application package [default: the workspace's one default member].
    #[arg(long, value_name = "NAME")]
    pub package: Option<String>,
    /// The product config [default: product.toml in the application package].
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// The folder the package goes into [default: dist in the repository].
    #[arg(long, value_name = "FOLDER")]
    pub out: Option<PathBuf>,
    /// Builds a review bundle, which runs `dev`, with a product other than
    /// the production one.
    #[arg(long)]
    pub dev: bool,
    /// An environment variable of the review bundle, exported by its
    /// `bin/<name>`. Needs `--dev`.
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
}

/// What `bundle_linux` made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxBundled {
    /// `<out>/<name>.app`, unpacked, for local runs.
    pub app: PathBuf,
    /// `<out>/<name>-<version>-linux-<arch>.tar.gz` and its SHA-256 in hex.
    pub archive: (PathBuf, String),
}

/// The icon sizes, each made only from a source at least as large.
const ICON_SIZES: [u32; 2] = [512, 1024];

/// Packages the selected application as `<out>/<name>.app` and its archive, inside the
/// group `bundle-linux`, with the same config fields and step logging as
/// [`super::bundle_macos`]. `system` is the host's
/// (`std::env::consts::OS`): anything but `linux` is refused at the start.
pub fn bundle_linux(
    options: &LinuxArgs,
    system: &str,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<LinuxBundled, Failure> {
    let _group = tracing::info_span!(
        "bundle-linux",
        config = options
            .config
            .as_deref()
            .map(|path| tracing::field::display(path.display())),
        dev = options.dev,
        format = options.format.as_str()
    )
    .entered();
    let mut config_field = "config";
    let result = bundle(options, system, interrupt, runner, &mut config_field);
    // Reasons returned to callers may contain paths or application-authored XML.
    // The lifecycle trace reports only the phase, result, and checked field name.
    if let Err(failure) = &result {
        if interrupt.is_set() {
            tracing::info!(step = failure.step, "stopped: interrupted");
        } else if failure.step == "config" {
            tracing::info!(
                step = failure.step,
                "refused: invalid product config field `{config_field}`"
            );
        } else if failure.is_refusal() {
            let reason = match failure.reason.as_str() {
                "--env requires --dev" => "--env requires --dev",
                "bundle linux runs only on Linux, and this system is macos" => {
                    "bundle linux runs only on Linux, and this system is macos"
                }
                "bundle linux runs only on Linux, and this system is windows" => {
                    "bundle linux runs only on Linux, and this system is windows"
                }
                _ => "invalid Linux bundle input",
            };
            tracing::info!(step = failure.step, "refused: {reason}");
        } else {
            // A tool's numeric exit status is useful and contains no paths or
            // captured output. Other errors remain available to the caller.
            let status = failure
                .reason
                .split_once(" exited with exit status: ")
                .filter(|(tool, _)| matches!(*tool, "cargo" | "tar" | "sha256sum"))
                .and_then(|(tool, status)| status.parse::<i32>().ok().map(|status| (tool, status)));
            if let Some((tool, status)) = status {
                log::error!(
                    "failed at {}: {tool} exited with exit status: {status}",
                    failure.step
                );
            } else {
                log::error!("failed at {}", failure.step);
            }
        }
    }
    result
}

fn bundle(
    options: &LinuxArgs,
    system: &str,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
    config_field: &mut &'static str,
) -> Result<LinuxBundled, Failure> {
    tracing::debug!("arguments");
    if options.format != LinuxFormat::Tarball || options.manifest_only {
        return Err(Failure::new(
            "arguments",
            match options.format {
                LinuxFormat::Deb | LinuxFormat::Rpm => {
                    ".deb and .rpm require the package entry point"
                }
                _ => "Flatpak and --manifest-only require the Flatpak generator entry point",
            },
        ));
    }
    let arch = Arch::host()?;
    if system != "linux" {
        return Err(Failure::new(
            "arguments",
            format!("bundle linux runs only on Linux, and this system is {system}"),
        ));
    }
    let (config, out) = arguments(
        options.config.as_deref(),
        options.out.as_deref(),
        options.dev,
        &options.env,
    )?;
    let (target, config, _) = resolve_package(
        options.package.as_deref(),
        options.dev,
        config,
        &[],
        interrupt,
        runner,
    )?;
    super::log_package(&target, &config);

    tracing::debug!("config");
    let product = read_product(&config, options.dev, true).inspect_err(|failure| {
        *config_field = config_refusal_field(&failure.reason, &config);
    })?;
    package_checks(&config, &product, PackageSystem::Linux, arch).map_err(|reason| {
        *config_field = config_refusal_field(&reason, &config);
        Failure::new("config", reason)
    })?;
    let metainfo = render_metainfo(&product).map_err(|reason| {
        *config_field = "release.linux.metainfo";
        Failure::new("config", reason)
    })?;
    tracing::debug!(
        categories = product.linux.categories.len(),
        comment = product.linux.comment.is_some(),
        metainfo = metainfo.is_some(),
        "metadata"
    );

    // Without debug data, as Zed's is.
    super::check_stages(&[], interrupt, runner)?;
    let binary = super::Build {
        target: &target,
        config: &config,
        dev: options.dev,
        envs: &[("CARGO_PROFILE_RELEASE_STRIP", "debuginfo")],
        removed: &[],
    }
    .compile_with_paths(None, false, interrupt, runner)?;
    tracing::debug!("built");

    step("icon", interrupt)?;
    let result = super::staged(&out, "icon", "linux", |staging| {
        in_temp(
            staging,
            &product,
            options,
            &binary,
            &out,
            metainfo.as_deref(),
            interrupt,
            runner,
        )
    });
    interrupted_at_end(result, interrupt)
}

// The reader returns text, not a structured error. Strip only an exact known
// config path, then inspect the leading field slot (never quoted values later
// in the reason). Return only static schema names: unknown keys, paths, values,
// and arbitrary text cannot become part of the bundle's refusal event.
// TODO(structured-config-errors): Have the reader return the field as data so this list goes away;
// unblocked when yard_build_config/config is next changed.
// https://github.com/Riso-platform-factory/YARD/issues/72
fn config_refusal_field(reason: &str, config: &Path) -> &'static str {
    let production = super::repository().join(super::PRODUCTION_CONFIG);
    let detail = [config, production.as_path()].into_iter().find_map(|path| {
        reason
            .strip_prefix(&format!("product config {}: ", path.display()))
            .or_else(|| reason.strip_prefix(&format!("{}: ", path.display())))
    });
    let Some(detail) = detail else {
        return "config";
    };
    let field = detail
        .strip_prefix("unknown key ")
        .or_else(|| detail.strip_prefix("--dev requires a "))
        .unwrap_or(detail)
        .strip_prefix('`')
        .and_then(|detail| detail.split_once('`').map(|(field, _)| field))
        .unwrap_or_else(|| detail.split_whitespace().next().unwrap_or("config"));
    // Prefer the most specific known field. Dynamic keys (including language
    // tags and unknown keys) are represented by their enclosing schema field.
    const FIELDS: &[&str] = &[
        "name",
        "version",
        "identifier",
        "url_scheme",
        "icon",
        "update_url",
        "file_types",
        "release",
        "release.linux",
        "release.linux.comment",
        "release.linux.categories",
        "release.linux.metainfo",
        "release.linux.network",
        "release.linux.license",
        "release.linux.license_file",
        "release.linux.description",
        "release.linux.maintainer",
        "release.macos",
        "release.macos.dmg",
        "release.macos.universal",
        "release.macos.entitlements",
        "release.macos.signing",
        "release.macos.signing.identity",
        "release.macos.signing.notarize",
        "release.windows",
        "release.windows.signing",
        "release.windows.signing.timestamp_url",
        "release.windows.msix",
        "release.windows.msix.identity_name",
        "release.windows.msix.publisher",
        "release.windows.msix.publisher_display_name",
        "release.windows.msix.version",
        "permissions",
        "permissions.macos",
        "permissions.macos.development_region",
        "permissions.macos.usage_descriptions",
        "permissions.macos.localizations",
        "permissions.macos.resource_access",
        "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        "permissions.macos.usage_descriptions.NSMicrophoneUsageDescription",
        "permissions.macos.usage_descriptions.NSLocationUsageDescription",
        "permissions.macos.usage_descriptions.NSContactsUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsFullAccessUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsWriteOnlyAccessUsageDescription",
        "permissions.macos.usage_descriptions.NSCalendarsUsageDescription",
        "permissions.macos.usage_descriptions.NSPhotoLibraryUsageDescription",
        "permissions.macos.usage_descriptions.NSPhotoLibraryAddUsageDescription",
        "permissions.macos.usage_descriptions.NSBluetoothAlwaysUsageDescription",
        "permissions.macos.usage_descriptions.NSLocalNetworkUsageDescription",
        "permissions.macos.usage_descriptions.NSScreenCaptureUsageDescription",
        "permissions.macos.usage_descriptions.NSAudioCaptureUsageDescription",
        "permissions.macos.usage_descriptions.NSAppleEventsUsageDescription",
        "permissions.macos.usage_descriptions.NSSpeechRecognitionUsageDescription",
        "permissions.macos.usage_descriptions.NSMotionUsageDescription",
    ];
    FIELDS
        .iter()
        .copied()
        .filter(|known| {
            field == *known
                || field
                    .strip_prefix(known)
                    .is_some_and(|tail| tail.starts_with(['.', '[']))
        })
        .max_by_key(|known| known.len())
        .unwrap_or("config")
}

/// The steps that work in the staging folder: the icons, the bundle, and the
/// archive; then, unless the run was interrupted, the app and the archive
/// are published together.
#[allow(clippy::too_many_arguments)]
fn in_temp(
    staging: &mut Staging,
    product: &BuildConfig,
    options: &LinuxArgs,
    binary: &Path,
    out: &Path,
    metainfo: Option<&str>,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<LinuxBundled, Failure> {
    let name = yard_product::file_name(&product.name);
    let temp = staging.path.clone();
    let icons = make_icons(&temp, &product.icon, &ICON_SIZES)
        .map_err(|reason| Failure::new("icon", reason))?;

    step("bundle", interrupt)?;
    let app = lay_out(product, options, binary, &temp, &icons, metainfo).map_err(|error| {
        Failure::new("bundle", format!("could not lay out the bundle: {error}"))
    })?;

    step("archive", interrupt)?;
    let archive = |reason| Failure::new("archive", reason);
    let staged = temp.join("release.tar.gz");
    runner
        .run(
            Command::new("tar")
                .arg("-czf")
                .arg(&staged)
                .arg("-C")
                .arg(&temp)
                .arg(format!("{name}.app")),
        )
        .map_err(archive)?;
    // The digest comes from the staged archive, so no published archive
    // lacks one.
    let digest = sha256(&["sha256sum"], &staged, runner).map_err(archive)?;

    // Both are published together, or neither is.
    not_interrupted("publish", interrupt)?;
    let destination = out.join(format!("{name}.app"));
    tracing::debug!("publish");
    staging
        .publish(&app, &destination)
        .map_err(|reason| Failure::new("bundle", reason))?;
    let published = out.join(linux_archive_name(
        &name,
        &product.version,
        std::env::consts::ARCH,
    ));
    staging.publish(&staged, &published).map_err(archive)?;
    tracing::debug!(sha256 = digest, "archived");
    Ok(LinuxBundled {
        app: destination,
        archive: (published, digest),
    })
}

/// Makes `<temp>/icon-<size>.png` from the PNG for each supplied size
/// that is not larger than it, never scaling up.
pub(super) fn make_icons(
    temp: &Path,
    icon: &Path,
    sizes: &[u32],
) -> Result<Vec<(u32, PathBuf)>, String> {
    let source =
        image::open(icon).map_err(|error| format!("could not read {}: {error}", icon.display()))?;
    let mut icons = Vec::new();
    for &size in sizes {
        if size > source.width() {
            tracing::debug!(size, "the icon is smaller: not made");
            continue;
        }
        let path = temp.join(format!("icon-{size}.png"));
        if size == source.width() {
            fs::copy(icon, &path)
                .map_err(|error| format!("could not copy {}: {error}", icon.display()))?;
        } else {
            source
                .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                .save(&path)
                .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        }
        tracing::debug!(size, "icon");
        icons.push((size, path));
    }
    Ok(icons)
}

/// Lays out `<folder>/<name>.app`: the binary (behind a wrapper running `dev`
/// with `--dev`), the `.desktop` file, the icons, and `install.sh`.
fn lay_out(
    product: &BuildConfig,
    options: &LinuxArgs,
    binary: &Path,
    folder: &Path,
    icons: &[(u32, PathBuf)],
    metainfo: Option<&str>,
) -> io::Result<PathBuf> {
    let name = yard_product::file_name(&product.name);
    let app = folder.join(format!("{name}.app"));
    fs::create_dir_all(app.join("bin"))?;
    super::write_notices(&app)?;
    let executable = app.join("bin").join(&name);
    if options.dev {
        let real = app.join("libexec").join(&name);
        fs::create_dir_all(app.join("libexec"))?;
        fs::copy(binary, &real)?;
        make_executable(&real)?;
        let env = env_pairs(&options.env).map_err(io::Error::other)?;
        fs::write(&executable, wrapper(&name, &env))?;
    } else {
        fs::copy(binary, &executable)?;
    }
    make_executable(&executable)?;

    let applications = app.join("share/applications");
    fs::create_dir_all(&applications)?;
    let desktop = applications.join(format!("{}.desktop", product.identifier));
    fs::write(&desktop, desktop_entry(product))?;
    set_mode(&desktop, 0o644)?;
    if let Some(xml) = metainfo {
        let directory = app.join("share/metainfo");
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("{}.metainfo.xml", product.identifier));
        fs::write(&path, xml)?;
        set_mode(&path, 0o644)?;
    }

    if !product.file_types.is_empty() {
        let packages = app.join("share/mime/packages");
        fs::create_dir_all(&packages)?;
        let package = packages.join(format!("{}.xml", product.identifier));
        fs::write(&package, mime_package(product))?;
        set_mode(&package, 0o644)?;
    }

    for (size, icon) in icons {
        let apps = app.join(format!("share/icons/hicolor/{size}x{size}/apps"));
        fs::create_dir_all(&apps)?;
        let target = apps.join(format!("{}.png", product.identifier));
        fs::rename(icon, &target)?;
        set_mode(&target, 0o644)?;
    }

    let install = app.join("install.sh");
    fs::write(&install, install_script(product, options.dev))?;
    make_executable(&install)?;
    Ok(app)
}

/// `bin/<name>` of a review bundle: it exports the `--env` values and runs
/// `libexec/<name>` with `dev`. It follows the links to itself first, so it
/// also runs through `~/.local/bin/<name>`, and finds `libexec/<name>` before
/// it exports anything.
fn wrapper(name: &str, env: &[(&str, &str)]) -> String {
    let mut text = String::from(
        "#!/bin/sh\n\
         self=$0\n\
         while [ -L \"$self\" ]; do\n\
         \x20   link=$(readlink \"$self\")\n\
         \x20   case $link in\n\
         \x20   /*) self=$link ;;\n\
         \x20   *) self=$(dirname \"$self\")/$link ;;\n\
         \x20   esac\n\
         done\n",
    );
    // The path is found before an `--env PATH=…` can hide `dirname`.
    text.push_str(&format!(
        "real=\"$(dirname \"$self\")/../libexec/{name}\"\n"
    ));
    for (key, value) in env {
        text.push_str(&format!("export {key}={}\n", shell_quote(value)));
    }
    text.push_str("exec \"$real\" dev \"$@\"\n");
    text
}

/// The keys and values of the `.desktop` file in the bundle, in order, each
/// value escaped.
fn desktop_fields(product: &BuildConfig) -> Vec<(&'static str, String)> {
    let name = yard_product::file_name(&product.name);
    let mut mime_types = desktop_list_escape(&format!("x-scheme-handler/{}", product.url_scheme));
    mime_types.push(';');
    for file_type in &product.file_types {
        mime_types.push_str(&desktop_list_escape(&file_type.mime_type));
        mime_types.push(';');
    }
    let mut fields = vec![
        ("Version", "1.0".into()),
        ("Type", "Application".into()),
        ("Name", desktop_escape(&product.name)),
        ("Exec", format!("{name} %U")),
        ("TryExec", name),
        ("Icon", product.identifier.clone()),
        ("StartupNotify", "true".into()),
        ("StartupWMClass", desktop_escape(&product.identifier)),
        ("MimeType", mime_types),
    ];
    if let Some(comment) = &product.linux.comment {
        fields.push(("Comment", desktop_escape(comment)));
    }
    if !product.linux.categories.is_empty() {
        let mut categories = String::new();
        for category in &product.linux.categories {
            categories.push_str(&desktop_list_escape(category));
            categories.push(';');
        }
        fields.push(("Categories", categories));
    }
    fields
}

/// The text of `share/applications/<identifier>.desktop`.
pub fn desktop_entry(product: &BuildConfig) -> String {
    let mut text = String::from("[Desktop Entry]\n");
    for (key, value) in desktop_fields(product) {
        text.push_str(&format!("{key}={value}\n"));
    }
    text
}

fn mime_package(product: &BuildConfig) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n",
    );
    for file_type in &product.file_types {
        let mime_type = xml_escape(&file_type.mime_type);
        let name = xml_escape(&file_type.name);
        writeln!(xml, "    <mime-type type=\"{mime_type}\">").unwrap();
        writeln!(xml, "        <comment>{name}</comment>").unwrap();
        for extension in &file_type.extensions {
            writeln!(xml, "        <glob pattern=\"*.{extension}\"/>").unwrap();
        }
        xml.push_str("    </mime-type>\n");
    }
    xml.push_str("</mime-info>\n");
    xml
}

/// A string value of a desktop entry, escaped as the Desktop Entry
/// Specification says: a backslash, a line break, a tab, and a carriage
/// return always, and a space where the reader would drop it, first or last.
fn desktop_escape(value: &str) -> String {
    let last = value.chars().count().saturating_sub(1);
    let mut escaped = String::with_capacity(value.len());
    for (index, c) in value.chars().enumerate() {
        match c {
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\t' => escaped.push_str("\\t"),
            '\r' => escaped.push_str("\\r"),
            ' ' if index == 0 || index == last => escaped.push_str("\\s"),
            c => escaped.push(c),
        }
    }
    escaped
}

fn desktop_list_escape(value: &str) -> String {
    desktop_escape(value).replace(';', "\\;")
}

/// The text of `install.sh`, with the config's values in it.
fn install_script(product: &BuildConfig, dev: bool) -> String {
    let name = yard_product::file_name(&product.name);
    let binary = if dev {
        format!("libexec/{name}")
    } else {
        format!("bin/{name}")
    };
    let mut desktop = String::from("    printf '%s\\n' '[Desktop Entry]'\n");
    for (key, value) in desktop_fields(product) {
        desktop.push_str(&match key {
            "Exec" => {
                "    printf 'Exec=%s %%U\\n' \"$(exec_argument \"$app/bin/$name\")\"\n".into()
            }
            "TryExec" => {
                "    printf 'TryExec=%s\\n' \"$(desktop_string \"$app/bin/$name\")\"\n".into()
            }
            "Icon" => "    printf 'Icon=%s\\n' \"$(desktop_string \"$icon\")\"\n".into(),
            key => format!(
                "    printf '%s\\n' {}\n",
                shell_quote(&format!("{key}={value}"))
            ),
        });
    }
    INSTALL_SCRIPT
        .replace("@PRODUCT@", &shell_quote(&product.name))
        .replace("@NAME@", &shell_quote(&name))
        .replace("@IDENTIFIER@", &shell_quote(&product.identifier))
        .replace("@BINARY@", &shell_quote(&binary))
        .replace("@DESKTOP@\n", &desktop)
}

/// `install.sh`, before the values are put in.
const INSTALL_SCRIPT: &str = r##"#!/bin/sh
# Installs this app for the current user, from the folder this script is in:
# the app in ~/.local/<name>.app, the command ~/.local/bin/<name>, and the
# menu entry in $XDG_DATA_HOME/applications (else ~/.local/share/applications).
# Made by `cargo xtask bundle linux`.
set -eu

product=@PRODUCT@
name=@NAME@
identifier=@IDENTIFIER@
binary=@BINARY@

here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
if [ ! -f "$here/bin/$name" ]; then
    echo "install.sh: $here holds no bin/$name; run the install.sh of an unpacked $name.app" >&2
    exit 1
fi

local_dir="$HOME/.local"
app="$local_dir/$name.app"
bin_dir="$local_dir/bin"
data="${XDG_DATA_HOME:-}"
case $data in
/*) ;;
*) data="$HOME/.local/share" ;;
esac
applications="$data/applications"
icon="$app/share/icons/hicolor/512x512/apps/$identifier.png"
mime_package="$data/mime/packages/$identifier.xml"
case "$app$applications" in
*'
'*)
    echo "install.sh: the install folders must not hold a line break" >&2
    exit 1
    ;;
esac

# A string value of a desktop entry: each backslash doubled.
desktop_string() {
    printf '%s' "$1" | sed 's/\\/\\\\/g'
}

# One argument of Exec, as the Desktop Entry Specification asks: in double
# quotes only when it holds a character the spec reserves, since the generic
# xdg-open of xdg-utils 1.1.3 does not unquote it.
exec_argument() {
    case $1 in
    *[[:space:]]* | *'"'* | *"'"* | *'\'* | *'>'* | *'<'* | *'~'* | *'|'* | *'&'* | \
        *';'* | *'$'* | *'*'* | *'?'* | *'#'* | *'('* | *')'* | *'`'*)
        printf '"%s"' "$(printf '%s' "$1" | sed -e 's/[\\"`$]/\\&/g' -e 's/%/%%/g' | sed 's/\\/\\\\/g')"
        ;;
    *)
        printf '%s' "$1" | sed 's/%/%%/g'
        ;;
    esac
}

# The new app is copied beside the old one, then renamed into place. The old
# one is kept until every step has succeeded: a failure or a signal before the
# end removes the new one and puts the old one back.
new="$local_dir/.$name.app.new-$$"
old="$local_dir/.$name.app.old-$$"
replaced=
linked=
desktop_temp=
mime_temp=
mime_previous=
mime_changed=
finished=
clean_up() {
    set +e
    if [ -n "$desktop_temp" ]; then
        rm -f "$desktop_temp"
    fi
    if [ -n "$mime_temp" ]; then
        rm -f "$mime_temp"
    fi
    if [ -n "$mime_changed" ] && [ -z "$finished" ]; then
        if [ -n "$mime_previous" ]; then
            mv "$mime_previous" "$mime_package"
        else
            rm -f "$mime_package"
        fi
    fi
    if [ -n "$mime_previous" ]; then
        rm -f "$mime_previous"
    fi
    if [ -n "$finished" ]; then
        return
    fi
    rm -rf "$new"
    if [ -n "$replaced" ]; then
        rm -rf "$app"
        if [ -e "$old" ]; then
            mv "$old" "$app"
        elif [ -n "$linked" ]; then
            rm -f "$bin_dir/$name"
        fi
    elif [ -e "$old" ] && [ ! -e "$app" ]; then
        mv "$old" "$app"
    fi
}
trap clean_up EXIT
trap 'exit 1' HUP INT TERM

mkdir -p "$local_dir"
rm -rf "$new" "$old"
cp -R "$here" "$new"
if [ -e "$app" ] || [ -L "$app" ]; then
    mv "$app" "$old"
fi
# Set first, so a signal right after the rename still undoes it.
replaced=1
if ! mv "$new" "$app"; then
    echo "install.sh: could not move the new $name.app into $local_dir" >&2
    exit 1
fi

mkdir -p "$bin_dir"
linked=1
rm -f "$bin_dir/$name"
ln -s "$app/bin/$name" "$bin_dir/$name"

mkdir -p "$applications"
desktop="$applications/$identifier.desktop"
desktop_temp=$(mktemp "$applications/.$identifier.desktop.XXXXXX")
{
@DESKTOP@
} >"$desktop_temp"
chmod 644 "$desktop_temp"

# Publish the MIME package before the desktop entry. Keep its previous
# contents until the desktop entry is in place, so a failed rename can be
# retried without leaving the two declarations out of sync.
mime_source="$app/share/mime/packages/$identifier.xml"
if [ -f "$mime_source" ] || [ -e "$mime_package" ] || [ -L "$mime_package" ]; then
    packages="$data/mime/packages"
    mkdir -p "$packages"
    if [ -e "$mime_package" ] || [ -L "$mime_package" ]; then
        mime_previous=$(mktemp "$packages/.$identifier.previous.XXXXXX")
        cp -fPp "$mime_package" "$mime_previous"
    fi
    if [ -f "$mime_source" ]; then
        mime_temp=$(mktemp "$packages/.$identifier.xml.XXXXXX")
        cat "$mime_source" >"$mime_temp"
        chmod 644 "$mime_temp"
        mime_changed=1
        mv "$mime_temp" "$mime_package"
        mime_temp=
    else
        mime_changed=1
        rm -f "$mime_package"
    fi
fi

mv "$desktop_temp" "$desktop"
desktop_temp=

if [ -n "$mime_changed" ] && command -v update-mime-database >/dev/null 2>&1; then
    update-mime-database "$data/mime" ||
        echo "install.sh: warning: update-mime-database failed" >&2
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications" ||
        echo "install.sh: warning: update-desktop-database failed" >&2
fi

if command -v ldd >/dev/null 2>&1; then
    missing=$(ldd "$app/$binary" 2>/dev/null | awk '/=> not found/ { print "    " $1 }' || true)
    if [ -n "$missing" ]; then
        echo "install.sh: warning: this system lacks libraries $product needs:" >&2
        printf '%s\n' "$missing" >&2
        echo "Install them with the system's package manager, or $product will not start." >&2
    fi
fi

case "$app/bin/$name" in
*%* | *[[:space:]]*)
    echo "install.sh: warning: $app/bin/$name holds a space or a %: the command $bin_dir/$name works, but the menu entry and xdg-open may not start $product from this path." >&2
    ;;
esac

finished=1
rm -rf "$old"
echo "Installed $product in $app"
case ":${PATH:-}:" in
*":$bin_dir:"*)
    echo "Start it from the applications menu, or with: $name"
    ;;
*)
    echo "Start it from the applications menu, or with: $bin_dir/$name"
    echo "$bin_dir is not on PATH; add it to run $name by its name."
    ;;
esac
"##;
