//! MSIX manifest preview on every host, and packing and signing on Windows.

use sha2::{Digest as _, Sha256};
use std::{fmt::Write as _, fs, path::PathBuf, process::Command};
use yard_build_config::{BuildConfig, is_xml_text, valid_msix_version};

use super::super::{arguments, not_interrupted, resolve_package, staged, step};
use super::{
    WindowsArgs, WindowsHost, WindowsSecrets, publish_symbols, stage_symbols, windows_release_name,
};
use crate::{Failure, Interrupt, Runner};

/// The published package with its SHA-256 digest and the optional symbols folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsixBundled {
    pub msix: (PathBuf, String),
    pub symbols: Option<PathBuf>,
}

/// Publishes an x64 MSIX and optional symbols folder, signing and verifying sideload packages.
pub fn bundle_windows_msix(
    options: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<MsixBundled, Failure> {
    let _group = tracing::info_span!(
        "bundle-windows",
        config = options
            .config
            .as_deref()
            .map(|path| tracing::field::display(path.display())),
        dev = options.dev,
        format = options.format.name()
    )
    .entered();
    let result = pack(options, host, secrets, interrupt, runner).map_err(|failure| {
        if interrupt.is_set() {
            Failure::new(failure.step, "interrupted")
        } else {
            failure
        }
    });
    log_msix_outcome(&result, interrupt);
    result
}

// Tool errors and output can contain the entire manifest and signing context.
// Keep only the failing operation, including errors raised by Runner itself.
fn captured(
    command: &mut Command,
    runner: &mut dyn Runner,
    step: &'static str,
) -> Result<(), Failure> {
    match runner.capture(command) {
        Ok(output) if output.success => Ok(()),
        _ => Err(Failure::new(step, "MSIX tool failed")),
    }
}

fn pack(
    options: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<MsixBundled, Failure> {
    use super::super::{Build, check_stages, signing::base64_decode};
    use super::authenticode::{Certificate, PfxFolder, command, sdk_tool, sign_variables};
    let refuse = |reason| Failure::new("arguments", reason);
    if options.format != WindowsFormat::Msix || options.manifest_only {
        return Err(refuse(
            "full MSIX output requires --format msix; preview uses preview_msix",
        ));
    }
    if host.system != "windows" {
        return Err(refuse(
            "MSIX on this host requires --manifest-only via preview_msix",
        ));
    }
    if options.dev || !options.env.is_empty() || options.arch.as_deref() != Some("x64") {
        return Err(refuse(
            "MSIX requires --arch x64 and does not support --dev or --env",
        ));
    }
    let profile = options
        .msix_profile
        .ok_or_else(|| refuse("MSIX requires --msix-profile store or sideload"))?;
    not_interrupted("arguments", interrupt)?;
    let (config, out) = arguments(
        options.config.as_deref(),
        options.out.as_deref(),
        false,
        &[],
    )?;
    let removed = sign_variables();
    let (target, config, _) = resolve_package(
        options.package.as_deref(),
        false,
        config,
        &removed,
        interrupt,
        runner,
    )
    .map_err(|failure| Failure::new(failure.step, "could not resolve MSIX package"))?;
    let product =
        yard_build_config::read(&config).map_err(|reason| Failure::new("config", reason))?;
    super::super::package_checks(
        &config,
        &product,
        super::super::PackageSystem::Windows,
        super::super::Arch::X86_64,
    )
    .map_err(|_| Failure::new("config", "invalid Windows package config"))?;
    let manifest =
        msix_manifest(&product, profile).map_err(|reason| Failure::new("config", reason))?;
    let certificate = if profile == MsixProfile::Sideload {
        let timestamp_url = product
            .windows
            .signing
            .as_ref()
            .map(|s| s.timestamp_url.clone())
            .unwrap_or_default();
        if timestamp_url.contains('"') {
            return Err(Failure::new("config", "invalid signing timestamp URL"));
        }
        let encoded = secrets
            .certificate
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Failure::new("secrets", "WINDOWS_CERTIFICATE is required"))?;
        let password = secrets
            .certificate_password
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Failure::new("secrets", "WINDOWS_CERTIFICATE_PASSWORD is required"))?;
        let pfx = base64_decode(encoded)
            .ok_or_else(|| Failure::new("secrets", "WINDOWS_CERTIFICATE is not valid base64"))?;
        Some(Certificate {
            pfx,
            password: password.to_owned(),
            timestamp_url,
        })
    } else {
        None
    };
    let makeappx = sdk_tool(host, "MakeAppx.exe")
        .map_err(|_| Failure::new("tools", "MakeAppx is required from PATH or Windows SDK"))?;
    let signtool = certificate
        .as_ref()
        .map(|_| sdk_tool(host, "signtool.exe"))
        .transpose()
        .map_err(|_| Failure::new("tools", "signtool is required from PATH or Windows SDK"))?;
    check_stages(&removed, interrupt, runner)
        .map_err(|f| Failure::new(f.step, "MSIX stage check failed"))?;
    let artifact = Build {
        target: &target,
        config: &config,
        dev: false,
        envs: &[("PRODUCT_PACKAGING", "msix")],
        removed: &removed,
    }
    .compile_with_paths(Some("x86_64-pc-windows-msvc"), false, interrupt, runner)
    .map_err(|f| Failure::new(f.step, "MSIX build failed"))?;
    let out_existed = out.exists();
    let result = staged(&out, "manifest", "msix", |staging| {
        let io_failure = |step| move |_| Failure::new(step, "MSIX filesystem operation failed");
        step("manifest", interrupt)?;
        let layout = staging.path.join("msix");
        fs::create_dir(&layout).map_err(io_failure("manifest"))?;
        fs::copy(
            &artifact.executable,
            layout.join(format!("{}.exe", product.name)),
        )
        .map_err(io_failure("manifest"))?;
        let symbols = stage_symbols(staging, artifact.pdb.as_deref())
            .map_err(|_| Failure::new("symbols", "could not stage MSIX debug symbols"))?;
        super::super::write_notices(&layout).map_err(io_failure("manifest"))?;
        fs::write(layout.join("AppxManifest.xml"), &manifest).map_err(io_failure("manifest"))?;
        step("assets", interrupt)?;
        let assets = layout.join("Assets");
        fs::create_dir(&assets).map_err(io_failure("assets"))?;
        super::super::linux::make_icons(&assets, &product.icon, &[50, 150, 44])
            .map_err(|_| Failure::new("assets", "could not generate MSIX logos"))?;
        let name = format!("{}-{}-x64.msix", product.name, product.version);
        let package = staging.path.join(&name);
        step("pack", interrupt)?;
        captured(
            command(&makeappx)
                .arg("pack")
                .arg("/d")
                .arg(&layout)
                .arg("/p")
                .arg(&package)
                .arg("/o"),
            runner,
            "pack",
        )?;
        if !package.is_file() {
            return Err(Failure::new("pack", "MSIX pack produced no package"));
        }
        if let (Some(certificate), Some(signtool)) = (&certificate, &signtool) {
            step("sign", interrupt)?;
            let (mut folder, pfx) = PfxFolder::create(certificate, true).map_err(|_| {
                Failure::new("sign", "could not prepare private signing certificate")
            })?;
            let mut sign = command(signtool);
            sign.args(["sign", "/fd", "SHA256", "/f"])
                .arg(pfx)
                .arg("/p")
                .arg(&certificate.password);
            if !certificate.timestamp_url.is_empty() {
                sign.arg("/tr")
                    .arg(&certificate.timestamp_url)
                    .args(["/td", "SHA256"]);
            }
            captured(sign.arg(&package), runner, "sign")?;
            step("verify", interrupt)?;
            captured(
                command(signtool).args(["verify", "/pa"]).arg(&package),
                runner,
                "verify",
            )?;
            folder.remove().map_err(|_| {
                Failure::new("sign", "could not remove private signing certificate")
            })?;
        }
        let bytes = fs::read(&package).map_err(io_failure("pack"))?;
        let digest = format!("{:x}", Sha256::digest(&bytes));
        step("publish", interrupt)?;
        let published = out.join(name);
        let release = windows_release_name(&product, "x86_64");
        let symbols = publish_symbols(staging, symbols, &out, &release)
            .map_err(|_| Failure::new("publish", "could not publish MSIX debug symbols"))?;
        staging
            .publish(&package, &published)
            .map_err(|_| Failure::new("publish", "could not publish MSIX package"))?;
        Ok(MsixBundled {
            msix: (published, digest),
            symbols,
        })
    })
    .map_err(|f| {
        Failure::new(
            f.step,
            if interrupt.is_set() {
                "interrupted"
            } else {
                "MSIX packaging failed"
            },
        )
    });
    if result.is_err() && !out_existed {
        let _ = fs::remove_dir(&out);
    }
    result
}

