//! `cargo xtask bundle windows`: makes `<Name>-<version>-<arch>-setup.exe`
//! with Inno Setup, and `<Name>-<version>-windows-<arch>.zip`, from a product
//! config. The installer takes its decisions from Zed's `zed.iss`, cut to what
//! YARD has; its script is YARD's own, written from the Inno Setup
//! documentation (https://jrsoftware.org/ishelp/).

mod msix;
pub use msix::{
    MsixBundled, MsixPreview, MsixProfile, WindowsFormat, bundle_windows_msix, msix_manifest,
    preview_msix,
};

mod authenticode;
pub use authenticode::{WindowsSecrets, check_authenticode, sign_windows_file};

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use authenticode::{PfxFolder, SignTools, Signer, command, iscc_sign_tool};
use yard_build_config::{BuildConfig, build_script};

use super::{
    Arch, BinaryArtifact, Failure, Interrupt, PackageSystem, Runner, Staging, arguments, build,
    interrupted_at_end, log_outcome, log_package, not_interrupted, package_checks, read_product,
    resolve_package, setup_base_name, setup_file_name, step, windows_release_name,
};

/// The options of `cargo xtask bundle windows`.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct WindowsArgs {
    /// The Windows package format.
    #[arg(long, value_enum, default_value = "inno")]
    pub format: WindowsFormat,
    /// MSIX distribution profile.
    #[arg(long, value_enum)]
    pub msix_profile: Option<MsixProfile>,
    /// Preview the MSIX manifest and logos without building.
    #[arg(long)]
    pub manifest_only: bool,
    /// MSIX processor architecture (x64).
    #[arg(long)]
    pub arch: Option<String>,
    /// The application package [default: the workspace's one default member].
    #[arg(long, value_name = "NAME")]
    pub package: Option<String>,
    /// The product config [default: product.toml in the application package].
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,
    /// The folder the package goes into [default: dist in the repository].
    #[arg(long, value_name = "FOLDER")]
    pub out: Option<PathBuf>,
    /// Builds a review bundle, whose shortcut and URL command run `dev`, with
    /// a product other than the production one.
    #[arg(long)]
    pub dev: bool,
    /// Refused on Windows: a shortcut and a URL command cannot set
    /// environment values.
    #[arg(long = "env", value_name = "KEY=VALUE")]
    pub env: Vec<String>,
}

/// What the host gives `bundle windows`: its system, and where Inno Setup's
/// compiler and Windows' own tools are looked for.
#[derive(Debug, Clone, Default)]
pub struct WindowsHost {
    /// `std::env::consts::OS`: anything but `windows` is refused.
    pub system: String,
    /// `PATH`, searched first for `ISCC.exe`.
    pub path: Option<OsString>,
    /// `%ProgramFiles(x86)%`, where Inno Setup 6 installs itself.
    pub program_files_x86: Option<OsString>,
    /// `%SystemRoot%`, whose `System32` holds `tar.exe` and `certutil.exe`.
    pub system_root: Option<OsString>,
    /// xtask's own executable, which Inno Setup runs to sign.
    pub xtask: Option<PathBuf>,
}

impl WindowsHost {
    /// This host, from its environment.
    pub fn from_env() -> Self {
        Self {
            system: std::env::consts::OS.to_owned(),
            path: std::env::var_os("PATH"),
            program_files_x86: std::env::var_os("ProgramFiles(x86)"),
            system_root: std::env::var_os("SystemRoot"),
            xtask: std::env::current_exe().ok(),
        }
    }

    /// `ISCC.exe` on `PATH`, else in `%ProgramFiles(x86)%\Inno Setup 6`.
    fn iscc(&self) -> Option<PathBuf> {
        let on_path = self
            .path
            .iter()
            .flat_map(std::env::split_paths)
            .map(|folder| folder.join("ISCC.exe"));
        let installed = self
            .program_files_x86
            .iter()
            .map(|folder| Path::new(folder).join("Inno Setup 6").join("ISCC.exe"));
        on_path.chain(installed).find(|path| path.is_file())
    }

