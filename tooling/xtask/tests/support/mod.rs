//! What the tests of `bundle macos` share: temporary folders, the configs
//! under test, a runner that records commands instead of running them, and a
//! reader of the `Info.plist` text.

#[allow(dead_code)]
pub mod update;

#[allow(dead_code)]
pub mod capture;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A folder of its own under the system's temporary folder, removed when it
/// drops.
pub struct TempDir(PathBuf);
impl TempDir {
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "xtask-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    // Windows canonicalization prepends a verbatim prefix that Git and xmllint
    // interpret as part of the filename. temp_dir already gives an absolute path.
    #[cfg(not(windows))]
    let path = path.canonicalize().unwrap();
    TempDir(path)
}

/// A config under test of `yard_build_config`.
pub fn under_test(name: &str) -> PathBuf {
    xtask::repository()
        .join("crates/yard_build_config/tests/configs")
        .join(name)
        .join("product.toml")
        .canonicalize()
        .unwrap()
}

/// Writes `<folder>/product.toml` with these values and the icon of `plain`.
pub fn config_in(
    folder: &Path,
    name: &str,
    version: &str,
    identifier: &str,
    scheme: &str,
) -> PathBuf {
    std::fs::copy(
        under_test("plain").with_file_name("icon.png"),
        folder.join("icon.png"),
    )
    .unwrap();
    let path = folder.join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = {name:?}\nversion = {version:?}\nidentifier = {identifier:?}\n\
             url_scheme = {scheme:?}\nicon = \"icon.png\"\n"
        ),
    )
    .unwrap();
    path
}

/// A command as the runner was given it.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The program's file name without `.exe`.
    pub program: String,
    /// The program as it was given, a full path when it is one.
    pub path: PathBuf,
    pub args: Vec<String>,
    /// Set variables with their value, removed ones with `None`.
    pub envs: Vec<(String, Option<String>)>,
    pub dir: Option<PathBuf>,
    /// What was written to its stdin, for `Runner::input`.
    pub input: Option<String>,
}

/// The SHA-256 the fake `shasum` prints.
pub const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// What runs on the bundle being verified.
pub type Hook = Box<dyn FnMut(&Path)>;

/// What runs as a command starts.
pub type CommandHook = Box<dyn FnMut(&Recorded)>;

/// The thumbprint of the fake timestamp server's certificate.
pub const TIMESTAMP: &str = "1234567890123456789012345678901234567890";

/// The thumbprint of the fake Windows signing certificate.
pub const THUMBPRINT: &str = "ABCDEF0123456789ABCDEF0123456789ABCDEF01";

/// The search list the fake `security list-keychains` prints.
pub const LOGIN_KEYCHAIN: &str = "/Users/test/Library/Keychains/login.keychain-db";

