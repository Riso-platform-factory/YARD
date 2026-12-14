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

    fn generator(&self) -> Option<PathBuf> {
        std::env::split_paths(self.path.as_ref()?).find_map(|dir| {
            let path = dir.join("flatpak-cargo-generator");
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
                {"type": "dir", "path": "share", "dest": "share"},
                "cargo-sources.json"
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
        if let Some(linux) = release.get_mut("linux").and_then(toml::Value::as_table_mut)
            && product.linux.metainfo.is_some()
        {
            linux.insert(
                "metainfo".into(),
                toml::Value::String("flatpak-metainfo.xml".into()),
            );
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
                "refused: invalid Flatpak input or missing source generator"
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
        // TODO(linux-flatpak): .deb and .rpm. Part C.
        return Err(Failure::new(
            "arguments",
            "Flatpak generation requires --format flatpak; .deb and .rpm are deferred to Part C",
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
    let generator = if options.manifest_only {
        None
    } else {
        Some(host.generator().ok_or_else(|| {
            Failure::new("tools", "flatpak-cargo-generator was not found on PATH")
        })?)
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
        let icons = make_icons(&temp, &product.icon, &ICON_SIZES)
            .map_err(|e| Failure::new("metadata", e))?;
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
        let sources = temp.join("cargo-sources.json");
        if let Some(generator) = generator {
            step("sources", interrupt)?;
            let lock_path = temp.join("Cargo.lock");
            fs::write(&lock_path, &lock).map_err(|e| Failure::new("sources", e))?;
            let captured = runner
                .capture(
                    Command::new(generator)
                        .arg(&lock_path)
                        .arg("-o")
                        .arg(&sources)
                        .current_dir(super::super::repository()),
                )
                .map_err(|e| Failure::new("sources", e))?;
            not_interrupted("sources", interrupt)?;
            let status = captured
                .status
                .strip_prefix("exit status: ")
                .and_then(|s| s.parse::<i32>().ok());
            tracing::debug!(
                tool = "flatpak-cargo-generator",
                status,
                "source generator finished"
            );
            if !captured.success {
                log::error!(
                    "flatpak-cargo-generator exited with exit status: {}",
                    status.map_or_else(|| "unknown".into(), |n| n.to_string())
                );
                return Err(Failure::new("sources", "flatpak-cargo-generator failed"));
            }
            let data = fs::read(&sources).map_err(|e| Failure::new("sources", e))?;
            let value: serde_json::Value =
                serde_json::from_slice(&data).map_err(|e| Failure::new("sources", e))?;
            if !value.is_array() {
                return Err(Failure::new(
                    "sources",
                    "generator did not produce a source array",
                ));
            }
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
                .publish(&sources, &out.join("cargo-sources.json"))
                .map_err(|e| Failure::new("publish", e))?;
        }
        staging
            .publish(&share, &out.join("share"))
            .map_err(|e| Failure::new("publish", e))?;
        not_interrupted("publish", interrupt)?;
        Ok(FlatpakBundled {
            manifest: out.join(filename),
            share: out.join("share"),
            sources: (!options.manifest_only).then(|| out.join("cargo-sources.json")),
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

// All snapshot queries use Runner so the revision, status, and lock agree.
fn snapshot(
    target: &super::super::Target,
    runner: &mut dyn Runner,
) -> Result<(String, Vec<u8>), Failure> {
    let git = |args: &[&str], runner: &mut dyn Runner| {
        let mut command = Command::new("git");
        command.args(args).current_dir(super::super::repository());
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