    /// `%SystemRoot%\System32\<parts…>`, never one that `PATH` finds
    /// first, such as Git's `tar`, which cannot write a zip.
    fn system_tool(&self, parts: &[&str]) -> Result<PathBuf, String> {
        let program = parts.last().copied().unwrap_or_default();
        let root = self
            .system_root
            .as_ref()
            .ok_or_else(|| format!("%SystemRoot% is not set, so {program} cannot be found"))?;
        let tool = parts
            .iter()
            .fold(Path::new(root).join("System32"), |path, part| {
                path.join(part)
            });
        if tool.is_file() {
            Ok(tool)
        } else {
            Err(format!(
                "Windows' {program} was not found at {}",
                tool.display()
            ))
        }
    }
}

/// The external programs one run uses, each by its full path.
struct Tools {
    iscc: PathBuf,
    tar: PathBuf,
    certutil: PathBuf,
}

/// Finds the tools: Inno Setup's compiler, and Windows' own `tar.exe` and
/// `certutil.exe`. Inno Setup's version is checked by the script itself,
/// when it compiles (see [`inno_script`]).
fn tools(host: &WindowsHost) -> Result<Tools, Failure> {
    let refuse = |reason: String| Failure::new("tools", reason);
    let iscc = host.iscc().ok_or_else(|| {
        refuse(
            "Inno Setup's compiler was not found: ISCC.exe is neither on PATH nor in %ProgramFiles(x86)%\\Inno Setup 6".into(),
        )
    })?;
    tracing::debug!(iscc = %iscc.display(), "inno setup");
    Ok(Tools {
        iscc,
        tar: host.system_tool(&["tar.exe"]).map_err(refuse)?,
        certutil: host.system_tool(&["certutil.exe"]).map_err(refuse)?,
    })
}

/// The installer and zip with their SHA-256 digests, and the optional symbols folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsBundled {
    /// `<out>/<Name>-<version>-<arch>-setup.exe`.
    pub installer: (PathBuf, String),
    /// `<out>/<Name>-<version>-windows-<arch>.zip`, holding `<Name>/<Name>.exe`.
    pub zip: (PathBuf, String),
    pub symbols: Option<PathBuf>,
}