/// Records every command and does only what the next step needs: `cargo
/// metadata` reports `yard` (default member) and `north_star`, `cargo build`
/// reports `binary` for the requested `--bin`, `iconutil`, `ditto`, `hdiutil`,
/// `tar -czf`, Windows' `tar -a -c -f`, and `ISCC` write their output file,
/// `shasum`, `sha256sum`, and `certutil` print [`DIGEST`], `security
/// list-keychains` prints and sets `search_list` (at first [`LOGIN_KEYCHAIN`]),
/// `create-keychain` writes the keychain's file as `<path>-db`,
/// `delete-keychain` takes the keychain out of `search_list`, and
/// `notarytool submit` reports `notarization` and fails unless it is
/// `Accepted`.
/// `on_command` sees every command as it starts. `fail` and `also_fail` make
/// a program, or a program and its first argument (such as `security
/// delete-keychain`), fail, after `on_fail` runs; `on_verify` runs on the
/// bundle when `codesign --verify` is asked for.
pub struct FakeRunner {
    pub commands: Vec<Recorded>,
    pub binary: PathBuf,
    pub fail: Option<&'static str>,
    pub also_fail: Option<&'static str>,
    /// What runs when a command fails, as a signal would arrive during it.
    pub on_fail: Option<Box<dyn FnMut()>>,
    /// What runs as each command starts.
    pub on_command: Option<CommandHook>,
    pub on_verify: Option<Hook>,
    /// The thumbprint of the certificate the fake Windows PowerShell reads.
    pub thumbprint: String,
    /// What the fake PowerShell that reads the `.pfx` prints, else one
    /// signing certificate of `thumbprint`.
    pub leaf_report: Option<String>,
    /// What each `Get-AuthenticodeSignature` reports, in turn; once empty,
    /// a `Valid` signature of `signer`.
    pub signature_reports: std::collections::VecDeque<String>,
    /// The signer of the default signature report, else `thumbprint`.
    pub signer: Option<String>,
    /// What `signtool` prints, on stdout when it succeeds and on stderr when
    /// it fails.
    pub signtool_output: String,
    /// Optional output for `signtool verify` (falls back to `signtool_output`).
    pub signtool_verify_output: Option<String>,
    /// What `MakeAppx` prints, on stdout when it succeeds and on stderr when
    /// it fails.
    pub makeappx_output: String,
    /// Whether `MakeAppx pack` writes the `/p <file>.msix` output file.
    pub makeappx_writes_file: bool,
    /// The bytes `MakeAppx pack` writes to `/p <file>.msix`.
    pub msix_bytes: Vec<u8>,
    /// The `.pfx` as Windows PowerShell read it.
    pub pfx_seen: Option<Vec<u8>>,
    /// Makes a command fail when one of its arguments holds this text, such
    /// as one PowerShell script among others.
    pub fail_containing: Option<&'static str>,
    /// The programs run through `Runner::capture`, in order.
    pub captured: Vec<String>,
    /// Whether `certutil` prints the digest in pairs separated by spaces,
    /// as older Windows does.
    pub certutil_spaced: bool,
    /// The status `notarytool submit` reports.
    pub notarization: &'static str,
    /// The notarization key's file as `notarytool submit` found it.
    pub key_seen: Option<Vec<u8>>,
    /// The certificate's file as `security import` found it, with its mode.
    pub certificate_seen: Option<(Vec<u8>, u32)>,
    /// Whether `security list-keychains` prints nothing.
    pub no_keychains: bool,
    /// The user's keychain search list, shared so a hook can change it
    /// during the run.
    pub search_list: Arc<Mutex<Vec<String>>>,
    /// The targets `rustup target list --installed` prints, one per line.
    pub installed_targets: Vec<&'static str>,
    /// What `lipo -archs` prints on stdout.
    pub lipo_archs: String,
    /// The Cargo target folder `cargo metadata` reports as `target_directory`.
    pub target_dir: PathBuf,
    /// Optional custom artifact paths `cargo build --target <triple>` reports.
    pub target_binaries: std::collections::BTreeMap<String, PathBuf>,
    /// Optional PDB path included in `filenames` of Cargo's `compiler-artifact`
    /// message for the requested binary.
    pub pdb: Option<PathBuf>,
}

impl FakeRunner {
    /// A runner whose build reports a binary in `folder`.
    pub fn new(folder: &Path) -> Self {
        let binary = folder.join("yard-binary");
        std::fs::write(&binary, b"the yard binary").unwrap();
        let target_dir = folder.join("target");
        std::fs::create_dir_all(&target_dir).unwrap();
        Self {
            commands: Vec::new(),
            binary,
            fail: None,
            also_fail: None,
            on_fail: None,
            on_command: None,
            on_verify: None,
            certutil_spaced: false,
            thumbprint: THUMBPRINT.to_owned(),
            leaf_report: None,
            captured: Vec::new(),
            signature_reports: Default::default(),
            signer: None,
            signtool_output: "Done Adding Additional Store\r\nSuccessfully signed\r\n".into(),
            signtool_verify_output: None,
            makeappx_output: "Microsoft (R) MakeAppx Tool\r\nPackage creation succeeded.\r\n"
                .into(),
            makeappx_writes_file: true,
            msix_bytes: b"fake msix package".to_vec(),
            pfx_seen: None,
            fail_containing: None,
            notarization: "Accepted",
            key_seen: None,
            certificate_seen: None,
            no_keychains: false,
            search_list: Arc::new(Mutex::new(vec![LOGIN_KEYCHAIN.to_owned()])),
            installed_targets: vec!["aarch64-apple-darwin", "x86_64-apple-darwin"],
            lipo_archs: "x86_64 arm64\n".into(),
            target_dir,
            target_binaries: Default::default(),
            pdb: None,
        }
    }