fn xml_escape(value: &str) -> String {
    super::super::xml_escape(value)
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WindowsFormat {
    #[default]
    Inno,
    Msix,
}

impl WindowsFormat {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Inno => "inno",
            Self::Msix => "msix",
        }
    }
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsixProfile {
    Store,
    Sideload,
}

/// Generates a desktop manifest; failures identify fields without their values.
pub fn msix_manifest(product: &BuildConfig, profile: MsixProfile) -> Result<String, String> {
    let config = product
        .windows
        .msix
        .as_ref()
        .ok_or("`release.windows.msix` is required")?;
    config.validate()?;
    let check_xml = |field: &str, value: &str| {
        if is_xml_text(value) {
            Ok(())
        } else {
            Err(format!(
                "`{field}` contains a character XML 1.0 cannot hold"
            ))
        }
    };
    check_xml("name", &product.name)?;
    check_xml("url_scheme", &product.url_scheme)?;
    if config.version.is_none() {
        check_xml("version", &product.version)?;
    }
    for (index, file_type) in product.file_types.iter().enumerate() {
        check_xml(&format!("file_types[{index}].name"), &file_type.name)?;
        for extension in &file_type.extensions {
            check_xml(&format!("file_types[{index}].extensions"), extension)?;
        }
    }
    let version = config
        .version
        .clone()
        .unwrap_or_else(|| format!("{}.0", product.version));
    if !valid_msix_version(&version) {
        return Err("`release.windows.msix.version` requires four decimal components within 65535; set an override for a non-release product version".into());
    }
    if profile == MsixProfile::Store && !version.ends_with(".0") {
        return Err("`release.windows.msix.version` must have zero revision for Store".into());
    }
    if profile == MsixProfile::Store && version.starts_with("0.") {
        return Err(
            "`release.windows.msix.version` must have a nonzero major version for Store".into(),
        );
    }
    let name = xml_escape(&product.name);
    let identity = xml_escape(&config.identity_name);
    let publisher = xml_escape(&config.publisher);
    let publisher_display = xml_escape(&config.publisher_display_name);
    let scheme = xml_escape(&product.url_scheme);
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
 xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
 xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10"
 xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
 IgnorableNamespaces="uap uap3 uap10 rescap">
  <Identity Name="{identity}" Publisher="{publisher}" Version="{version}" ProcessorArchitecture="x64"/>
  <Properties>
    <DisplayName>{name}</DisplayName>
    <PublisherDisplayName>{publisher_display}</PublisherDisplayName>
    <Logo>Assets\icon-50.png</Logo>
  </Properties>
  <Resources><Resource Language="en-us"/></Resources>
  <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.19041.0"/></Dependencies>
  <Applications>
    <Application Id="App" Executable="{name}.exe" EntryPoint="Windows.FullTrustApplication" uap10:RuntimeBehavior="packagedClassicApp" uap10:TrustLevel="mediumIL">
      <uap:VisualElements DisplayName="{name}" Description="{name}" BackgroundColor="transparent" Square150x150Logo="Assets\icon-150.png" Square44x44Logo="Assets\icon-44.png"/>
      <Extensions>
        <uap:Extension Category="windows.protocol"><uap3:Protocol Name="{scheme}" Parameters="&quot;%1&quot;"/></uap:Extension>
"#
    );
    for (index, file_type) in product.file_types.iter().enumerate() {
        writeln!(xml, "        <uap:Extension Category=\"windows.fileTypeAssociation\"><uap3:FileTypeAssociation Name=\"file{index}\" Parameters=\"&quot;%1&quot;\"><uap:DisplayName>{}</uap:DisplayName><uap:SupportedFileTypes>", xml_escape(&file_type.name)).unwrap();
        for extension in &file_type.extensions {
            writeln!(
                xml,
                "          <uap:FileType>.{}</uap:FileType>",
                xml_escape(extension)
            )
            .unwrap();
        }
        xml.push_str(
            "        </uap:SupportedFileTypes></uap3:FileTypeAssociation></uap:Extension>\n",
        );
    }
    xml.push_str("      </Extensions>\n    </Application>\n  </Applications>\n  <Capabilities><rescap:Capability Name=\"runFullTrust\"/></Capabilities>\n</Package>\n");
    Ok(xml)
}

