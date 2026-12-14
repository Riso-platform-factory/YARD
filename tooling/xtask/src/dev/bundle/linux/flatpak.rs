//! Host-independent Flatpak inputs, published as one transaction.
use super::*;
use std::ffi::OsString;

#[derive(clap::ValueEnum, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LinuxFormat {
    #[default]
    Tarball,
    Flatpak,
    Deb,
    Rpm,
}

impl LinuxFormat {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Tarball => "tarball",
            Self::Flatpak => "flatpak",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LinuxHost {
    pub system: String,
    pub path: Option<OsString>,
}

impl LinuxHost {
    pub fn from_env() -> Self {
        Self {
            system: std::env::consts::OS.into(),
            path: std::env::var_os("PATH"),
        }
    }

    fn cargo(&self) -> Option<PathBuf> {
        std::env::split_paths(self.path.as_ref()?).find_map(|dir| {
            let path = dir.join(if self.system == "windows" {
                "cargo.exe"
            } else {
                "cargo"
            });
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
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatpakBundled {
    pub manifest: PathBuf,
    pub share: PathBuf,
    pub sources: Option<PathBuf>,
}

pub fn flatpak_manifest(
    product: &BuildConfig,
    target: &super::super::Target,
) -> Result<String, String> {
    render_manifest(product, target, "HEAD")
}

fn render_manifest(
    product: &BuildConfig,
    target: &super::super::Target,
    commit: &str,
) -> Result<String, String> {
    let id = &product.identifier;
    if id.len() > 255
        || id.split('.').count() < 3
        || !id.split('.').enumerate().all(|(index, part)| {
            part.as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                && part.bytes().all(|b| {
                    b.is_ascii_alphanumeric()
                        || b == b'_'
                        || (b == b'-' && index + 1 == id.split('.').count())
                })
        })
    {
        return Err("`identifier` must be a valid Flatpak application id".into());
    }
    let name = yard_product::file_name(&product.name);
    let mut permissions = vec![
        "--socket=wayland",
        "--socket=fallback-x11",
        "--share=ipc",
        "--device=dri",
    ];
    if product.linux.network {
        permissions.push("--share=network");
    }
    // BTree-backed JSON objects provide one stable order for every config.
    let manifest = serde_json::json!({
        "id": id,
        "runtime": "org.freedesktop.Platform",
        "runtime-version": "26.08",
        "sdk": "org.freedesktop.Sdk",
        "sdk-extensions": ["org.freedesktop.Sdk.Extension.rust-stable"],
        "command": name,
        "finish-args": permissions,
        "build-options": {
            "append-path": "/usr/lib/sdk/rust-stable/bin",
            "env": {"CARGO_HOME": "/run/build/application/cargo"}
        },
        "modules": [{
            "name": "application",
            "buildsystem": "simple",
            "build-commands": [
                format!("cargo --offline build --release --locked --no-default-features --package {} --bin {}", target.package, target.binary),
                format!("install -Dm755 target/release/{} /app/bin/{name}", shell_quote(&target.binary)),
                "mkdir -p /app/share && cp -a share/. /app/share/"
            ],
            "sources": [
                {"type": "git", "url": format!("file://{}", super::super::repository().display()), "commit": commit},
                {"type": "dir", "path": "share", "dest": "share"}
            ]
        }]
    });
    serde_json::to_string_pretty(&manifest)
        .map(|text| text + "\n")
        .map_err(|e| e.to_string())
}

// The build must use the selected product, including configs outside the repository.
fn with_product_config(
    manifest: &str,
    config: &Path,
    product: &BuildConfig,
) -> Result<String, String> {
    let mut document: serde_json::Value =
        serde_json::from_str(manifest).map_err(|e| e.to_string())?;
    let text = fs::read_to_string(config).map_err(|e| e.to_string())?;
    let mut settings: toml::Value =
        toml::from_str(&text).map_err(|e: toml::de::Error| e.to_string())?;
    settings["icon"] = toml::Value::String("flatpak-icon.png".into());
    if let Some(release) = settings
        .get_mut("release")
        .and_then(toml::Value::as_table_mut)
    {
        release.remove("macos");
        release.remove("windows");
        if let Some(linux) = release.get_mut("linux").and_then(toml::Value::as_table_mut) {
            if product.linux.metainfo.is_some() {
                linux.insert(
                    "metainfo".into(),
                    toml::Value::String("flatpak-metainfo.xml".into()),
                );
            }
            if product.linux.license_file.is_some() {
                linux.insert(
                    "license_file".into(),
                    toml::Value::String("flatpak-license.txt".into()),
                );
            }
        }
    }
    let sources = document["modules"][0]["sources"]
        .as_array_mut()
        .ok_or("missing sources")?;
    sources.push(serde_json::json!({"type": "inline", "dest-filename": "flatpak-build-product.toml", "contents": toml::to_string(&settings).map_err(|e| e.to_string())?}));
    sources.push(serde_json::json!({"type": "file", "path": config, "dest-filename": "flatpak-product.toml"}));
    sources.push(serde_json::json!({"type": "file", "path": product.icon, "dest-filename": "flatpak-icon.png"}));
    if let Some(path) = &product.linux.metainfo {
        sources.push(serde_json::json!({"type": "file", "path": path, "dest-filename": "flatpak-metainfo.xml"}));
    }
    if let Some(path) = &product.linux.license_file {
        sources.push(serde_json::json!({"type": "file", "path": path, "dest-filename": "flatpak-license.txt"}));
    }
    // Keep the original config as a file input, then normalize its asset paths
    // inside the sandbox before Cargo reads it.
    document["modules"][0]["build-commands"]
        .as_array_mut()
        .ok_or("missing build commands")?
        .insert(
            0,
            serde_json::json!("cp flatpak-build-product.toml flatpak-product.toml"),
        );
    document["build-options"]["env"]["PRODUCT_CONFIG"] =
        serde_json::json!("/run/build/application/flatpak-product.toml");
    serde_json::to_string_pretty(&document)
        .map(|s| s + "\n")
        .map_err(|e| e.to_string())
}

pub fn bundle_linux_flatpak(
    options: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<FlatpakBundled, Failure> {
    let _group = tracing::info_span!(
        "bundle-linux",
        config = options
            .config
            .as_deref()
            .map(|p| tracing::field::display(p.display())),
        dev = options.dev,
        format = options.format.as_str()
    )
    .entered();
    let result = generate(options, host, interrupt, runner);
    if let Err(failure) = &result {
        if interrupt.is_set() {
            tracing::info!(step = failure.step, "stopped: interrupted");
        } else if failure.is_refusal() {
            tracing::info!(
                step = failure.step,
                "refused: invalid Flatpak input or missing cargo"
            );
        } else {
            log::error!("Flatpak generation failed during {} phase", failure.step);
        }
    }
    result
}

fn generate(
    options: &LinuxArgs,
    host: &LinuxHost,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<FlatpakBundled, Failure> {
    not_interrupted("arguments", interrupt)?;
    if options.format != LinuxFormat::Flatpak {
        return Err(Failure::new(
            "arguments",
            "Flatpak generation requires --format flatpak",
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
    super::super::log_package(&target, &config);
    let product = read_product(&config, options.dev, true)?;
    // Validate identifiers before querying the snapshot or writing any output.
    render_manifest(&product, &target, "HEAD").map_err(|e| Failure::new("config", e))?;
    let (commit, lock) = snapshot(&target, runner)?;
    let manifest =
        render_manifest(&product, &target, &commit).map_err(|e| Failure::new("config", e))?;
    let manifest =
        with_product_config(&manifest, &config, &product).map_err(|e| Failure::new("config", e))?;
    package_checks(&config, &product, PackageSystem::Linux, Arch::host()?)
        .map_err(|e| Failure::new("config", e))?;
    let metainfo = render_metainfo(&product).map_err(|e| Failure::new("config", e))?;
    let cargo = if options.manifest_only {
        None
    } else {
        Some(
            host.cargo()
                .ok_or_else(|| Failure::new("tools", "cargo was not found on PATH"))?,
        )
    };
    step("metadata", interrupt)?;
    let existed = out.exists();
    let result = super::super::staged(&out, "metadata", "linux", |staging| {
        let temp = staging.path.clone();
        let io_error = |e| Failure::new("metadata", e);
        let share = temp.join("share");
        let applications = share.join("applications");
        fs::create_dir_all(&applications).map_err(io_error)?;
        fs::write(
            applications.join(format!("{}.desktop", product.identifier)),
            desktop_entry(&product),
        )
        .map_err(io_error)?;
        // Flatpak build-export rejects icons larger than 512 pixels.
        let icons =
            make_icons(&temp, &product.icon, &[512]).map_err(|e| Failure::new("metadata", e))?;
        for (size, icon) in icons {
            let folder = share.join(format!("icons/hicolor/{size}x{size}/apps"));
            fs::create_dir_all(&folder).map_err(io_error)?;
            fs::rename(icon, folder.join(format!("{}.png", product.identifier)))
                .map_err(io_error)?;
        }
        if !product.file_types.is_empty() {
            let folder = share.join("mime/packages");
            fs::create_dir_all(&folder).map_err(io_error)?;
            fs::write(
                folder.join(format!("{}.xml", product.identifier)),
                mime_package(&product),
            )
            .map_err(io_error)?;
        }
        if let Some(xml) = metainfo.as_deref() {
            let folder = share.join("metainfo");
            fs::create_dir_all(&folder).map_err(io_error)?;
            fs::write(
                folder.join(format!("{}.metainfo.xml", product.identifier)),
                xml,
            )
            .map_err(io_error)?;
        }
        let sources = temp.join("vendor.tar");
        let cargo_config = temp.join("cargo-config.toml");
        let mut manifest = manifest.clone();
        if let Some(cargo) = cargo {
            step("sources", interrupt)?;
            let source_error =
                |_| Failure::new("sources", "could not prepare pinned dependency sources");
            let checkout = temp.join("checkout");
            for command in [
                git_command()
                    .args(["clone", "--shared", "--no-checkout"])
                    .arg(super::super::repository())
                    .arg(&checkout),
                git_command()
                    .arg("-C")
                    .arg(&checkout)
                    .args(["checkout", "--detach", &commit]),
            ] {
                let output = runner.capture(command).map_err(source_error)?;
                not_interrupted("sources", interrupt)?;
                if !output.success {
                    return Err(Failure::new(
                        "sources",
                        "could not export pinned source commit",
                    ));
                }
            }
            if fs::read(checkout.join("Cargo.lock"))
                .map_err(|_| Failure::new("sources", "could not read exported lock"))?
                != lock
            {
                return Err(Failure::new(
                    "sources",
                    "exported lock differs from pinned commit",
                ));
            }
            let cargo_home = tempfile::tempdir()
                .map_err(|_| Failure::new("sources", "could not isolate Cargo home"))?;
            let captured = runner
                .capture(
                    Command::new(cargo)
                        .args(["vendor", "--locked", "--versioned-dirs", "vendor"])
                        .env("CARGO_HOME", cargo_home.path())
                        .env("CARGO_PROFILE_DEV_DEBUG", "0")
                        .env("CARGO_PROFILE_TEST_DEBUG", "0")
                        .current_dir(&checkout),
                )
                .map_err(|_| Failure::new("sources", "could not run cargo vendor"))?;
            not_interrupted("sources", interrupt)?;
            let status = captured
                .status
                .strip_prefix("exit status: ")
                .and_then(|s| s.parse::<i32>().ok());
            tracing::debug!(
                tool = "cargo vendor",
                status,
                "dependency vendoring finished"
            );
            if !captured.success {
                log::error!(
                    "cargo vendor exited with exit status: {}",
                    status.map_or_else(|| "unknown".into(), |n| n.to_string())
                );
                return Err(Failure::new("sources", "cargo vendor failed"));
            }
            let config_text = std::str::from_utf8(&captured.stdout)
                .map_err(|_| Failure::new("sources", "cargo vendor produced invalid config"))?;
            let config_value: toml::Value = toml::from_str(config_text)
                .map_err(|_| Failure::new("sources", "cargo vendor produced invalid config"))?;
            if config_value
                .get("source")
                .and_then(toml::Value::as_table)
                .is_none_or(|s| s.is_empty())
            {
                return Err(Failure::new(
                    "sources",
                    "cargo vendor produced no source replacements",
                ));
            }
            fs::write(&cargo_config, &captured.stdout)
                .map_err(|_| Failure::new("sources", "could not write Cargo config"))?;
            let digest = pack_vendor(&checkout.join("vendor"), &sources)?;
            let mut document: serde_json::Value =
                serde_json::from_str(&manifest).map_err(|e| Failure::new("sources", e))?;
            let inputs = document["modules"][0]["sources"]
                .as_array_mut()
                .expect("manifest sources");
            inputs.push(serde_json::json!({"type": "archive", "path": "vendor.tar", "sha256": digest, "dest": "vendor", "strip-components": 0}));
            inputs.push(serde_json::json!({"type": "file", "path": "cargo-config.toml", "dest": ".cargo", "dest-filename": "config.toml"}));
            manifest = serde_json::to_string_pretty(&document)
                .map_err(|e| Failure::new("sources", e))?
                + "\n";
        }
        step("manifest", interrupt)?;
        let filename = format!("{}.json", product.identifier);
        let manifest_path = temp.join(&filename);
        fs::write(&manifest_path, &manifest).map_err(|e| Failure::new("manifest", e))?;
        step("publish", interrupt)?;
        if out.join("share").symlink_metadata().is_ok() && !out.join("share").is_dir() {
            return Err(Failure::new(
                "publish",
                "share destination is not a directory",
            ));
        }
        staging
            .publish(&manifest_path, &out.join(&filename))
            .map_err(|e| Failure::new("publish", e))?;
        if !options.manifest_only {
            staging
                .publish(&sources, &out.join("vendor.tar"))
                .map_err(|e| Failure::new("publish", e))?;
            staging
                .publish(&cargo_config, &out.join("cargo-config.toml"))
                .map_err(|e| Failure::new("publish", e))?;
        }
        staging
            .publish(&share, &out.join("share"))
            .map_err(|e| Failure::new("publish", e))?;
        not_interrupted("publish", interrupt)?;
        Ok(FlatpakBundled {
            manifest: out.join(filename),
            share: out.join("share"),
            sources: (!options.manifest_only).then(|| out.join("vendor.tar")),
        })
    });
    if result.is_err() && !existed {
        let _ = fs::remove_dir(&out);
    }
    if result.is_ok() {
        tracing::debug!("published");
    }
    result
}

// A shared clone exports tracked files without changing the source worktree.
fn git_command() -> Command {
    let mut command = Command::new("git");
    command.current_dir(super::super::repository());
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        command.env_remove(variable);
    }
    command
}

// No archive dependency is needed for ustar with PAX paths. Normalize every
// header rather than copying host metadata; stream file bodies to bound memory.
fn pack_vendor(vendor: &Path, archive: &Path) -> Result<String, Failure> {
    use sha2::{Digest as _, Sha256};
    use std::io::Write as _;

    fn collect(root: &Path, relative: &Path, paths: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(root.join(relative))? {
            let entry = entry?;
            let path = relative.join(entry.file_name());
            let kind = entry.file_type()?;
            if !kind.is_file() && !kind.is_dir() {
                return Err(io::Error::other(
                    "vendor tree contains a symlink or special file",
                ));
            }
            paths.push(path.clone());
            if kind.is_dir() {
                collect(root, &path, paths)?;
            }
        }
        Ok(())
    }
    fn number(field: &mut [u8], value: u64) -> io::Result<()> {
        let text = format!("{:0width$o}", value, width = field.len() - 1);
        if text.len() >= field.len() {
            return Err(io::Error::other("vendor entry exceeds ustar size limit"));
        }
        field[..text.len()].copy_from_slice(text.as_bytes());
        field[field.len() - 1] = 0;
        Ok(())
    }
    fn header(name: &str, prefix: &str, mode: u64, size: u64, kind: u8) -> io::Result<[u8; 512]> {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        number(&mut header[100..108], mode)?;
        number(&mut header[108..116], 0)?;
        number(&mut header[116..124], 0)?;
        number(&mut header[124..136], size)?;
        number(&mut header[136..148], 0)?;
        header[148..156].fill(b' ');
        header[156] = kind;
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u64 = header.iter().map(|b| u64::from(*b)).sum();
        number(&mut header[148..155], checksum)?;
        Ok(header)
    }
    fn padding(output: &mut impl io::Write, size: u64) -> io::Result<()> {
        output.write_all(&[0u8; 512][..((512 - size % 512) % 512) as usize])
    }
    let write_archive = || -> io::Result<()> {
        if !fs::symlink_metadata(vendor)?.is_dir() {
            return Err(io::Error::other("vendor root must be a directory"));
        }
        let mut paths = Vec::new();
        collect(vendor, Path::new(""), &mut paths)?;
        // Sort the actual portable archive names, including directory slashes.
        let mut entries = paths
            .into_iter()
            .map(|path| {
                let metadata = fs::symlink_metadata(vendor.join(&path))?;
                let name = path
                    .components()
                    .map(|component| {
                        component
                            .as_os_str()
                            .to_str()
                            .filter(|part| !part.contains('\\'))
                            .ok_or_else(|| io::Error::other("vendor path is not portable"))
                    })
                    .collect::<io::Result<Vec<_>>>()?
                    .join("/");
                let name = if metadata.is_dir() { name + "/" } else { name };
                Ok((name, path, metadata))
            })
            .collect::<io::Result<Vec<_>>>()?;
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut output = io::BufWriter::new(fs::File::create(archive)?);
        for (name, path, metadata) in entries {
            let ustar_path = if name.len() <= 100 {
                Some(("", name.as_str()))
            } else {
                name.match_indices('/').rev().find_map(|(index, _)| {
                    let (prefix, rest) = name.split_at(index);
                    (prefix.len() <= 155 && rest.len() > 1 && rest.len() <= 101)
                        .then_some((prefix, &rest[1..]))
                })
            };
            let (prefix, leaf) = match ustar_path {
                Some(path) => path,
                None => {
                    // The decimal length includes its own digits, the space,
                    // key, value (in bytes), and newline. Iterate to a fixed point.
                    let record_body = format!(" path={name}\n");
                    let mut length = record_body.len() + 1;
                    loop {
                        let next = record_body.len() + length.to_string().len();
                        if next == length {
                            break;
                        }
                        length = next;
                    }
                    let record = format!("{length}{record_body}");
                    output.write_all(&header(
                        "PaxHeaders/path",
                        "",
                        0o644,
                        record.len() as u64,
                        b'x',
                    )?)?;
                    output.write_all(record.as_bytes())?;
                    padding(&mut output, record.len() as u64)?;
                    let mut end = 100;
                    while !name.is_char_boundary(end) {
                        end -= 1;
                    }
                    ("", &name[..end])
                }
            };
            let executable = {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    metadata.permissions().mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                {
                    false
                }
            };
            let mode = if metadata.is_dir() || executable {
                0o755
            } else {
                0o644
            };
            let size = if metadata.is_dir() { 0 } else { metadata.len() };
            let kind = if metadata.is_dir() { b'5' } else { b'0' };
            output.write_all(&header(leaf, prefix, mode, size, kind)?)?;
            if !metadata.is_dir() {
                io::copy(&mut fs::File::open(vendor.join(path))?, &mut output)?;
                padding(&mut output, size)?;
            }
        }
        output.write_all(&[0u8; 1024])?;
        output.flush()
    };
    write_archive()
        .map_err(|e| Failure::new("sources", format!("could not pack vendor archive: {e}")))?;
    // Hash in chunks as well; the archive can contain gigabytes of sources.
    let mut input = fs::File::open(archive)
        .map_err(|_| Failure::new("sources", "could not read vendor archive"))?;
    let mut hash = Sha256::new();
    io::copy(&mut input, &mut hash)
        .map_err(|_| Failure::new("sources", "could not hash vendor archive"))?;
    Ok(format!("{:x}", hash.finalize()))
}

// All snapshot queries use Runner so the revision, status, and lock agree.
fn snapshot(
    target: &super::super::Target,
    runner: &mut dyn Runner,
) -> Result<(String, Vec<u8>), Failure> {
    let git = |args: &[&str], runner: &mut dyn Runner| {
        let mut command = git_command();
        command.args(args);
        let output = runner
            .capture(&mut command)
            .map_err(|_| Failure::new("config", "could not inspect the pinned source snapshot"))?;
        if !output.success {
            return Err(Failure::new(
                "config",
                "could not inspect the pinned source snapshot",
            ));
        }
        Ok(output.stdout)
    };
    let revision = git(&["rev-parse", "HEAD"], runner)?;
    let revision = String::from_utf8(revision)
        .map_err(|_| Failure::new("config", "invalid source revision"))?;
    let commit = revision.trim().to_owned();
    let repository = super::super::repository();
    let package = target.folder.strip_prefix(&repository).map_err(|_| {
        Failure::new(
            "config",
            "selected package is outside the source repository",
        )
    })?;
    let package = package
        .to_str()
        .ok_or_else(|| Failure::new("config", "invalid package directory"))?;
    for path in ["Cargo.lock", "Cargo.toml", package] {
        let changes = git(&["diff", "--name-only", &commit, "--", path], runner)?;
        let untracked = git(
            &["ls-files", "--others", "--exclude-standard", "--", path],
            runner,
        )?;
        let tracked = git(&["ls-tree", "--name-only", &commit, "--", path], runner)?;
        if !changes.is_empty() || !untracked.is_empty() || tracked.is_empty() {
            return Err(Failure::new(
                "config",
                format!("{path} differs from the pinned source commit"),
            ));
        }
    }
    let lock = git(&["show", &format!("{commit}:Cargo.lock")], runner)?;
    Ok((commit, lock))
}
