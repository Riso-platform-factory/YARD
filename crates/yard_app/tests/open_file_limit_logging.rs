//! Exercise the real diagnostic queue and flush it before reading the file.
#![cfg(all(unix, feature = "test-support"))]

use std::{fs, io, process::Command};

#[test]
fn product_identification_precedes_the_limit_warning() {
    const CHILD_LOGS: &str = "YARD_TEST_LIMIT_LOGS";
    if let Some(logs) = std::env::var_os(CHILD_LOGS) {
        let product = yard_product::Product::new("sample", "1.2.3", "test.sample");
        yard_log::start_with_setup(product, || {
            yard_app::raise_open_file_limit_with(256, 1024, |_| {
                Err(io::ErrorKind::PermissionDenied.into())
            });
        });
        yard_log::open_files(std::path::Path::new(&logs));
        yard_log::exit(0);
    }

    let logs = std::env::temp_dir().join(format!("yard-limit-log-{}", std::process::id()));
    fs::create_dir(&logs).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "product_identification_precedes_the_limit_warning",
            "--nocapture",
        ])
        .env(CHILD_LOGS, &logs)
        .env_remove("SAMPLE_LOG")
        .env_remove("SAMPLE_LIFECYCLE")
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    let log = fs::read_to_string(logs.join("sample.log")).unwrap();
    fs::remove_dir_all(logs).unwrap();
    let mut lines = log.lines();
    let first = lines.next().expect("empty diagnostic log");
    assert!(
        first.contains("sample 1.2.3 (test.sample) starting"),
        "{log}"
    );
    let warnings: Vec<_> = lines
        .filter(|line| line.contains("could not raise the open file limit"))
        .collect();
    assert_eq!(warnings.len(), 1, "{log}");
    assert!(warnings[0].contains("WARN"), "{log}");
}