/// Files produced by a manifest-only preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsixPreview {
    pub manifest: PathBuf,
    pub assets: PathBuf,
}

/// Writes an MSIX manifest and its logos without building or packing.
pub fn preview_msix(
    options: &WindowsArgs,
    host: &WindowsHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<MsixPreview, Failure> {
    let _group = tracing::info_span!(
        "bundle-windows",
        config = options
            .config
            .as_deref()
            .map(|path| tracing::field::display(path.display())),
        dev = options.dev,
        format = options.format.name()
    )
    .entered();
    let result = preview(options, host, interrupt, runner);
    log_msix_outcome(&result, interrupt);
    result
}

pub(super) fn log_msix_outcome<T>(result: &Result<T, Failure>, interrupt: &Interrupt) {
    if let Err(failure) = result {
        if interrupt.is_set() {
            tracing::info!(step = failure.step, "stopped: interrupted");
        } else if failure.is_refusal() {
            tracing::info!(
                step = failure.step,
                "refused: invalid MSIX request; manifest-only output uses preview_msix"
            );
        } else {
            log::error!("MSIX operation failed at {}.", failure.step);
        }
    }
}

fn preview(
    options: &WindowsArgs,
    _host: &WindowsHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<MsixPreview, Failure> {
    tracing::debug!("arguments");
    let refuse = |reason| Failure::new("arguments", reason);
    if options.format != WindowsFormat::Msix || !options.manifest_only {
        return Err(refuse(
            "preview_msix requires --format msix --manifest-only",
        ));
    }
    if options.dev {
        return Err(refuse("MSIX does not support --dev"));
    }
    if !options.env.is_empty() {
        return Err(refuse("MSIX does not support --env"));
    }
    let profile = options
        .msix_profile
        .ok_or_else(|| refuse("MSIX requires --msix-profile store or sideload"))?;
    if options.arch.as_deref() != Some("x64") {
        return Err(refuse("MSIX requires --arch x64"));
    }
    not_interrupted("arguments", interrupt)?;
    let (config, out) = arguments(
        options.config.as_deref(),
        options.out.as_deref(),
        false,
        &[],
    )?;
    let config = match (config, options.package.as_deref()) {
        (Some(config), None) => config,
        (config, package) => resolve_package(package, false, config, &[], interrupt, runner)?.1,
    };
    let product = yard_build_config::read(&config).map_err(|e| Failure::new("config", e))?;
    let manifest = msix_manifest(&product, profile).map_err(|e| Failure::new("config", e))?;
    step("manifest", interrupt)?;
    let out_existed = out.exists();
    let result = staged(&out, "manifest", "msix", |staging| {
        let manifest_path = staging.path.join("AppxManifest.xml");
        fs::write(&manifest_path, &manifest).map_err(|e| Failure::new("manifest", e))?;
        step("assets", interrupt)?;
        let assets = staging.path.join("Assets");
        fs::create_dir(&assets).map_err(|e| Failure::new("assets", e))?;
        super::super::linux::make_icons(&assets, &product.icon, &[50, 150, 44])
            .map_err(|e| Failure::new("assets", e))?;
        step("publish", interrupt)?;
        staging
            .publish(&manifest_path, &out.join("AppxManifest.xml"))
            .map_err(|e| Failure::new("manifest", e))?;
        staging
            .publish(&assets, &out.join("Assets"))
            .map_err(|e| Failure::new("assets", e))?;
        Ok(MsixPreview {
            manifest: out.join("AppxManifest.xml"),
            assets: out.join("Assets"),
        })
    });
    if result.is_err() && !out_existed {
        let _ = fs::remove_dir(&out);
    }
    result
}
