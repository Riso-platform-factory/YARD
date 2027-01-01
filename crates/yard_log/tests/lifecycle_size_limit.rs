//! Child-process tests for YARD #173 item 4: `lifecycle.jsonl` is capped at
//! 64 MiB, rotates to `lifecycle.old.jsonl` with a `cut` record starting the
//! new file without splitting or losing records, keeps stderr unchanged, and
//! `open_files` removes any stale `lifecycle.old.jsonl`.
//!
//! Each scenario runs in a child process because `yard_log::start` installs
//! process-wide logging state.

use serde_json::Value;
use std::{
    fs::{self, File},
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const SCENARIO_ENV: &str = "YARD_TEST_LIFECYCLE_SIZE_SCENARIO";
const LOGS_DIR_ENV: &str = "YARD_TEST_LIFECYCLE_SIZE_LOGS_DIR";
const CHILD_TIMEOUT: Duration = Duration::from_secs(60);
const LIMIT_BYTES: u64 = 64 * 1024 * 1024;
const PAYLOAD_BYTES: usize = 1024 * 1024;
const RECORD_COUNT: usize = 66;

fn sample_product() -> yard_product::Product {
    yard_product::Product {
        name: "sample",
        version: "1.0.0",
        identifier: "com.example.sample",
    }
}

fn spawn_child(scenario: &str, logs_dir: &Path, stderr: Stdio) -> Child {
    fs::create_dir_all(logs_dir).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(LOGS_DIR_ENV, logs_dir)
        .env("SAMPLE_LIFECYCLE", "info")
        .env("SAMPLE_LOG", "info")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
        .unwrap()
}

fn wait_for_child(child: &mut Child, scenario: &str) -> ExitStatus {
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            panic!("child scenario {scenario:?} timed out after {CHILD_TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn payload_prefix(index: usize) -> String {
    format!("seq={index:04}:")
}

fn expected_message_len() -> usize {
    payload_prefix(0).len() + PAYLOAD_BYTES
}

#[derive(Default)]
struct FileSummary {
    line_count: usize,
    first_kind: Option<String>,
    last_kind: Option<String>,
    first_record: Option<Value>,
    second_line_bytes: Option<usize>,
    cut_count: usize,
    run_end_count: usize,
    seq_indices: Vec<usize>,
}

fn scan_jsonl_file(path: &Path) -> FileSummary {
    let raw_len = fs::metadata(path).unwrap().len();
    assert!(raw_len > 0, "{} must not be empty", path.display());
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut tail = File::open(path).unwrap();
        tail.seek(SeekFrom::End(-1)).unwrap();
        let mut byte = [0u8; 1];
        tail.read_exact(&mut byte).unwrap();
        assert_eq!(
            byte[0],
            b'\n',
            "{} must end with a newline (whole record)",
            path.display()
        );
    }

    let mut reader = BufReader::new(File::open(path).unwrap());
    let mut line = String::new();
    let mut summary = FileSummary::default();
    let expected_len = expected_message_len();
    loop {
        line.clear();
        let bytes = reader.read_line(&mut line).expect("read jsonl line");
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim_end_matches('\n');
        let value: Value = serde_json::from_str(trimmed).unwrap_or_else(|error| {
            panic!(
                "invalid JSON on line {} of {}: {error}",
                summary.line_count + 1,
                path.display()
            )
        });
        let kind = value["kind"]
            .as_str()
            .unwrap_or_else(|| panic!("missing kind in {}", path.display()))
            .to_owned();
        if summary.line_count == 0 {
            summary.first_kind = Some(kind.clone());
            summary.first_record = Some(value.clone());
        } else if summary.line_count == 1 {
            summary.second_line_bytes = Some(bytes);
        }
        match kind.as_str() {
            "cut" => summary.cut_count += 1,
            "run-end" => summary.run_end_count += 1,
            "line" => {
                if let Some(message) = value["message"].as_str()
                    && let Some(rest) = message.strip_prefix("seq=")
                    && let Some((index_str, _)) = rest.split_once(':')
                {
                    let index: usize = index_str.parse().expect("numeric seq index");
                    assert_eq!(
                        message.len(),
                        expected_len,
                        "record seq={index:04} was truncated or altered in {}",
                        path.display()
                    );
                    summary.seq_indices.push(index);
                }
            }
            _ => {}
        }
        summary.last_kind = Some(kind);
        summary.line_count += 1;
    }
    summary
}

#[test]
fn child_runner() {
    let Ok(scenario) = std::env::var(SCENARIO_ENV) else {
        return;
    };
    let logs_dir = Path::new(&std::env::var_os(LOGS_DIR_ENV).unwrap()).to_path_buf();
    yard_log::start(sample_product());
    yard_log::open_files(&logs_dir);

    match scenario.as_str() {
        "stale_old_removed" => {
            assert!(
                !logs_dir.join("lifecycle.old.jsonl").exists(),
                "open_files must remove stale lifecycle.old.jsonl with trace on"
            );
            assert!(
                logs_dir.join("lifecycle.jsonl").exists(),
                "open_files must create lifecycle.jsonl with trace on"
            );
            yard_log::finish();
        }
        "pass_limit_once" => {
            let filler = "a".repeat(PAYLOAD_BYTES);
            for i in 0..RECORD_COUNT {
                let prefix = payload_prefix(i);
                tracing::info!("{prefix}{filler}");
            }
            let old_path = logs_dir.join("lifecycle.old.jsonl");
            let new_path = logs_dir.join("lifecycle.jsonl");
            // Wait for the background writer to rotate before finish()'s short flush window.
            let deadline = Instant::now() + Duration::from_secs(30);
            while !(old_path.exists() && new_path.exists()) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            yard_log::finish();
        }
        other => panic!("unknown lifecycle size scenario {other:?}"),
    }
}

#[test]
fn open_files_removes_stale_lifecycle_old_when_trace_on() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    fs::create_dir_all(&logs).unwrap();
    let old_path = logs.join("lifecycle.old.jsonl");
    fs::write(&old_path, "{\"kind\":\"run-start\",\"name\":\"stale\"}\n").unwrap();
    assert!(old_path.exists());

    let stderr_path = dir.path().join("child.stderr");
    let mut child = spawn_child(
        "stale_old_removed",
        &logs,
        Stdio::from(File::create(&stderr_path).unwrap()),
    );
    let status = wait_for_child(&mut child, "stale_old_removed");
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(status.success(), "child failed ({status}):\n{stderr}");
    assert!(
        !old_path.exists(),
        "stale lifecycle.old.jsonl must be absent after run"
    );
}