/// Publishes the installer, zip and optional symbols folder inside the group
/// `bundle-windows`, with the same config fields and step logging as
/// [`super::bundle_macos`]. Anything but Windows is refused at the
/// start.
pub fn bundle_windows(
    options: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<WindowsBundled, Failure> {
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
    let result = bundle(options, host, secrets, interrupt, runner);
    if options.format == WindowsFormat::Msix {
        msix::log_msix_outcome(&result, interrupt);
    } else {
        log_outcome(&result, interrupt);
    }
    result
}

fn bundle(
    options: &WindowsArgs,
    host: &WindowsHost,
    secrets: &WindowsSecrets,
    interrupt: &Interrupt,
    runner: &mut dyn Runner,
) -> Result<WindowsBundled, Failure> {
    tracing::debug!("arguments");
    if options.manifest_only {
        return Err(Failure::new(
            "arguments",
            "--manifest-only output uses preview_msix",
        ));
    }
    if options.format == WindowsFormat::Msix {
        if host.system != "windows" {
            return Err(Failure::new(
                "arguments",
                "MSIX on this host requires --manifest-only via preview_msix",
            ));
        }
        return Err(Failure::new(
            "arguments",
            "MSIX output uses bundle_windows_msix; manifest-only output uses preview_msix",
        ));
    }
    if options.msix_profile.is_some() || options.manifest_only || options.arch.is_some() {
        return Err(Failure::new(
            "arguments",
            "--msix-profile, --manifest-only and --arch require --format msix",
        ));
    }
    let arch = Arch::host()?;
    let refuse = |reason: String| Failure::new("arguments", reason);
    if host.system != "windows" {
        return Err(refuse(format!(
            "bundle windows runs only on Windows, and this system is {}",
            host.system
        )));
    }
    if !options.env.is_empty() {
        return Err(refuse(
            "--env: a Windows review bundle cannot carry environment values, since a shortcut and a URL command cannot set them".into(),
        ));
    }
    let (config, out) = arguments(
        options.config.as_deref(),
        options.out.as_deref(),
        options.dev,
        &[],
    )?;
    let sign_variables = authenticode::sign_variables();
    let (target, config, _) = resolve_package(
        options.package.as_deref(),
        options.dev,
        config,
        &sign_variables,
        interrupt,
        runner,
    )?;
    log_package(&target, &config);

    tracing::debug!("config");
    let product = read_config(&config, options.dev, arch)?;

    tracing::debug!("secrets");
    let certificate = authenticode::certificate(&product, secrets)
        .map_err(|reason| Failure::new("secrets", reason))?;

    tracing::debug!("tools");
    let tools = tools(host)?;
    // A review bundle is signed too, as on macOS, where `--dev` signs with
    // the identity as a release does.
    let sign_tools = certificate
        .as_ref()
        .map(|_| SignTools::new(host))
        .transpose()
        .map_err(|reason| Failure::new("tools", reason))?;

    let artifact = build(
        &target,
        &config,
        options.dev,
        &[],
        &sign_variables,
        interrupt,
        runner,
    )?;

    // The certificate is read before `--out` is made, so a wrong password
    // leaves nothing there. Its folder is removed when this drops, on every
    // path, and before publishing.
    let mut signing = None;
    if let (Some(sign_tools), Some(certificate)) = (&sign_tools, &certificate) {
        step("certificate", interrupt)?;
        let certificate_failure = |reason| Failure::new("certificate", reason);
        let (folder, pfx) = PfxFolder::new(certificate).map_err(certificate_failure)?;
        let signer =
            Signer::new(sign_tools, certificate, &pfx, runner).map_err(certificate_failure)?;
        signing = Some((sign_tools, signer, folder));
    }

    step("icon", interrupt)?;
    let mut job = Job {
        product: &product,
        dev: options.dev,
        artifact: &artifact,
        out: &out,
        tools: &tools,
        signing: signing
            .as_mut()
            .map(|(sign_tools, signer, folder)| (*sign_tools, &*signer, folder)),
        interrupt,
    };
    let result = super::staged(&out, "icon", "windows", |staging| {
        in_temp(staging, &mut job, runner)
    });
    interrupted_at_end(result, interrupt)
}

fn read_config(config: &Path, dev: bool, arch: Arch) -> Result<BuildConfig, Failure> {
    let product = read_product(config, dev, false)?;
    package_checks(config, &product, PackageSystem::Windows, arch)
        .map_err(|reason| Failure::new("config", reason))?;
    let file = config.display();
    if let Some(signing) = &product.windows.signing
        && signing.timestamp_url.contains('"')
    {
        // Inno Setup passes the sign command on with `$q` for a quote, which
        // signtool's command line would read as quoting, not as the URL.
        return Err(Failure::new(
            "config",
            format!(
                "{file}: `release.windows.signing.timestamp_url` must not hold a double quote on Windows, where signtool's command line would read it as quoting"
            ),
        ));
    }
    Ok(product)
}

/// What one run bundles, and with which tools.
struct Job<'a> {
    product: &'a BuildConfig,
    dev: bool,
    artifact: &'a BinaryArtifact,
    out: &'a Path,
    tools: &'a Tools,
    /// With `[release.windows.signing]`: the tools, the signer, and the
    /// `.pfx`'s folder, removed before publishing.
    signing: Option<(&'a SignTools, &'a Signer, &'a mut PfxFolder)>,
    interrupt: &'a Interrupt,
}

/// The installer, zip, and optional symbols folder share one rollback on failure.
fn in_temp(
    staging: &mut Staging,
    job: &mut Job,
    runner: &mut dyn Runner,
) -> Result<WindowsBundled, Failure> {
    let (product, dev, artifact, out, tools, interrupt) = (
        job.product,
        job.dev,
        job.artifact,
        job.out,
        job.tools,
        job.interrupt,
    );
    let name = &product.name;
    let temp = staging.path.clone();
    let icon = temp.join(format!("{name}.ico"));
    build_script::write_windows_icon(&product.icon, &icon)
        .map_err(|reason| Failure::new("icon", reason))?;
    tracing::debug!(icon = %icon.display(), "icon");

    step("bundle", interrupt)?;
    let script = lay_out(
        product,
        dev,
        job.signing.is_some(),
        &artifact.executable,
        &temp,
    )
    .map_err(|error| Failure::new("bundle", format!("could not lay out the bundle: {error}")))?;
    let symbols = stage_symbols(staging, artifact.pdb.as_deref())?;

    let mut iscc = command(&tools.iscc);
    iscc.arg("/Q");
    if let Some((sign_tools, signer, _)) = &job.signing {
        step("sign-app", interrupt)?;
        let app = temp.join(PAYLOAD).join(name).join(format!("{name}.exe"));
        signer
            .sign(&app, runner)
            .map_err(|reason| Failure::new("sign-app", reason))?;
        signer.give_to(&mut iscc);
        iscc.arg(iscc_sign_tool(sign_tools));
    }

    step("installer", interrupt)?;
    let installer = |reason| Failure::new("installer", reason);
    // `/Q` prints only errors, on stderr, where the user reads them, such as
    // the script's refusal of an Inno Setup older than 6.3.
    iscc.arg(&script);
    match &job.signing {
        Some((_, signer, _)) => signer.run_iscc(&mut iscc, runner).map_err(installer)?,
        None => runner
            .run(&mut iscc)
            .map_err(|reason| installer(format!("{reason}; Inno Setup printed why above")))?,
    }
    let setup_name = setup_file_name(product, std::env::consts::ARCH);
    let setup = temp.join(&setup_name);
    if !setup.is_file() {
        return Err(installer(format!(
            "Inno Setup wrote no {}",
            setup.display()
        )));
    }
    if let Some((_, signer, _)) = &job.signing {
        // Inno Setup signed the installer and the uninstaller inside it,
        // through xtask's sign helper.
        step("sign-installer", interrupt)?;
        signer
            .check(&setup, runner)
            .map_err(|reason| Failure::new("sign-installer", reason))?;
    }
    let setup_digest = sha256(&tools.certutil, &setup, runner).map_err(installer)?;

    step("zip", interrupt)?;
    let zip = |reason| Failure::new("zip", reason);
    let staged_zip = temp.join("release.zip");
    runner
        .run(
            command(&tools.tar)
                .args(["-a", "-c", "-f"])
                .arg(&staged_zip)
                .arg("-C")
                .arg(temp.join(PAYLOAD))
                .arg(name),
        )
        .map_err(zip)?;
    let zip_digest = sha256(&tools.certutil, &staged_zip, runner).map_err(zip)?;

    // No release is published while the `.pfx` is still on disk.
    if let Some((_, _, folder)) = &mut job.signing {
        folder
            .remove()
            .map_err(|reason| Failure::new("certificate", reason))?;
    }

    not_interrupted("publish", interrupt)?;
    let published_setup = out.join(&setup_name);
    let release = windows_release_name(product, std::env::consts::ARCH);
    let published_zip = out.join(format!("{release}.zip"));
    // Neither is published while the other could not be.
    super::replaceable_file(&published_setup).map_err(installer)?;
    super::replaceable_file(&published_zip).map_err(zip)?;
    tracing::debug!(destination = %published_setup.display(), "publish");
    let symbols = publish_symbols(staging, symbols, out, &release)?;
    staging
        .publish(&setup, &published_setup)
        .map_err(installer)?;
    tracing::debug!(installer = %published_setup.display(), sha256 = setup_digest, "installer");
    staging.publish(&staged_zip, &published_zip).map_err(zip)?;
    tracing::debug!(zip = %published_zip.display(), sha256 = zip_digest, "zipped");
    Ok(WindowsBundled {
        installer: (published_setup, setup_digest),
        zip: (published_zip, zip_digest),
        symbols,
    })
}

fn stage_symbols(staging: &Staging, pdb: Option<&Path>) -> Result<Option<PathBuf>, Failure> {
    let Some(pdb) = pdb else {
        return Ok(None);
    };
    // Debuggers look for the name recorded by the linker, even when we rename the exe.
    let name = pdb
        .file_name()
        .ok_or_else(|| Failure::new("symbols", "invalid PDB file name"))?;
    let folder = staging.path.join("symbols");
    fs::create_dir(&folder)
        .and_then(|()| fs::copy(pdb, folder.join(name)))
        .map_err(|error| Failure::new("symbols", format!("could not stage the PDB: {error}")))?;
    Ok(Some(folder))
}

fn publish_symbols(
    staging: &mut Staging,
    symbols: Option<PathBuf>,
    out: &Path,
    release: &str,
) -> Result<Option<PathBuf>, Failure> {
    let published = out.join(format!("{release}-symbols"));
    let Some(folder) = symbols else {
        staging
            .remove_dir_if_present(&published)
            .map_err(|reason| Failure::new("publish", reason))?;
        log::warn!("Cargo reported no PDB, so no debug symbols were published");
        return Ok(None);
    };
    staging
        .publish(&folder, &published)
        .map_err(|reason| Failure::new("publish", reason))?;
    Ok(Some(published))
}

/// The folder of the staging folder that holds the app's tree, apart from
/// the files xtask names itself (`release.zip`, the previous files kept while
/// publishing), so that no name meets them.
const PAYLOAD: &str = "payload";

/// Lays out `<folder>/payload/<Name>/<Name>.exe` and `<folder>/<Name>.iss`,
/// and returns the script's path. The icon is already at
/// `<folder>/<Name>.ico`.
fn lay_out(
    product: &BuildConfig,
    dev: bool,
    signed: bool,
    binary: &Path,
    folder: &Path,
) -> io::Result<PathBuf> {
    let name = &product.name;
    let app = folder.join(PAYLOAD).join(name);
    fs::create_dir_all(&app)?;
    fs::copy(binary, app.join(format!("{name}.exe")))?;
    super::write_notices(&app)?;
    let script = folder.join(format!("{name}.iss"));
    fs::write(
        &script,
        inno_script(product, dev, signed, std::env::consts::ARCH),
    )?;
    Ok(script)
}

/// The SHA-256 of `file` in hex, from Windows' `certutil -hashfile`, which
/// prints it on a line of its own, in pairs separated by spaces on older
/// versions.
fn sha256(certutil: &Path, file: &Path, runner: &mut dyn Runner) -> Result<String, String> {
    let output = runner.output(command(certutil).arg("-hashfile").arg(file).arg("SHA256"))?;
    String::from_utf8_lossy(&output)
        .lines()
        .map(|line| line.replace(' ', "").to_ascii_lowercase())
        .find(|line| line.len() == 64 && line.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| "certutil printed no SHA-256".to_owned())
}

/// A parameter of a section: in double quotes, each `"` inside doubled.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// The text of `<Name>.iss`, every value from the config. Paths of the
/// staged files are relative to the script, as Inno Setup's `SourceDir` is
/// the script's folder. The name and the version hold no `{` or `}`, which
/// Inno Setup's preprocessor and its constants would read.
pub fn inno_script(product: &BuildConfig, dev: bool, signed: bool, arch: &str) -> String {
    let name = &product.name;
    let version = &product.version;
    let identifier = &product.identifier;
    let scheme = &product.url_scheme;
    let exe = format!("{{app}}\\{name}.exe");
    let arguments = if dev { "dev " } else { "" };
    let mut text = format!(
        "; Made by `cargo xtask bundle windows` from {identifier}'s product config.\n\
         \n\
         ; `x64compatible` and a UTF-8 script without a byte order mark need Inno\n\
         ; Setup 6.3. Its preprocessor's VER is the compiler's own version, which\n\
         ; neither ISCC's banner nor a package manager's shim gives.\n\
         #if VER < EncodeVer(6,3,0)\n\
         #pragma error \"bundle windows needs Inno Setup 6.3 or later, and this is Inno Setup \" + DecodeVer(VER)\n\
         #endif\n\
         \n\
         [Setup]\n\
         ; The identifier: stable across versions, unique as a reverse-domain name,\n\
         ; and readable in the uninstall key `{identifier}_is1`.\n\
         AppId={identifier}\n\
         AppName={name}\n\
         AppVersion={version}\n\
         AppVerName={name} {version}\n\
         DefaultDirName={{localappdata}}\\Programs\\{name}\n\
         DefaultGroupName={name}\n\
         DisableProgramGroupPage=yes\n\
         PrivilegesRequired=lowest\n"
    );
    match arch {
        "x86_64" => text.push_str(
            "ArchitecturesAllowed=x64compatible\n\
             ArchitecturesInstallIn64BitMode=x64compatible\n",
        ),
        "aarch64" => text.push_str(
            "ArchitecturesAllowed=arm64\n\
             ArchitecturesInstallIn64BitMode=arm64\n",
        ),
        _ => {}
    }
    if !product.file_types.is_empty() {
        text.push_str("ChangesAssociations=yes\n");
    }
    let icon = quoted(&format!("\"{exe}\",0"));
    let command = quoted(&format!("\"{exe}\" {arguments}\"%1\""));
    let file_associations = file_association_registry(product, &icon, &command);
    let mut notices = String::new();
    for (file, _) in super::THIRD_PARTY_NOTICES {
        let source = quoted(&format!("{PAYLOAD}\\{name}\\{file}"));
        writeln!(
            notices,
            "Source: {source}; DestDir: \"{{app}}\"; Flags: ignoreversion"
        )
        .expect("writing to a String succeeds");
    }
    text.push_str(&format!(
        "OutputDir=.\n\
         OutputBaseFilename={setup}\n\
         SetupIconFile={name}.ico\n\
         UninstallDisplayIcon={exe}\n\
         ; The mutex the app creates as `Local\\<this name>`. The installer runs in the\n\
         ; user's session, where Windows opens a name without a prefix in the session\n\
         ; namespace, which is the one `Local\\` names.\n\
         AppMutex={mutex}\n\
         CloseApplications=yes\n\
         {sign_tool}Compression=lzma2\n\
         SolidCompression=yes\n\
         WizardStyle=modern\n\
         \n\
         [Files]\n\
         Source: {source}; DestDir: \"{{app}}\"; Flags: ignoreversion\n\
         {notices}\
         \n\
         [Icons]\n\
         Name: {shortcut}; Filename: {target}; AppUserModelID: {model}{parameters}\n\
         \n\
         [Registry]\n\
         ; Uninstall removes the values written here, then each key once it is empty,\n\
         ; so what another program keeps under the scheme stays.\n\
         Root: HKCU; Subkey: {key}; ValueType: none; Flags: uninsdeletekeyifempty\n\
         Root: HKCU; Subkey: {key}; ValueType: string; ValueName: \"\"; ValueData: {url_name}; Flags: uninsdeletevalue\n\
         Root: HKCU; Subkey: {key}; ValueType: string; ValueName: \"URL Protocol\"; ValueData: \"\"; Flags: uninsdeletevalue\n\
         Root: HKCU; Subkey: {icon_key}; ValueType: none; Flags: uninsdeletekeyifempty\n\
         Root: HKCU; Subkey: {icon_key}; ValueType: string; ValueName: \"\"; ValueData: {icon}; Flags: uninsdeletevalue\n\
         Root: HKCU; Subkey: {shell_key}; ValueType: none; Flags: uninsdeletekeyifempty\n\
         Root: HKCU; Subkey: {open_key}; ValueType: none; Flags: uninsdeletekeyifempty\n\
         Root: HKCU; Subkey: {command_key}; ValueType: none; Flags: uninsdeletekeyifempty\n\
         Root: HKCU; Subkey: {command_key}; ValueType: string; ValueName: \"\"; ValueData: {command}; Flags: uninsdeletevalue\n\
         {file_associations}\n\
         ; Remove the login entry if the app created it after installation.\n\
         Root: HKCU; Subkey: \"Software\\Microsoft\\Windows\\CurrentVersion\\Run\"; ValueType: none; ValueName: {model}; Flags: dontcreatekey uninsdeletevalue\n\
         \n\
         [Run]\n\
         Filename: {target}; {run_parameters}Description: {launch}; Flags: nowait postinstall skipifsilent\n",
        setup = setup_base_name(product, arch),
        mutex = yard_product::instance_name(identifier),
        // The sign tool's command comes from ISCC's command line, so the
        // script holds no path or thumbprint; Inno Setup also signs the
        // uninstaller (`SignedUninstaller` is yes by default with it).
        sign_tool = if signed {
            format!("SignTool={}\n", authenticode::SIGN_TOOL)
        } else {
            String::new()
        },
        source = quoted(&format!("{PAYLOAD}\\{name}\\{name}.exe")),
        shortcut = quoted(&format!("{{userprograms}}\\{name}")),
        target = quoted(&exe),
        model = quoted(identifier),
        parameters = if dev { "; Parameters: \"dev\"" } else { "" },
        run_parameters = if dev { "Parameters: \"dev\"; " } else { "" },
        key = quoted(&format!("Software\\Classes\\{scheme}")),
        icon_key = quoted(&format!("Software\\Classes\\{scheme}\\DefaultIcon")),
        shell_key = quoted(&format!("Software\\Classes\\{scheme}\\shell")),
        open_key = quoted(&format!("Software\\Classes\\{scheme}\\shell\\open")),
        command_key = quoted(&format!("Software\\Classes\\{scheme}\\shell\\open\\command")),
        url_name = quoted(&format!("URL:{name}")),
        launch = quoted(&format!("Launch {name}")),
    ));
    text
}

fn file_association_registry(product: &BuildConfig, icon: &str, command: &str) -> String {
    let mut text = String::new();
    for file_type in &product.file_types {
        let name = quoted(&file_type.name);
        for extension in &file_type.extensions {
            let progid = format!("{}.{extension}", product.identifier);
            let key = format!("Software\\Classes\\{progid}");
            let dot = format!("Software\\Classes\\.{extension}");
            let open_with = format!("{dot}\\OpenWithProgids");
            write!(
                text,
                "\n\
                 Root: HKCU; Subkey: \"{key}\"; ValueType: string; ValueName: \"\"; ValueData: {name}; Flags: uninsdeletekey\n\
                 Root: HKCU; Subkey: \"{key}\\DefaultIcon\"; ValueType: string; ValueName: \"\"; ValueData: {icon}\n\
                 Root: HKCU; Subkey: \"{key}\\shell\\open\\command\"; ValueType: string; ValueName: \"\"; ValueData: {command}\n\
                 Root: HKCU; Subkey: \"{dot}\"; ValueType: none; Flags: uninsdeletekeyifempty\n\
                 Root: HKCU; Subkey: \"{open_with}\"; ValueType: none; Flags: uninsdeletekeyifempty\n\
                 Root: HKCU; Subkey: \"{open_with}\"; ValueType: string; ValueName: \"{progid}\"; ValueData: \"\"; Flags: uninsdeletevalue\n"
            ).unwrap();
        }
    }
    text
}