    pub fn programs(&self) -> Vec<&str> {
        self.commands.iter().map(|c| c.program.as_str()).collect()
    }

    fn record(&mut self, command: &Command, input: Option<&[u8]>) -> Result<Recorded, String> {
        let recorded = Recorded {
            // `cargo.exe` reads as `cargo`, and `ISCC.exe` as `ISCC`, on
            // every system.
            program: {
                let name = Path::new(command.get_program())
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                match name
                    .strip_suffix(".exe")
                    .or_else(|| name.strip_suffix(".EXE"))
                {
                    Some(stem) => stem.to_owned(),
                    None => name,
                }
            },
            path: PathBuf::from(command.get_program()),
            args: command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            envs: command
                .get_envs()
                .map(|(key, value)| {
                    (
                        key.to_string_lossy().into_owned(),
                        value.map(|value| value.to_string_lossy().into_owned()),
                    )
                })
                .collect(),
            dir: command.get_current_dir().map(Path::to_path_buf),
            input: input.map(|input| String::from_utf8(input.to_vec()).unwrap()),
        };
        self.commands.push(recorded.clone());
        if let Some(hook) = &mut self.on_command {
            hook(&recorded);
        }
        let first = recorded.args.first().cloned().unwrap_or_default();
        let with_first = format!("{} {first}", recorded.program);
        let containing = self
            .fail_containing
            .is_some_and(|text| recorded.args.iter().any(|arg| arg.contains(text)));
        if containing
            || [self.fail, self.also_fail]
                .into_iter()
                .flatten()
                .any(|fail| {
                    fail.eq_ignore_ascii_case(&recorded.program)
                        || fail.eq_ignore_ascii_case(&with_first)
                })
        {
            if let Some(hook) = &mut self.on_fail {
                hook();
            }
            return Err(format!("{} exited with exit status: 1", recorded.program));
        }
        Ok(recorded)
    }
}

/// What Inno Setup writes: `<OutputDir>/<OutputBaseFilename>.exe`, relative
/// to the script.
fn write_setup(script: &Path) {
    let text = std::fs::read_to_string(script).unwrap();
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .unwrap()
            .to_owned()
    };
    let setup = script
        .parent()
        .unwrap()
        .join(value("OutputDir"))
        .join(format!("{}.exe", value("OutputBaseFilename")));
    std::fs::write(setup, b"setup").unwrap();
}

/// Writes `/p <path>` for `MakeAppx pack`, checking that `/d <folder>` exists.
fn write_msix_output(args: &[String], bytes: &[u8]) {
    let dir = args
        .iter()
        .position(|arg| arg.eq_ignore_ascii_case("/d"))
        .and_then(|index| args.get(index + 1))
        .map(Path::new)
        .expect("MakeAppx pack needs /d <folder>");
    assert!(
        dir.is_dir(),
        "MakeAppx pack /d folder must exist: {}",
        dir.display()
    );
    let output = args
        .iter()
        .position(|arg| arg.eq_ignore_ascii_case("/p"))
        .and_then(|index| args.get(index + 1))
        .map(Path::new)
        .expect("MakeAppx pack needs /p <file>.msix");
    std::fs::write(output, bytes).unwrap();
}

/// Writes `-output <path>` for `lipo -create`, after checking its inputs exist.
fn write_lipo_output(args: &[String]) {
    let mut output = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-create" => index += 1,
            "-output" => {
                output = args.get(index + 1).map(Path::new);
                index += 2;
            }
            input => {
                assert!(
                    Path::new(input).is_file(),
                    "lipo -create input must exist: {input}"
                );
                index += 1;
            }
        }
    }
    let output = output.expect("lipo -create needs -output <path>");
    std::fs::write(output, b"the universal binary").unwrap();
}

