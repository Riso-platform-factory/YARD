//! S10 process test: a broken stderr panics at the refusal before its quiet hook.
#![cfg(unix)]
use std::{
    fs,
    os::{
        fd::OwnedFd,
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Home(std::path::PathBuf);
impl Home {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("yard-refusal-panic-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn refused_copy_panic_cannot_write_the_owners_logs() {
    let home = Home::new();
    let paths = yard_paths::Paths::under(&home.0);
    let _owner = yard_paths::take_profile_lock(&paths).unwrap();
    #[cfg(target_os = "linux")]
    fs::write(paths.data_dir().join("instance"), "force Alone").unwrap();
    fs::create_dir_all(paths.logs_dir()).unwrap();
    let log = paths.logs_dir().join("yard.log");
    fs::write(&log, "OWNER_LOG_SENTINEL\n").unwrap();
    let before = fs::metadata(&log).unwrap().modified().unwrap();
    let (writer, reader) = UnixStream::pair().unwrap();
    drop(reader);
    let stderr: OwnedFd = writer.into();
    let start = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .env("YARD_HOME", &home.0)
        .env("YARD_LIFECYCLE", "trace")
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(
                start.elapsed() >= Duration::from_secs(2),
                "refusal skipped the lock wait"
            );
            // SIGABRT is 6 on Unix; yard_log's panic hook aborts, while an
            // earlier panic before hook installation unwinds with exit 101.
            assert!(
                status.signal() == Some(6) || status.code() == Some(101),
                "closed stderr must panic before refusal installs its exit hook, got {status}"
            );
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("refused process hung");
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "OWNER_LOG_SENTINEL\n",
        "refusal panic wrote into owner's diagnostics"
    );
    assert_eq!(fs::metadata(log).unwrap().modified().unwrap(), before);
    assert_eq!(
        fs::read_dir(paths.logs_dir()).unwrap().count(),
        1,
        "refusal created another log"
    );
}
