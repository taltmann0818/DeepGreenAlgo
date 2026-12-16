//! Exercise the shipped CLI against a separate, credential-free process.
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Session {
    root: PathBuf,
    child: Option<Child>,
}
impl Session {
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run(root: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_DeepGreen"));
    cmd.env_clear();
    for k in [
        "SystemRoot",
        "PATH",
        "TMP",
        "TEMP",
        "TMPDIR",
        "HOME",
        "LOCALAPPDATA",
    ] {
        if let Some(value) = std::env::var_os(k) {
            cmd.env(k, value);
        }
    }
    cmd.current_dir(root)
        .args(["--no-env", mode, "--data"])
        .arg(root)
        .stdin(Stdio::null());
    cmd
}

#[test]
fn passive_commands_never_start_a_scheduler_and_observe_a_separate_process() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("dg health {} {nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut session = Session {
        root: root.clone(),
        child: None,
    };
    let missing = run(&root, "--paper-health").output().unwrap();
    assert!(!missing.status.success());
    assert!(!root.join("deepgreen.sqlite3").exists());
    session.child = Some(
        run(&root, "--headless")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    loop {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "scheduler did not start"
        );
        let result = run(&root, "--paper-health").output().unwrap();
        if let Ok(status) = serde_json::from_slice::<serde_json::Value>(&result.stdout) {
            if status["scheduler_at"].as_i64().is_some() {
                assert_eq!(status["issues"], serde_json::json!(["sync_off"]));
                assert_eq!(status["scheduled_orders_armed"], false);
                assert!(!result.status.success());
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    session.stop();
    let result = run(&root, "--screen-report").output().unwrap();
    assert!(result.status.success());
    let report = serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap();
    assert_eq!(report["by_feed"], serde_json::json!({}));
    assert_eq!(report["local_paper_fills"], 0);
    let disk = rusqlite::Connection::open(root.join("deepgreen.sqlite3")).unwrap();
    disk.execute("UPDATE kv SET v='1' WHERE k='last_scan'", [])
        .unwrap();
    let result = run(&root, "--paper-health").output().unwrap();
    let status = serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap();
    assert_eq!(status["scheduler_at"], 1);
    assert!(status["issues"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!("scheduler_stale")));
    assert!(!result.status.success());
}