impl xtask::Runner for FakeRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        let recorded = self.record(command, None)?;
        let last = recorded.args.last().map(PathBuf::from);
        match recorded.program.as_str() {
            "iconutil" | "ditto" | "hdiutil" => std::fs::write(last.unwrap(), b"made").unwrap(),
            "dsymutil" => {
                let output = recorded
                    .args
                    .windows(2)
                    .find(|pair| pair[0] == "-o")
                    .map(|pair| PathBuf::from(&pair[1]))
                    .expect("dsymutil needs -o <path>");
                let dwarf = output.join("Contents/Resources/DWARF");
                std::fs::create_dir_all(&dwarf).unwrap();
                std::fs::write(dwarf.join("binary"), b"dsym").unwrap();
            }
            "lipo" if recorded.args.iter().any(|arg| arg == "-create") => {
                write_lipo_output(&recorded.args);
            }
            "tar" if recorded.args[0] == "-czf" => {
                std::fs::write(&recorded.args[1], b"made").unwrap()
            }
            // Windows' `tar -a -c -f <zip>`.
            "tar" => {
                let file = recorded.args.iter().position(|arg| arg == "-f").unwrap();
                std::fs::write(&recorded.args[file + 1], b"made").unwrap()
            }
            "ISCC" => write_setup(&last.unwrap()),
            program if program.eq_ignore_ascii_case("makeappx") => {
                if self.makeappx_writes_file {
                    write_msix_output(&recorded.args, &self.msix_bytes);
                }
            }
            "codesign" if recorded.args[0] == "--verify" => {
                if let Some(hook) = &mut self.on_verify {
                    hook(&last.unwrap());
                }
            }
            "security" if recorded.args[0] == "list-keychains" => {
                let set = recorded.args.iter().position(|arg| arg == "-s").unwrap();
                *self.search_list.lock().unwrap() = recorded.args[set + 1..].to_vec();
            }
            "security" if recorded.args[0] == "delete-keychain" => {
                let keychain = &recorded.args[1];
                self.search_list
                    .lock()
                    .unwrap()
                    .retain(|entry| entry != keychain);
            }
            _ => {}
        }
        Ok(())
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        let recorded = self.record(command, Some(input))?;
        let line = recorded.input.unwrap();
        if line.starts_with("create-keychain ") {
            let path = line.split('"').nth(3).unwrap();
            std::fs::write(format!("{path}-db"), b"keychain").unwrap();
        }
        if line.starts_with("import ") {
            let path = line.split('"').nth(1).unwrap();
            let bytes = std::fs::read(path).unwrap();
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0;
            self.certificate_seen = Some((bytes, mode));
        }
        Ok(Vec::new())
    }

    fn capture(&mut self, command: &mut Command) -> Result<xtask::Captured, String> {
        let failed = |stderr: String| xtask::Captured {
            success: false,
            status: "exit code: 1".into(),
            stdout: Vec::new(),
            stderr: stderr.into_bytes(),
        };
        let recorded = match self.record(command, None) {
            Ok(recorded) => recorded,
            Err(_) => {
                let program = Path::new(command.get_program())
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                self.captured.push(program.clone());
                return Ok(if program.eq_ignore_ascii_case("makeappx") {
                    failed(self.makeappx_output.clone())
                } else if program.eq_ignore_ascii_case("signtool") {
                    let is_verify = command
                        .get_args()
                        .next()
                        .is_some_and(|arg| arg.eq_ignore_ascii_case("verify"));
                    let output = if is_verify {
                        self.signtool_verify_output
                            .clone()
                            .unwrap_or_else(|| self.signtool_output.clone())
                    } else {
                        self.signtool_output.clone()
                    };
                    failed(output)
                } else if program == "ISCC" {
                    failed(self.signtool_output.clone())
                } else {
                    // As the script prints a failed import, with PowerShell's
                    // raw error block on stderr.
                    xtask::Captured {
                        stdout: b"error=System.Security.Cryptography.CryptographicException\r\n"
                            .to_vec(),
                        ..failed(
                            "Exception calling \"Import\"\r\nCategoryInfo : NotSpecified\r\n"
                                .into(),
                        )
                    }
                });
            }
        };
        self.captured.push(recorded.program.clone());
        let stdout = match recorded.program.as_str() {
            "ISCC" => {
                write_setup(Path::new(recorded.args.last().unwrap()));
                String::new()
            }
            program if program.eq_ignore_ascii_case("makeappx") => {
                if self.makeappx_writes_file {
                    write_msix_output(&recorded.args, &self.msix_bytes);
                }
                self.makeappx_output.clone()
            }
            program if program.eq_ignore_ascii_case("signtool") => {
                let is_verify = recorded
                    .args
                    .first()
                    .is_some_and(|arg| arg.eq_ignore_ascii_case("verify"));
                if is_verify {
                    self.signtool_verify_output
                        .clone()
                        .unwrap_or_else(|| self.signtool_output.clone())
                } else {
                    self.signtool_output.clone()
                }
            }
            "powershell" => {
                let file = recorded
                    .envs
                    .iter()
                    .find(|(key, _)| key == "XTASK_SIGN_PFX")
                    .and_then(|(_, value)| value.clone())
                    .unwrap();
                self.pfx_seen = Some(std::fs::read(file).unwrap());
                self.leaf_report
                    .clone()
                    .unwrap_or_else(|| format!("count=1\r\nthumbprint={}\r\n", self.thumbprint))
            }
            other => panic!("{other} is not captured"),
        };
        Ok(xtask::Captured {
            success: true,
            status: "exit code: 0".into(),
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
        })
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        let recorded = self.record(command, None)?;
        assert_eq!(recorded.args[..2], ["notarytool", "submit"]);
        let key = recorded.args.iter().position(|arg| arg == "--key").unwrap();
        self.key_seen = Some(std::fs::read(&recorded.args[key + 1]).unwrap());
        let report = serde_json::json!({
            "id": "submission-1",
            "status": self.notarization,
            "message": "Processing complete",
        });
        Ok((
            self.notarization == "Accepted",
            report.to_string().into_bytes(),
        ))
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        let recorded = self.record(command, None)?;
        Ok(match recorded.program.as_str() {
            "security" if self.no_keychains => Vec::new(),
            "security" => self
                .search_list
                .lock()
                .unwrap()
                .iter()
                .map(|keychain| format!("    \"{keychain}\"\n"))
                .collect::<String>()
                .into_bytes(),
            "shasum" | "sha256sum" => format!("{DIGEST}  {}\n", recorded.args.last().unwrap()).into_bytes(),
            "powershell" if recorded.args.last().unwrap().contains("Get-AuthenticodeSignature") => {
                self.signature_reports
                    .pop_front()
                    .unwrap_or_else(|| {
                        format!(
                            "status=Valid\r\ntype=Authenticode\r\nsigner={}\r\ntimestamp={TIMESTAMP}\r\n",
                            self.signer.as_deref().unwrap_or(&self.thumbprint)
                        )
                    })
                    .into_bytes()
            }
            "certutil" => {
                let digest = if self.certutil_spaced {
                    DIGEST
                        .as_bytes()
                        .chunks(2)
                        .map(|pair| std::str::from_utf8(pair).unwrap().to_uppercase())
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    DIGEST.to_owned()
                };
                format!(
                    "SHA256 hash of {}:\r\n{digest}\r\nCertUtil: -hashfile command completed successfully.\r\n",
                    recorded.args[1]
                )
                .into_bytes()
            }
            "cargo" | "cargo.exe"
                if recorded.args.first().map(String::as_str) == Some("metadata") =>
            {
                let repo = xtask::repository();
                let yard_id = "path+file:///workspace/app/yard#0.1.0";
                let north_star_id =
                    "path+file:///workspace/tooling/xtask/tests/configs/north_star#0.1.0";
                serde_json::json!({
                    "packages": [
                        {
                            "name": "yard",
                            "id": yard_id,
                            "manifest_path": repo.join("app").join("yard").join("Cargo.toml"),
                            "targets": [
                                {"name": "yard", "kind": ["lib"]},
                                {"name": "yard", "kind": ["bin"]},
                            ],
                        },
                        {
                            "name": "north_star",
                            "id": north_star_id,
                            "manifest_path": repo
                                .join("tooling")
                                .join("xtask")
                                .join("tests")
                                .join("configs")
                                .join("north_star")
                                .join("Cargo.toml"),
                            "targets": [
                                {"name": "north_star", "kind": ["lib"]},
                                {"name": "north_star", "kind": ["bin"]},
                            ],
                        },
                    ],
                    "workspace_members": [yard_id, north_star_id],
                    "workspace_default_members": [yard_id],
                    "target_directory": self.target_dir,
                })
                .to_string()
                .into_bytes()
            }
            "rustup" => self
                .installed_targets
                .iter()
                .map(|target| format!("{target}\n"))
                .collect::<String>()
                .into_bytes(),
            "lipo" if recorded.args.iter().any(|arg| arg == "-create") => {
                write_lipo_output(&recorded.args);
                Vec::new()
            }
            "lipo" if recorded.args.first().map(String::as_str) == Some("-archs") => {
                let binary = recorded
                    .args
                    .get(1)
                    .map(Path::new)
                    .expect("lipo -archs needs <path>");
                assert!(
                    binary.is_file(),
                    "lipo -archs target must exist: {}",
                    binary.display()
                );
                self.lipo_archs.as_bytes().to_vec()
            }
            "cargo" | "cargo.exe" => {
                let binary = recorded
                    .args
                    .windows(2)
                    .find(|pair| pair[0] == "--bin")
                    .map(|pair| pair[1].as_str())
                    .unwrap_or("yard");
                let executable = match recorded
                    .args
                    .windows(2)
                    .find(|pair| pair[0] == "--target")
                    .map(|pair| pair[1].as_str())
                    .or_else(|| {
                        recorded
                            .args
                            .iter()
                            .find_map(|arg| arg.strip_prefix("--target="))
                    }) {
                    Some(triple) => match self.target_binaries.get(triple) {
                        Some(executable) => {
                            if let Some(parent) = executable.parent() {
                                std::fs::create_dir_all(parent).unwrap();
                            }
                            if !executable.exists() {
                                std::fs::write(executable, format!("the {triple} binary")).unwrap();
                            }
                            executable.clone()
                        }
                        None => {
                            let folder = self.target_dir.join(triple).join("release");
                            std::fs::create_dir_all(&folder).unwrap();
                            let file_name = if triple.contains("windows") {
                                format!("{binary}.exe")
                            } else {
                                binary.to_owned()
                            };
                            let executable = folder.join(file_name);
                            if !executable.exists() {
                                std::fs::write(&executable, format!("the {triple} binary"))
                                    .unwrap();
                            }
                            executable
                        }
                    },
                    None => self.binary.clone(),
                };
                let mut filenames = vec![executable.clone()];
                if let Some(pdb) = &self.pdb {
                    filenames.push(pdb.clone());
                }
                format!(
                    "{}\n{}\n{}\n{}\n",
                    serde_json::json!({
                        "reason": "compiler-artifact",
                        "target": {"name": "yard_log", "kind": ["lib"]},
                        "executable": null
                    }),
                    serde_json::json!({
                        "reason": "compiler-artifact",
                        "target": {"name": binary, "kind": ["lib"]},
                        "executable": null
                    }),
                    serde_json::json!({
                        "reason": "compiler-artifact",
                        "target": {"name": binary, "kind": ["bin"]},
                        "executable": executable,
                        "filenames": filenames,
                    }),
                    serde_json::json!({"reason": "build-finished", "success": true}),
                )
                .into_bytes()
            }
            program if program.eq_ignore_ascii_case("makeappx") => {
                if self.makeappx_writes_file {
                    write_msix_output(&recorded.args, &self.msix_bytes);
                }
                self.makeappx_output.as_bytes().to_vec()
            }
            program if program.eq_ignore_ascii_case("signtool") => {
                let is_verify = recorded
                    .args
                    .first()
                    .is_some_and(|arg| arg.eq_ignore_ascii_case("verify"));
                if is_verify {
                    self.signtool_verify_output
                        .clone()
                        .unwrap_or_else(|| self.signtool_output.clone())
                        .into_bytes()
                } else {
                    self.signtool_output.as_bytes().to_vec()
                }
            }
            _ => Vec::new(),
        })
    }
}

