//! Local desktop delivery only. No network destinations, shell interpolation,
//! or broker credentials. Never hold a database lock while waiting for the OS.
use crate::{
    engine::R,
    environment,
    health::{self, Notice},
    now,
    store::{err, get, put},
    App,
};
use rusqlite::{params, Connection};
use std::{
    collections::BTreeMap,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
fn command(notice: Notice) -> R<Command> {
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.args([
        "-e",
        r#"on run argv
display notification (item 1 of argv) with title "DeepGreen Paper"
end run"#,
        notice.message(),
    ]);
    Ok(cmd)
}

#[cfg(windows)]
fn command(notice: Notice) -> R<Command> {
    use std::os::windows::process::CommandExt;
    let system = std::path::PathBuf::from(
        std::env::var_os("SystemRoot").ok_or("Missing Windows directory")?,
    );
    let mut cmd = Command::new(system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    cmd.creation_flags(0x08000000);
    cmd.env("DG_LOCAL_NOTICE", notice.message());
    cmd.args(["-NoProfile","-NonInteractive","-Command",r#"
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
$n=New-Object System.Windows.Forms.NotifyIcon
try {
    $n.Icon=[System.Drawing.SystemIcons]::Information
    $n.Visible=$true
    $n.ShowBalloonTip(3500,'DeepGreen Paper',$env:DG_LOCAL_NOTICE,[System.Windows.Forms.ToolTipIcon]::Info)
    Start-Sleep -Seconds 4
} finally { $n.Dispose() }
"#]);
    Ok(cmd)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn command(_: Notice) -> R<Command> {
    Err("Desktop alerts require macOS or Windows".into())
}

pub fn send(notice: Notice) -> R<()> {
    let mut cmd = command(notice)?;
    environment::strip_env(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Unable to launch desktop notification")?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) => return Err("Desktop notification failed".into()),
            Ok(None) if started.elapsed() < Duration::from_secs(10) => {
                thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Desktop notification timed out".into());
            }
        }
    }
}

// Combine simultaneous fills of the same kind. Leave new arrivals queued
// while a prior notification is being delivered.
fn pending(c: &Connection, enabled: bool, t: i64) -> R<BTreeMap<Notice, i64>> {
    if !enabled {
        c.execute(
            "UPDATE paper_alerts SET delivery='off' WHERE delivery='queued'",
            [],
        )
        .map_err(err)?;
        if get(c, "paper_delivery_error", false)? {
            put(c, "paper_delivery_error", &false)?;
        }
        return Ok(BTreeMap::new());
    }
    let mut q=c.prepare("SELECT kind,max(id) FROM paper_alerts WHERE delivery='queued' AND attempted<=?1 GROUP BY kind").map_err(err)?;
    let mut pending = BTreeMap::new();
    for row in q
        .query_map([t - 60], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(err)?
    {
        let (kind, id) = row.map_err(err)?;
        pending.insert(serde_json::from_str(&kind).map_err(err)?, id);
    }
    Ok(pending)
}

fn acknowledge(c: &Connection, n: Notice, id: i64, t: i64, success: bool) -> R<()> {
    c.execute("UPDATE paper_alerts SET delivery=?1,attempted=?2 WHERE delivery='queued' AND kind=?3 AND id<=?4",
        params![if success {"sent"} else {"queued"},t,serde_json::to_string(&n).map_err(err)?,id]).map_err(err)?;
    let failed: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM paper_alerts WHERE delivery='queued' AND attempted>0)",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    put(c, "paper_delivery_error", &failed)
}

pub(crate) fn poll(app: &App, t: i64, mut deliver: impl FnMut(Notice) -> R<()>) -> R<()> {
    let batch = {
        let mut db = app.db()?;
        let cfg = db.config()?;
        let tx = db.conn.transaction().map_err(err)?;
        if cfg.alpaca || get(&tx, "book", crate::engine::Book::default())?.busy {
            health::update(&tx, t, app.started_at)?;
        } else if get(&tx, "paper_issues", serde_json::Value::Null)?
            .as_array()
            .is_some_and(|v| !v.is_empty())
        {
            put(&tx, "paper_issues", &Vec::<Notice>::new())?;
        }
        let batch = pending(&tx, cfg.desktop_alerts, t)?;
        tx.commit().map_err(err)?;
        batch
    };
    for (kind, id) in batch {
        let ok = deliver(kind).is_ok();
        acknowledge(&app.db()?.conn, kind, id, t, ok)?;
    }
    Ok(())
}

pub fn start(app: Arc<App>) {
    thread::spawn(move || {
        let mut failed = false;
        loop {
            let result = poll(&app, now(), send);
            if result.is_err() && !failed {
                eprintln!("DeepGreen: cannot read or update the paper alert journal");
            }
            failed = result.is_err();
            thread::sleep(Duration::from_secs(5));
        }
    });
}
