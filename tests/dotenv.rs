//! Exercise the real binary from a different working directory, without a
//! broker, provider access or the developer's own environment files.
use std::{env, fs, path::PathBuf, process::Command, time::SystemTime};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn init_and_check_are_offline_private_and_portable() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = Temp(env::temp_dir().join(format!("DeepGreen test {} {nonce}", std::process::id())));
    let bin = tmp.0.join("app folder");
    fs::create_dir_all(&bin).unwrap();
    let exe = bin.join(format!("DeepGreen{}", env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_DeepGreen"), &exe).unwrap();
    let cwd = tmp.0.join(".env");
    fs::write(&cwd, "DG_PAPER_ORDERS=1\nDG_PAPER_AUTOMATION=1\n").unwrap();
    let path = bin.join(".env");
    let run = |args: &[&str], success: bool| {
        let mut cmd = Command::new(&exe);
        for (k, _) in env::vars_os() {
            if [
                "DG_",
                "WANDB_",
                "FRED_",
                "COURTLISTENER_",
                "POLYGON_",
                "MASSIVE_",
                "TRADIER_",
                "SEC_",
            ]
            .iter()
            .any(|p| k.to_string_lossy().to_ascii_uppercase().starts_with(p))
            {
                cmd.env_remove(k);
            }
        }
        let out = cmd.current_dir(&tmp.0).args(args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!text.contains("privatetest"));
        assert_eq!(out.status.success(), success, "{args:?} {text}");
        text
    };
    assert!(run(&["--check-env"], true).contains("orders switch  0"));
    run(&["--init-env"], true);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        include_str!("../.env.example")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
    }
    let original="\u{feff}DG_ALPACA_PAPER_KEY=privatetest1\r\nDG_ALPACA_PAPER_SECRET=privatetest2\r\nDG_SEC_USER_AGENT='Name privatetest@example.org'\r\nFRED_API_KEY=privatetest3\r\nDG_AZURE_SQL_SERVER=test.database.windows.net\r\nDG_AZURE_SQL_DATABASE=deepgreen_ops\r\nDG_AZURE_SQL_USER=dg_ops\r\nDG_AZURE_SQL_PASSWORD=privatetest4\r\nDG_AZURE_SQL_ENABLED=1\r\n";
    let original = format!("{original}WANDB_API_KEY=privatetest5\r\n");
    fs::write(&path, &original).unwrap();
    run(&["--init-env"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let status = run(&["--check-env"], true);
    assert!(
        status.contains("Alpaca Paper  set")
            && status.contains("Alpaca market data  set")
            && status.contains("FRED  set")
            && status.contains("Weights & Biases API key  set")
            && status.contains("Azure SQL telemetry  set")
            && status.contains("Azure SQL switch  1")
    );
    assert!(run(&["--no-env", "--check-env"], true).contains("Alpaca Paper  unset"));
    assert!(run(&["--no-env", "--check-env"], true).contains("Azure SQL telemetry  unset"));
    let custom = run(&["--env-file", ".env", "--check-env"], true);
    assert!(custom.contains("orders switch  1") && custom.contains("FRED  unset"));
    run(&["--env-file", "missing.env", "--check-env"], false);
    run(&["--self-test"], true);
    fs::write(&path, "DG_FRED_API_KEY='privatetest").unwrap();
    run(&["--check-env"], false);
    run(&["--no-env", "--self-test"], true);
}