/// Asserts that only `cargo metadata --no-deps --format-version 1` ran, and
/// nothing was tested, built, or packaged.
pub fn assert_only_metadata(runner: &FakeRunner) {
    assert_eq!(
        runner.programs(),
        ["cargo"],
        "only cargo metadata should have run: {:?}",
        runner.commands
    );
    assert_eq!(
        runner.commands[0].args,
        ["metadata", "--no-deps", "--format-version", "1"]
    );
}

/// A value of a property list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plist {
    String(String),
    Bool(bool),
    Array(Vec<Plist>),
    Dict(Vec<(String, Plist)>),
}

impl Plist {
    pub fn get(&self, key: &str) -> Option<&Plist> {
        match self {
            Plist::Dict(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn keys(&self) -> Vec<&str> {
        match self {
            Plist::Dict(entries) => entries.iter().map(|(k, _)| k.as_str()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn string(value: &str) -> Plist {
        Plist::String(value.to_owned())
    }
}

/// Reads an XML property list made of `dict`, `key`, `string`, `array`, and
/// `true`/`false`: the root value inside `<plist>`.
pub fn parse_plist(text: &str) -> Plist {
    let mut rest = text.trim_start();
    for prefix in ["<?xml", "<!DOCTYPE", "<plist"] {
        assert!(rest.starts_with(prefix), "expected {prefix} at {rest:?}");
        rest = rest[rest.find('>').unwrap() + 1..].trim_start();
    }
    let (value, rest) = value(rest);
    assert_eq!(rest.trim(), "</plist>", "after the root value");
    value
}

fn unescape(text: &str) -> String {
    assert!(!text.contains('<'), "markup in text {text:?}");
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#13;", "\r")
        .replace("&amp;", "&")
}

/// The text up to `</tag>`, and what follows it.
fn text<'a>(rest: &'a str, tag: &str) -> (String, &'a str) {
    let close = format!("</{tag}>");
    let end = rest.find(&close).unwrap_or_else(|| panic!("no {close}"));
    (
        unescape(&rest[..end]),
        rest[end + close.len()..].trim_start(),
    )
}

fn value(rest: &str) -> (Plist, &str) {
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix("<string>") {
        let (text, rest) = text(rest, "string");
        (Plist::String(text), rest)
    } else if let Some(rest) = rest.strip_prefix("<true/>") {
        (Plist::Bool(true), rest.trim_start())
    } else if let Some(rest) = rest.strip_prefix("<false/>") {
        (Plist::Bool(false), rest.trim_start())
    } else if let Some(mut rest) = rest.strip_prefix("<array>") {
        let mut items = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("</array>") {
                return (Plist::Array(items), after.trim_start());
            }
            let (item, after) = value(rest);
            items.push(item);
            rest = after;
        }
    } else if let Some(mut rest) = rest.strip_prefix("<dict>") {
        let mut entries = Vec::new();
        loop {
            rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("</dict>") {
                return (Plist::Dict(entries), after.trim_start());
            }
            let after = rest
                .strip_prefix("<key>")
                .unwrap_or_else(|| panic!("expected <key> at {rest:?}"));
            let (key, after) = text(after, "key");
            let (item, after) = value(after);
            entries.push((key, item));
            rest = after;
        }
    } else {
        panic!("unexpected value at {rest:?}")
    }
}

/// Encodes standard base64, as the secrets in the environment are.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let mut buffer = [0u8; 3];
        buffer[..chunk.len()].copy_from_slice(chunk);
        let number = u32::from_be_bytes([0, buffer[0], buffer[1], buffer[2]]);
        for index in 0..4 {
            if index <= chunk.len() {
                text.push(ALPHABET[(number >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// A copy of the `signed` config in `folder`, with `notarize` and `dmg` as
/// given.
pub fn signed_config(folder: &Path, notarize: bool, dmg: bool) -> PathBuf {
    let signed = under_test("signed");
    for file in ["icon.png", "entitlements.plist"] {
        std::fs::copy(signed.with_file_name(file), folder.join(file)).unwrap();
    }
    let text = std::fs::read_to_string(&signed)
        .unwrap()
        .replace("notarize = true", &format!("notarize = {notarize}"))
        .replace("dmg = true", &format!("dmg = {dmg}"));
    let path = folder.join("product.toml");
    std::fs::write(&path, text).unwrap();
    path
}

pub fn new_app_manifest(manifest: &str) -> String {
    let mut manifest = manifest.to_owned();
    if !manifest.contains("[workspace.dependencies]") {
        manifest.push_str("\n[workspace.dependencies]\n");
    }
    if !manifest.contains("\nyard_ui =") {
        manifest.push_str("yard_ui = { path = \"crates/yard_ui\", default-features = false }\n");
    }
    for dependency in NEW_APP_DEPENDENCIES {
        manifest.push_str(&format!(
            "{dependency} = {{ path = \"platform/{dependency}\", default-features = false }}\n"
        ));
    }
    let package = "[workspace.package]";
    let fields = "publish = false\nlicense = \"GPL-3.0-or-later\"";
    if !manifest.contains(package) {
        manifest.push_str(&format!("\n{package}\nedition = \"2024\"\n{fields}\n"));
    } else if !manifest.contains("publish = false") {
        manifest = manifest.replace(package, &format!("{package}\n{fields}"));
    }
    manifest
}

const NEW_APP_DEPENDENCIES: &[&str] = &[
    "gpui",
    "yard_app",
    "yard_i18n",
    "yard_product",
    "yard_shell",
    "command_palette",
    "settings_editor",
    "yard_build_config",
    "yard_test",
];

pub fn new_app_workspace_targets(root: &Path) {
    for folder in ["app/yard", "crates/yard_ui", "crates/alpha"] {
        let folder = root.join(folder);
        if folder.is_dir() {
            std::fs::create_dir(folder.join("src")).unwrap();
            std::fs::write(folder.join("src/lib.rs"), "").unwrap();
        }
    }
    use std::io::Write as _;
    let mut yard = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("app/yard/Cargo.toml"))
        .unwrap();
    writeln!(yard, "\n[dependencies]").unwrap();
    for dependency in NEW_APP_DEPENDENCIES {
        writeln!(yard, "{dependency}.workspace = true").unwrap();
        let folder = root.join("platform").join(dependency);
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("src/lib.rs"), "").unwrap();
        let mut manifest =
            format!("[package]\nname = {dependency:?}\nversion = \"0.1.0\"\nedition = \"2024\"\n");
        if *dependency == "gpui" {
            manifest.push_str("\n[features]\ntest-support = []\n");
        }
        if *dependency == "yard_app" {
            manifest.push_str("\n[dependencies]\nlog = { path = \"../log\" }\n");
        }
        std::fs::write(folder.join("Cargo.toml"), manifest).unwrap();
    }
    let log = root.join("platform/log");
    std::fs::create_dir_all(log.join("src")).unwrap();
    std::fs::write(log.join("src/lib.rs"), "").unwrap();
    std::fs::write(
        log.join("Cargo.toml"),
        "[package]\nname = \"log\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
}
fn shipped_asset_in(folder: &std::path::Path, repo_relative: &str) -> Option<String> {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(repo_relative);
    let expected = std::fs::read(source).ok()?;
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_file())
        .find(|entry| std::fs::read(entry.path()).is_ok_and(|bytes| bytes == expected))
        .map(|entry| entry.file_name().into_string().expect("notice file name"))
}

/// Finds the exact repository notice in the folder shipped to users.
#[allow(dead_code)] // Only the platform bundle layout tests use this helper.
pub fn vscode_notice_in(folder: &std::path::Path) -> Option<String> {
    shipped_asset_in(folder, "../../crates/yard_ui/assets/themes/vscode/NOTICE")
}

/// Finds the exact repository fonts NOTICE (carrying the Lilex entry) in the folder shipped to users.
#[allow(dead_code)] // Only the platform bundle layout tests use this helper.
pub fn fonts_notice_in(folder: &std::path::Path) -> Option<String> {
    let name = shipped_asset_in(folder, "../../crates/yard_ui/assets/fonts/NOTICE")?;
    let text = std::fs::read_to_string(folder.join(&name)).ok()?;
    text.contains("Lilex").then_some(name)
}

/// Finds the exact repository Lilex OFL licence in the folder shipped to users.
#[allow(dead_code)] // Only the platform bundle layout tests use this helper.
pub fn lilex_ofl_in(folder: &std::path::Path) -> Option<String> {
    shipped_asset_in(folder, "../../crates/yard_ui/assets/fonts/lilex/OFL.txt")
}

/// Finds `Lucide-NOTICE` in the folder shipped to users, byte-identical to
/// `crates/yard_ui/assets/lucide/NOTICE`.
#[allow(dead_code)] // Only the platform bundle layout tests use this helper.
pub fn lucide_notice_in(folder: &std::path::Path) -> Option<String> {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/yard_ui/assets/lucide/NOTICE");
    let expected = std::fs::read(source).ok()?;
    let bytes = std::fs::read(folder.join("Lucide-NOTICE")).ok()?;
    (bytes == expected).then(|| "Lucide-NOTICE".to_owned())
}
