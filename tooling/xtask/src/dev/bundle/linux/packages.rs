//! Distribution packages built from an isolated, already compiled payload.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxPackageBundled {
    pub package: (PathBuf, String),
}

pub fn bundle_linux_package(
    options: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<LinuxPackageBundled, Failure> {
    let _group = tracing::info_span!(
        "bundle-linux",
        config = options
            .config
            .as_deref()
            .map(|p| tracing::field::display(p.display())),
        format = options.format.as_str(),
        dev = options.dev
    )
    .entered();
    let mut field = "config";
    let result = package(options, host, interrupt, runner, &mut field);
    if let Err(failure) = &result {
        if interrupt.is_set() {
            tracing::info!("stopped: interrupted");
        } else if failure.is_refusal() {
            if failure.step == "config" {
                tracing::info!("refused: invalid product config field `{field}`");
            } else {
                tracing::info!(
                    step = failure.step,
                    "refused: invalid package input or missing package tool"
                );
            }
        } else {
            tracing::error!(step = failure.step, "package operation failed");
            log::error!("package operation failed during {}.", failure.step);
        }
    }
    result
}

fn package(
    options: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
    field: &mut &'static str,
) -> Result<LinuxPackageBundled, Failure> {
    not_interrupted("arguments", interrupt)?;
    if !matches!(options.format, LinuxFormat::Deb | LinuxFormat::Rpm)
        || options.manifest_only
        || host.system != "linux"
    {
        return Err(Failure::new(
            "arguments",
            format!(
                "distribution packaging requires Linux and --format deb or rpm without --manifest-only; system is {}",
                host.system
            ),
        ));
    }
    let arch = Arch::host()?;
    let deb = options.format == LinuxFormat::Deb;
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
    let product = read_product(&config, options.dev, true).inspect_err(|failure| {
        *field = failure.field.unwrap_or("config");
    })?;
    package_checks(&config, &product, PackageSystem::Linux, arch).map_err(|reason| {
        *field = package_refusal_field(&product);
        Failure::new("config", reason)
    })?;
    let name = yard_product::file_name(&product.name);
    let description = product
        .linux
        .description
        .as_ref()
        .or(product.linux.comment.as_ref());
    for (key, missing) in [
        ("release.linux.license", product.linux.license.is_none()),
        (
            "release.linux.license_file",
            product.linux.license_file.is_none(),
        ),
        (
            "release.linux.maintainer",
            deb && product.linux.maintainer.is_none(),
        ),
        (
            "release.linux.description",
            description.is_none_or(|v| v.trim().is_empty() || v.contains(['\r', '\n'])),
        ),
        (
            "name",
            deb && (name.len() < 2
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+-.".contains(&b))),
        ),
        (
            "version",
            if deb {
                !debian_version(&product.version)
            } else {
                product.version.is_empty()
                    || !product
                        .version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._+~^".contains(&b))
            },
        ),
    ] {
        if missing {
            *field = key;
            return Err(Failure::new(
                "config",
                format!("`{key}` is required or invalid for this package format"),
            ));
        }
    }
    let metainfo = render_metainfo(&product).map_err(|reason| {
        *field = "release.linux.metainfo";
        Failure::new("config", reason)
    })?;
    tracing::debug!("metadata");
    let tool = if deb {
        "cargo-deb"
    } else {
        "cargo-generate-rpm"
    };
    let executable = host
        .path
        .as_ref()
        .and_then(|path| {
            std::env::split_paths(path).find_map(|dir| {
                let path = dir.join(tool);
                let metadata = path.metadata().ok()?;
                if !metadata.is_file() {
                    return None;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o111 == 0 {
                        return None;
                    }
                }
                Some(path)
            })
        })
        .ok_or_else(|| Failure::new("tools", format!("{tool} must be installed on PATH")))?;
    super::super::check_stages(&[], interrupt, runner)?;
    let binary = super::super::Build {
        target: &target,
        config: &config,
        dev: options.dev,
        envs: &[("CARGO_PROFILE_RELEASE_STRIP", "debuginfo")],
        removed: &[],
    }
    .compile_with_paths(None, false, interrupt, runner)?;
    let out_existed = out.exists();
    let result = super::super::staged(&out, "stage", "linux", |staging| {
        step("stage", interrupt)?;
        let root = &staging.path;
        let icons =
            make_icons(root, &product.icon, &ICON_SIZES).map_err(|e| Failure::new("stage", e))?;
        // Reuse the desktop payload, then move its files into the system layout.
        let app = lay_out(
            &product,
            options,
            &binary,
            root,
            &icons,
            metainfo.as_deref(),
        )
        .map_err(|e| Failure::new("stage", e))?;
        let usr = root.join("usr");
        fs::create_dir(&usr).map_err(|e| Failure::new("stage", e))?;
        for dir in ["bin", "share", "libexec"] {
            if app.join(dir).exists() {
                fs::rename(app.join(dir), usr.join(dir)).map_err(|e| Failure::new("stage", e))?;
            }
        }
        let doc = usr.join("share/doc").join(&name);
        fs::create_dir_all(&doc).map_err(|e| Failure::new("stage", e))?;
        for (notice, _) in super::super::THIRD_PARTY_NOTICES {
            fs::rename(app.join(notice), doc.join(notice)).map_err(|e| Failure::new("stage", e))?;
            set_mode(&doc.join(notice), 0o644).map_err(|e| Failure::new("stage", e))?;
        }
        fs::remove_dir_all(&app).map_err(|e| Failure::new("stage", e))?;
        let licenses = usr.join("share/licenses").join(&name);
        fs::create_dir_all(&licenses).map_err(|e| Failure::new("stage", e))?;
        let license = licenses.join("LICENSE");
        fs::copy(product.linux.license_file.as_ref().unwrap(), &license)
            .map_err(|e| Failure::new("stage", e))?;
        set_mode(&license, 0o644).map_err(|e| Failure::new("stage", e))?;
        let manifest =
            package_manifest(&product, &usr, root, deb).map_err(|e| Failure::new("stage", e))?;
        fs::write(root.join("Cargo.toml"), manifest).map_err(|e| Failure::new("stage", e))?;
        // An explicit target keeps Cargo metadata standalone without linking an app.
        fs::write(root.join("stub.rs"), "fn main() {}\n").map_err(|e| Failure::new("stage", e))?;
        step("package", interrupt)?;
        let staged = root.join(if deb { "release.deb" } else { "release.rpm" });
        let mut command = Command::new(&executable);
        command.current_dir(root);
        if deb {
            command
                .args(["--no-build", "--manifest-path"])
                .arg(root.join("Cargo.toml"))
                .arg("--deb-version")
                .arg(&product.version)
                .arg("--output")
                .arg(&staged);
        } else {
            command
                .arg("--package")
                .arg(root)
                .arg("--output")
                .arg(&staged);
        }
        let captured = runner.capture(&mut command).map_err(|_| {
            Failure::new("package", format!("packaging failed: could not run {tool}"))
        })?;
        let status = captured
            .status
            .strip_prefix("exit status: ")
            .and_then(|s| s.parse::<i32>().ok());
        if !captured.success {
            let status = status.map_or_else(|| "unknown".into(), |s| s.to_string());
            tracing::error!(tool, status, "package tool failed");
            log::error!("{tool} exited with exit status: {status}");
            return Err(Failure::new(
                "package",
                format!("packaging failed: {tool} exited with exit status: {status}"),
            ));
        }
        tracing::debug!(tool, status = 0, "package tool finished");
        if !staged.is_file() {
            return Err(Failure::new(
                "package",
                "packaging failed: tool produced no package",
            ));
        }
        let digest = sha256(&["sha256sum"], &staged, runner)
            .map_err(|_| Failure::new("package", "packaging failed: could not hash package"))?;
        not_interrupted("publish", interrupt)?;
        let version = &product.version;
        let filename = if deb {
            let arch = if std::env::consts::ARCH == "x86_64" {
                "amd64"
            } else {
                "arm64"
            };
            format!("{name}_{version}_{arch}.deb")
        } else {
            format!("{name}-{version}-1.{}.rpm", std::env::consts::ARCH)
        };
        let published = out.join(filename);
        tracing::debug!("publish");
        staging
            .publish(&staged, &published)
            .map_err(|e| Failure::new("publish", e))?;
        Ok(LinuxPackageBundled {
            package: (published, digest),
        })
    });
    if result.is_err() && !out_existed {
        let _ = fs::remove_dir(&out);
    }
    interrupted_at_end(result, interrupt)
}

fn debian_version(version: &str) -> bool {
    let upstream = if let Some((epoch, rest)) = version.split_once(':') {
        if epoch.is_empty() || !epoch.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        rest
    } else {
        version
    };
    let (upstream, revision) = upstream
        .rsplit_once('-')
        .map_or((upstream, None), |(upstream, revision)| {
            (upstream, Some(revision))
        });
    upstream.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && upstream
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-~".contains(&b))
        && revision.is_none_or(|revision| {
            !revision.is_empty()
                && revision
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+~".contains(&b))
        })
}

fn package_manifest(
    product: &BuildConfig,
    usr: &Path,
    root: &Path,
    deb: bool,
) -> Result<String, String> {
    fn assets(
        dir: &Path,
        root: &Path,
        deb: bool,
        output: &mut Vec<toml::Value>,
    ) -> Result<(), String> {
        let mut entries = fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                assets(&path, root, deb, output)?;
            } else {
                let source = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let mode = if source.starts_with("usr/bin/") || source.starts_with("usr/libexec/") {
                    "0755"
                } else {
                    "0644"
                };
                let value = if deb {
                    toml::Value::Array(vec![source.clone().into(), source.into(), mode.into()])
                } else {
                    let mut asset = toml::map::Map::new();
                    asset.insert("source".into(), source.clone().into());
                    asset.insert("dest".into(), format!("/{source}").into());
                    asset.insert("mode".into(), mode.into());
                    toml::Value::Table(asset)
                };
                output.push(value);
            }
        }
        Ok(())
    }
    let mut list = Vec::new();
    assets(usr, root, deb, &mut list)?;
    let description = product
        .linux
        .description
        .as_ref()
        .or(product.linux.comment.as_ref())
        .unwrap();
    let mut package = toml::map::Map::new();
    package.insert("name".into(), yard_product::file_name(&product.name).into());
    // Cargo itself requires semver; the package tools receive the product version separately.
    package.insert("version".into(), "0.0.0".into());
    package.insert("edition".into(), "2024".into());
    package.insert("description".into(), description.clone().into());
    package.insert(
        "license".into(),
        product.linux.license.clone().unwrap().into(),
    );
    let mut settings = toml::map::Map::new();
    settings.insert("assets".into(), list.into());
    if deb {
        settings.insert(
            "maintainer".into(),
            product.linux.maintainer.clone().unwrap().into(),
        );
        settings.insert(
            "license-file".into(),
            vec![
                toml::Value::String(format!(
                    "usr/share/licenses/{}/LICENSE",
                    yard_product::file_name(&product.name)
                )),
                toml::Value::String("0".into()),
            ]
            .into(),
        );
        settings.insert(
            "copyright".into(),
            product.linux.maintainer.clone().unwrap().into(),
        );
        settings.insert(
            "depends".into(),
            "$auto, libwayland-client0, libwayland-cursor0, libwayland-egl1, libvulkan1, libegl1"
                .into(),
        );
    } else {
        settings.insert("version".into(), product.version.clone().into());
        settings.insert("summary".into(), description.clone().into());
        let requires: toml::map::Map<String, toml::Value> = [
            "libwayland-client.so.0",
            "libwayland-cursor.so.0",
            "libwayland-egl.so.1",
            "libvulkan.so.1",
            "libEGL.so.1",
        ]
        .into_iter()
        .map(|name| (format!("{name}()(64bit)"), "*".into()))
        .collect();
        settings.insert("requires".into(), requires.into());
    }
    let mut metadata = toml::map::Map::new();
    metadata.insert(
        if deb { "deb" } else { "generate-rpm" }.into(),
        settings.into(),
    );
    package.insert("metadata".into(), metadata.into());
    let mut manifest = toml::map::Map::new();
    manifest.insert("package".into(), package.into());
    manifest.insert(
        "workspace".into(),
        toml::Value::Table(toml::map::Map::new()),
    );
    let mut target = toml::map::Map::new();
    target.insert("name".into(), "package-stub".into());
    target.insert("path".into(), "stub.rs".into());
    manifest.insert("bin".into(), vec![toml::Value::Table(target)].into());
    toml::to_string(&manifest).map_err(|e| e.to_string())
}