#[test]
fn lifecycle_rotates_at_64_mib_with_cut_record_and_no_split_or_loss() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let mut child = spawn_child("pass_limit_once", &logs, Stdio::piped());
    let stderr = child.stderr.take().unwrap();
    let stderr_reader = thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut seq_count = 0usize;
        let mut saw_run_end = false;
        let mut saw_cut_marker = false;
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line).expect("read child stderr");
            if bytes == 0 {
                break;
            }
            if line.contains("seq=") {
                seq_count += 1;
            }
            if line.ends_with("run-end\n") || line.ends_with("run-end") {
                saw_run_end = true;
            }
            if line.contains("lifecycle.old.jsonl") {
                saw_cut_marker = true;
            }
        }
        (seq_count, saw_run_end, saw_cut_marker)
    });

    let status = wait_for_child(&mut child, "pass_limit_once");
    let (stderr_seq_count, stderr_saw_run_end, stderr_saw_cut_marker) =
        stderr_reader.join().unwrap();
    assert!(status.success(), "child failed ({status})");

    let old_path = logs.join("lifecycle.old.jsonl");
    let new_path = logs.join("lifecycle.jsonl");
    assert!(
        old_path.exists(),
        "lifecycle.old.jsonl must exist after cut"
    );
    assert!(new_path.exists(), "lifecycle.jsonl must exist after cut");

    let old_len = fs::metadata(&old_path).unwrap().len();
    let new_len = fs::metadata(&new_path).unwrap().len();
    assert!(
        old_len <= LIMIT_BYTES,
        "lifecycle.old.jsonl exceeded 64 MiB: {old_len} > {LIMIT_BYTES}"
    );
    assert!(
        new_len <= LIMIT_BYTES,
        "lifecycle.jsonl exceeded 64 MiB: {new_len} > {LIMIT_BYTES}"
    );

    let old = scan_jsonl_file(&old_path);
    let new = scan_jsonl_file(&new_path);

    assert_eq!(old.first_kind.as_deref(), Some("run-start"));
    assert_eq!(old.cut_count, 0, "old file must not contain a cut record");
    assert_eq!(old.run_end_count, 0, "old file must not contain run-end");

    let cut = new
        .first_record
        .as_ref()
        .expect("new file must start with cut record");
    let cut_obj = cut.as_object().expect("cut record must be a JSON object");
    assert_eq!(cut["kind"], "cut", "new file must start with cut: {cut}");
    assert_eq!(
        cut["file"], "lifecycle.old.jsonl",
        "cut record must name lifecycle.old.jsonl: {cut}"
    );
    assert!(
        cut["t"].as_u64().is_some(),
        "cut record must have numeric microsecond timestamp t: {cut}"
    );
    assert_eq!(
        cut_obj.len(),
        3,
        "cut record must only have kind, t, file: {cut}"
    );
    assert_eq!(new.cut_count, 1, "expected exactly one cut record");

    assert_eq!(
        new.last_kind.as_deref(),
        Some("run-end"),
        "new file must end with run-end after finish()"
    );
    assert_eq!(new.run_end_count, 1, "expected exactly one run-end");

    let first_after_cut_bytes =
        new.second_line_bytes
            .expect("new file must contain the record that did not fit") as u64;
    assert!(
        old_len + first_after_cut_bytes > LIMIT_BYTES,
        "rotation happened before the next record would pass 64 MiB: old={old_len}, next={first_after_cut_bytes}, limit={LIMIT_BYTES}"
    );

    let mut all_seq = old.seq_indices;
    all_seq.extend(new.seq_indices);
    let expected_seq: Vec<usize> = (0..RECORD_COUNT).collect();
    assert_eq!(
        all_seq, expected_seq,
        "records must not be split, duplicated, or lost across the cut"
    );

    assert_eq!(
        stderr_seq_count, RECORD_COUNT,
        "stderr must still receive every logged record"
    );
    assert!(stderr_saw_run_end, "stderr must still receive run-end");
    assert!(
        !stderr_saw_cut_marker,
        "stderr output must stay unchanged (no cut marker referencing lifecycle.old.jsonl)"
    );
}
