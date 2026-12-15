//! One local operator, one process, one writable paper ledger.
mod alpaca;
mod alpha;
mod archive;
mod archive_schema;
mod backtest;
mod calendar;
mod chronos;
mod engine;
mod environment;
mod forecast;
mod ingest;
mod kronos;
mod market;
mod mcp;
mod ops;
mod pricing;
mod safetensors;
mod signals;
mod sources;
mod store;
#[cfg(test)]
mod tests;
mod tft;
mod universe;
use engine::*;
use serde_json::{json, Value};
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::*;
use tiny_http::{Header, Request, Response, Server};
const URL: &str = "127.0.0.1:47631";
const HOME: &str = "http://127.0.0.1:47631";
const DEMO_START: i64 = 1797261300;
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
#[derive(Clone, Copy)]
enum CollectionJob {
    Stocks,
    Options,
    Backup { automatic: bool },
}
pub struct App {
    db: Mutex<Store>,
    demo: bool,
    root: PathBuf,
    collectors: [AtomicBool; 3],
    sec_busy: AtomicBool,
    paper_busy: AtomicBool,
    llm_busy: AtomicBool,
    signal_busy: AtomicBool,
    progress: Mutex<Value>,
}
impl App {
    fn new(root: PathBuf, demo: bool) -> R<Self> {
        let mut db = Store::open(
            &if demo {
                PathBuf::from(":memory:")
            } else {
                root.join("deepgreen.sqlite3")
            },
            demo,
        )?;
        if demo {
            db.save_batch(fixtures(DEMO_START), DEMO_START)?;
        }
        Ok(Self {
            db: Mutex::new(db),
            demo,
            root,
            collectors: Default::default(),
            sec_busy: AtomicBool::new(false),
            paper_busy: AtomicBool::new(false),
            llm_busy: AtomicBool::new(false),
            signal_busy: AtomicBool::new(false),
            progress: Mutex::new(json!({
                "active": false,
                "job": "",
                "phase": "idle",
                "detail": "",
                "step": 0,
                "total": 0,
                "symbol": "",
                "started_at": 0,
                "updated_at": 0,
                "steps": [],
                "error": Value::Null,
            })),
        })
    }
    pub fn begin_progress(&self, job: &str, detail: &str) {
        let ts = now();
        if let Ok(mut p) = self.progress.lock() {
            *p = json!({
                "active": true,
                "job": job,
                "phase": "starting",
                "detail": detail,
                "step": 0,
                "total": 0,
                "symbol": "",
                "started_at": ts,
                "updated_at": ts,
                "steps": [{"at": ts, "phase": "starting", "detail": detail}],
                "error": Value::Null,
            });
        }
    }
    pub fn update_progress(&self, phase: &str, step: usize, total: usize, detail: &str) {
        let ts = now();
        if let Ok(mut p) = self.progress.lock() {
            let prev_phase = p["phase"].as_str().unwrap_or("").to_string();
            let prev_detail = p["detail"].as_str().unwrap_or("").to_string();
            p["active"] = json!(true);
            p["phase"] = json!(phase);
            p["step"] = json!(step);
            p["total"] = json!(total);
            p["symbol"] = json!(detail);
            p["updated_at"] = json!(ts);
            let formatted = if total > 0 && !detail.is_empty() {
                format!("{detail} ({step}/{total})")
            } else if total > 0 {
                format!("{step}/{total}")
            } else {
                detail.to_string()
            };
            p["detail"] = json!(formatted);
            if prev_phase != phase || (total > 0 && step == total && prev_detail != formatted) {
                if let Some(arr) = p["steps"].as_array_mut() {
                    arr.push(json!({"at": ts, "phase": phase, "detail": formatted}));
                    if arr.len() > 40 {
                        let extra = arr.len() - 40;
                        arr.drain(0..extra);
                    }
                }
            }
        }
    }
    pub fn append_progress_step(&self, phase: &str, detail: &str) {
        let ts = now();
        if let Ok(mut p) = self.progress.lock() {
            p["updated_at"] = json!(ts);
            if !p["active"].as_bool().unwrap_or(false) {
                p["phase"] = json!(phase);
                p["detail"] = json!(detail);
            }
            if let Some(arr) = p["steps"].as_array_mut() {
                arr.push(json!({"at": ts, "phase": phase, "detail": detail}));
                if arr.len() > 40 {
                    let extra = arr.len() - 40;
                    arr.drain(0..extra);
                }
            }
        }
    }
    pub fn finish_progress(&self, job: &str, ok: bool, summary: &str) {
        let ts = now();
        if let Ok(mut p) = self.progress.lock() {
            p["active"] = json!(false);
            p["job"] = json!(job);
            p["phase"] = json!(if ok { "done" } else { "error" });
            p["detail"] = json!(summary);
            p["updated_at"] = json!(ts);
            p["error"] = if ok { Value::Null } else { json!(summary) };
            if let Some(arr) = p["steps"].as_array_mut() {
                arr.push(json!({
                    "at": ts,
                    "phase": if ok { "done" } else { "error" },
                    "detail": summary
                }));
                if arr.len() > 40 {
                    let extra = arr.len() - 40;
                    arr.drain(0..extra);
                }
            }
        }
    }
    pub fn progress_snapshot(&self) -> Value {
        self.progress
            .lock()
            .map(|p| p.clone())
            .unwrap_or_else(|_| json!({"active": false, "phase": "idle", "steps": []}))
    }
    fn db(&self) -> R<MutexGuard<'_, Store>> {
        self.db.lock().map_err(|_| {
            "Workspace locked after an internal failure. Restart and review journal.".into()
        })
    }
    fn time(&self) -> R<i64> {
        if self.demo {
            get(&self.db()?.conn, "clock", DEMO_START)
        } else {
            Ok(now())
        }
    }
    fn tick(&self) -> R<()> {
        if !self.demo {
            return Err("Sample clock only".into());
        }
        let t = self.time()? + 60;
        let mut db = self.db()?;
        let data = db.data()?;
        let mut batch = Batch::default();
        for old in current(&data.rows, t).values() {
            let mut r = (**old).clone();
            r.at = t;
            if let Some(q) = &mut r.option {
                q.spot_at = t;
                q.quote_at = t;
                if r.ticker == "ALDR" {
                    let v = [8, 10, 7, 8][((t - DEMO_START) / 60 % 4) as usize];
                    q.bid = v;
                    q.ask = v + 1;
                }
            }
            batch.rows.push(r)
        }
        db.save_batch(batch, t)?;
        put(&db.conn, "clock", &t)
    }
    fn event(&self, kind: &str, msg: &str) {
        let t = self.time().unwrap_or_else(|_| now());
        if let Ok(db) = self.db() {
            let _ = audit(&db.conn, t, kind, msg);
        }
    }
    fn collect(self: &Arc<Self>, job: CollectionJob, interval: i64, t: i64) -> R<()> {
        let (index, name) = match job {
            CollectionJob::Stocks => (0, "Stock quotes"),
            CollectionJob::Options => (1, "Option chains"),
            CollectionJob::Backup { .. } => (2, "Backup"),
        };
        if self.demo || self.collectors[index].load(Ordering::Acquire) {
            return Ok(());
        }
        let key = format!("attempt/{name}");
        if t - get(&self.db()?.conn, &key, 0i64)? < interval {
            return Ok(());
        }
        if self.collectors[index].swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let app = Arc::clone(self);
        thread::spawn(move || {
            let result = app.db().and_then(|db| put(&db.conn, &key, &t));
            let result = result.and_then(|_| match job {
                CollectionJob::Stocks => market::stocks(&app),
                CollectionJob::Options => market::options(&app),
                CollectionJob::Backup { automatic } => archive::backup(&app, automatic),
            });
            if let Ok(db) = app.db() {
                let _ = archive_schema::mark(
                    &db.conn,
                    name,
                    now(),
                    result.as_ref().err().map(String::as_str),
                );
                if index != 0 || result.is_err() {
                    let _ = audit(&db.conn, now(), name, &result.unwrap_or_else(|e| e));
                }
            }
            app.collectors[index].store(false, Ordering::Release);
        });
        Ok(())
    }
    fn start(self: &Arc<Self>, job: &str, note: String) -> R<()> {
        if !matches!(
            job,
            "research" | "daily" | "backtest" | "sec" | "probe" | "signals"
        ) {
            return Err("Unknown job".into());
        }
        let sec = job == "sec";
        let sig = job == "signals";
        let busy = if sec {
            &self.sec_busy
        } else if sig {
            &self.signal_busy
        } else {
            &self.llm_busy
        };
        if busy.swap(true, Ordering::AcqRel) {
            return Err("Job already running".into());
        }
        let job = job.to_string();
        let app = Arc::clone(self);
        thread::spawn(move || {
            let result = if sec {
                let r = ingest::poll(&app);
                match &r {
                    Ok(m) => app.append_progress_step("edgar", m),
                    Err(e) => app.append_progress_step("edgar", e),
                }
                r
            } else if sig {
                let res = ops::run_signals(&app, None);
                if res.is_ok() {
                    if let Ok(cfg) = app_clone_config(&app) {
                        if cfg.autopilot {
                            if cfg.agent && !app.llm_busy.load(Ordering::Acquire) {
                                let _ = app.start("daily", String::new());
                            }
                            if cfg.alpaca
                                && alpaca::enabled()
                                && !app.demo
                                && !app.paper_busy.load(Ordering::Acquire)
                            {
                                let _ = alpaca::start(
                                    &app,
                                    if cfg.automation && alpaca::automation_enabled() {
                                        "scheduled"
                                    } else {
                                        "sync"
                                    },
                                    "",
                                );
                                app.append_progress_step(
                                    "alpaca",
                                    if cfg.automation && alpaca::automation_enabled() {
                                        "Triggered scheduled paper evaluation"
                                    } else {
                                        "Synced Alpaca paper account"
                                    },
                                );
                            }
                        }
                    }
                }
                res
            } else if job == "probe" {
                (|| -> R<String> {
                    let model = app_clone_config(&app)?.model;
                    ops::model_ready(&model)?;
                    Ok(format!("{model} available locally"))
                })()
            } else {
                app.append_progress_step("agent", &format!("Running local agent ({job})"));
                let r = ops::brief(&app, &job, &note);
                match &r {
                    Ok(m) => app.append_progress_step("agent", m),
                    Err(e) => app.append_progress_step("agent", e),
                }
                r
            };
            match result {
                Ok(s) => app.event(&job, &s),
                Err(e) => app.event("Error", &format!("{job} · {e}")),
            }
            (if sec {
                &app.sec_busy
            } else if sig {
                &app.signal_busy
            } else {
                &app.llm_busy
            })
            .store(false, Ordering::Release);
        });
        Ok(())
    }
}
fn app_clone_config(a: &App) -> R<Settings> {
    a.db()?.config()
}
fn schedule_pass(app: &Arc<App>) -> R<()> {
    let t = now();
    let cfg = app.db()?.config()?;
    if cfg.edgar && !app.sec_busy.load(Ordering::Acquire) {
        let last = get(&app.db()?.conn, "last_attempt", 0i64)?;
        if t - last >= if cfg.archive { 600 } else { 1800 } {
            put(&app.db()?.conn, "last_attempt", &t)?;
            app.start("sec", String::new())?;
        }
    }
    if cfg.capture_quotes {
        market::detect_gaps(&app.db()?.conn, t)?;
        if let Some((interval, near)) = market::schedule(t) {
            app.collect(CollectionJob::Stocks, interval, t)?;
            if near {
                app.collect(CollectionJob::Options, 60, t)?
            }
        } else if t - get(&app.db()?.conn, "action_check", 0i64)? >= 3600 {
            app.collect(CollectionJob::Stocks, 900, t)?;
        }
    }
    if cfg.archive && t - get(&app.db()?.conn, "last_backup", 0i64)? >= 86400 {
        app.collect(CollectionJob::Backup { automatic: true }, 1800, t)?;
    }
    if cfg.autopilot && !app.signal_busy.load(Ordering::Acquire) {
        let last_sig = get(&app.db()?.conn, "last_signals_attempt", 0i64)?;
        let interval = cfg.signal_interval_mins.clamp(5, 1440) * 60;
        if t - last_sig >= interval {
            put(&app.db()?.conn, "last_signals_attempt", &t)?;
            let _ = app.start("signals", String::new());
        }
    }
    if cfg.alpaca && alpaca::enabled() && !app.paper_busy.load(Ordering::Acquire) {
        let _ = alpaca::start(
            app,
            if cfg.automation && alpaca::automation_enabled() {
                "scheduled"
            } else {
                "sync"
            },
            "",
        );
    }
    if let Some(kind) = ops::schedule(t) {
        let key = format!("{kind}-{}", day(t));
        if kind == "research" && !get(&app.db()?.conn, &key, false)? {
            ops::save_report(app, t)?;
            put(&app.db()?.conn, &key, &true)?;
        }
        let k = format!("auto-{key}");
        if cfg.agent && !get(&app.db()?.conn, &k, false)? && !app.llm_busy.load(Ordering::Acquire) {
            app.start(kind, String::new())?;
            put(&app.db()?.conn, &k, &true)?;
        }
    }
    put(&app.db()?.conn, "last_scan", &t)
}
fn dispatch(app: &Arc<App>, v: &Value) -> R<Value> {
    let key = v["key"].as_str().unwrap_or("");
    let t = app.time()?;
    let action = v["action"].as_str().unwrap_or("");
    let msg = match action {
        "state" => {
            let db = app.db()?;
            let mut view = db.snapshot(t)?;
            if !app.demo {
                view["sources"] = environment::status();
            }
            view["paper_keys"] = json!(!app.demo && alpaca::enabled());
            view["automation_enabled"] = json!(!app.demo && alpaca::automation_enabled());
            view["writes"] = json!(!app.demo && alpaca::writes());
            view["paper_busy"] = json!(app.paper_busy.load(Ordering::Acquire));
            view["sec_busy"] = json!(app.sec_busy.load(Ordering::Acquire));
            view["llm_busy"] = json!(app.llm_busy.load(Ordering::Acquire));
            view["signal_busy"] = json!(app.signal_busy.load(Ordering::Acquire));
            view["automation_progress"] = app.progress_snapshot();
            view["directory"] = if app.demo {
                json!("Isolated sample • memory only")
            } else {
                json!(app.root)
            };
            return Ok(view);
        }
        "export" => {
            let db = app.db()?;
            let data = db.data()?;
            let stats = research(&data, t);
            let history = load::<Value>(
                &db.conn,
                "SELECT json_object('utc',t,'cash_cents',cash,'equity_cents',equity)
                 FROM equity_history ORDER BY t",
            )?;
            let intents = load::<Value>(
                &db.conn,
                "SELECT json_object('utc',at,'order',json(body),'terminal',terminal)
                 FROM intents ORDER BY at",
            )?;
            return Ok(json!({
                "sample": app.demo,
                "asof": t,
                "data": data,
                "book": db.book()?,
                "paper": get(&db.conn,"paper",Value::Null)?,
                "orders": load::<Value>(&db.conn,"SELECT v FROM orders")?,
                "fills": load::<Value>(&db.conn,"SELECT v FROM fills")?,
                "equity": history,
                "intents": intents,
                "journal": db.logs()?,
                "current": stats,
                "weekend": get(&db.conn,"weekend",Value::Null)?,
                "filings": db.filings()?,
                "briefs": load::<Value>(&db.conn,"SELECT v FROM briefs ORDER BY id DESC LIMIT 14")?,
                "backtest_runs": db.list_backtest_runs(15)?
            }));
        }
        "backtest_run" => {
            let source = v["source"].as_str().unwrap_or("sample");
            let ds = match source {
                "sample" => backtest::BacktestDataset::example(),
                "workspace" => app.db()?.workspace_backtest_dataset(t)?,
                "dataset" => {
                    let bytes = serde_json::to_vec(&v["dataset"]).map_err(err)?;
                    let parsed = backtest::load_dataset_or_batch(&bytes, "Uploaded dataset")?;
                    if !app.demo && v["archive"].as_bool() == Some(true) {
                        app.db()?.archive_backtest_dataset(&parsed)?;
                    }
                    parsed
                }
                _ => return Err("Use source 'sample', 'workspace', or 'dataset'".into()),
            };
            let mut cfg = backtest::BacktestConfig::default();
            if let Some(obj) = v.get("config").and_then(Value::as_object) {
                let mut merged = serde_json::to_value(&cfg).map_err(err)?;
                if let Some(m) = merged.as_object_mut() {
                    for (k, val) in obj {
                        m.insert(k.clone(), val.clone());
                    }
                }
                cfg = serde_json::from_value(merged).map_err(err)?;
            }
            if !app.demo {
                cfg.variants_tried = app.db()?.next_variant_count()?;
            }
            let report = backtest::run_backtest(&ds, &cfg)?;
            if !app.demo {
                app.db()?.save_backtest_run(&report, t)?;
            }
            return Ok(json!({
                "message": format!(
                    "Backtest {} · capped {}c ({} fills) · uncapped {}c ({} fills)",
                    report.id,
                    report.capped_ledger.net_pnl_cents,
                    report.capped_ledger.trade_count,
                    report.uncapped_ledger.net_pnl_cents,
                    report.uncapped_ledger.trade_count
                ),
                "report": report
            }));
        }
        "backtest_verify" => {
            let source = v["source"].as_str().unwrap_or("sample");
            let ds = match source {
                "sample" => backtest::BacktestDataset::example(),
                "workspace" => app.db()?.workspace_backtest_dataset(t)?,
                "dataset" => {
                    let bytes = serde_json::to_vec(&v["dataset"]).map_err(err)?;
                    backtest::load_dataset_or_batch(&bytes, "Uploaded dataset")?
                }
                _ => return Err("Use source 'sample', 'workspace', or 'dataset'".into()),
            };
            let cutoff = v["cutoff"].as_i64();
            let chk = backtest::verify_chronology(&ds, &backtest::BacktestConfig::default(), cutoff)?;
            return Ok(json!({
                "message": if chk.passed {
                    "Chronology prefix-invariance PASSED"
                } else {
                    "Chronology prefix-invariance FAILED"
                },
                "chronology": chk
            }));
        }
        "backtest_get" => {
            let id = v["id"].as_str().ok_or("Missing backtest run id")?;
            let Some(report) = app.db()?.get_backtest_run(id)? else {
                return Err("Backtest run not found".into());
            };
            return Ok(json!({ "report": report }));
        }
        "price_scenario" => {
            let input: pricing::ScenarioInput =
                serde_json::from_value(v["input"].clone()).map_err(err)?;
            let out = pricing::evaluate_scenario(&input)?;
            return Ok(json!({ "message": "Scenario priced", "scenario": out }));
        }
        "mcp_tools" => {
            return Ok(json!({ "tools": mcp::tool_definitions() }));
        }
        "mcp_call" => {
            let name = v["name"].as_str().ok_or("Missing MCP tool name")?;
            let args = v.get("arguments").unwrap_or(&Value::Null);
            let out = mcp::call_tool(app, name, args)?;
            return Ok(json!({ "message": format!("MCP {name} completed"), "result": out }));
        }
        "tick" => {
            app.tick()?;
            "Advanced sample by one minute".into()
        }
        "generate_signals" => {
            if let Some(sv) = v.get("study").filter(|x| !x.is_null()) {
                let study: signals::SignalStudyInput =
                    serde_json::from_value(sv.clone()).map_err(err)?;
                ops::run_signals(app, Some(study))?
            } else {
                app.start("signals", String::new())?;
                "Started end-to-end model & MVO signal generation in background.".into()
            }
        }
        "queue" if !app.demo => {
            return archive::queue(
                &app.db()?.conn,
                v["offset"].as_i64().unwrap_or(0),
                v["all"] == true,
            )
        }
        "document" if !app.demo => return archive::document(&app.db()?.conn, key),
        "review" if !app.demo => archive::review(&mut *app.db()?, &v["review"], t)?,
        "backup" if !app.demo => {
            app.collect(CollectionJob::Backup { automatic: false }, 60, t)?;
            "Check backup status in SEC filings".into()
        }
        "verify_row" => app.db()?.verify_row(key, t)?,
        "autopilot_start" if !app.demo => {
            let mut cfg = app.db()?.config()?;
            cfg.autopilot = true;
            cfg.agent = true;
            if alpaca::enabled() {
                cfg.alpaca = true;
                if alpaca::writes()
                    && alpaca::automation_enabled()
                    && v["auto_trade"].as_bool() != Some(false)
                {
                    cfg.automation = true;
                }
            }
            cfg.auto_verify_events = false;
            if (cfg.follow_watchlist || !cfg.ciks.is_empty() || !cfg.issuer_book.trim().is_empty())
                && (cfg.contact.contains('@') || environment::get(environment::SEC).is_some())
            {
                cfg.edgar = true;
            }
            cfg.validate()?;
            {
                let db = app.db()?;
                put(&db.conn, "config", &cfg)?;
                put(&db.conn, "last_signals_attempt", &t)?;
                audit(
                    &db.conn,
                    t,
                    "Autopilot",
                    &format!(
                        "Full automation started (agent={}, alpaca={}, auto_trade={}, auto_verify={})",
                        cfg.agent, cfg.alpaca, cfg.automation, cfg.auto_verify_events
                    ),
                )?;
            }
            let _ = app.start("signals", String::new());
            if cfg.edgar {
                let _ = app.start("sec", String::new());
            }
            if cfg.alpaca && alpaca::enabled() && !app.paper_busy.load(Ordering::Acquire) {
                let _ = alpaca::start(
                    app,
                    if cfg.automation && alpaca::automation_enabled() {
                        "scheduled"
                    } else {
                        "sync"
                    },
                    "",
                );
            }
            if cfg.automation {
                "Full automation active: signals (TFT+Kronos+Chronos+MVO), local agent, and scheduled paper trades running.".into()
            } else {
                "Autopilot active (research & monitoring): generating signals, running MVO & Ollama agent. Set DG_PAPER_ORDERS=1 and DG_PAPER_AUTOMATION=1 for automatic broker orders.".into()
            }
        }
        "autopilot_stop" if !app.demo => {
            let mut cfg = app.db()?.config()?;
            cfg.autopilot = false;
            cfg.automation = false;
            cfg.validate()?;
            {
                let db = app.db()?;
                put(&db.conn, "config", &cfg)?;
                audit(&db.conn, t, "Autopilot", "Full automation stopped")?;
            }
            "Full automation stopped. Scheduled entries halted.".into()
        }
        "buy" | "sell" | "sync" if !app.demo => alpaca::start(app, action, key)?,
        "pause" | "resume" => {
            app.db()?.action_pause(t, action == "pause")?;
            "Paper entry controls updated".into()
        }
        "import" if !app.demo => {
            let batch_bytes = serde_json::to_vec(&v["batch"]).map_err(err)?;
            if batch_bytes.len() > 4_000_000 {
                return Err("Import batch exceeds 4 MB limit".into());
            }
            let n = app
                .db()?
                .save_batch(serde_json::from_value(v["batch"].clone()).map_err(err)?, t)?;
            format!("Added {n} records")
        }
        "settings" if !app.demo => {
            let mut cfg: Settings = serde_json::from_value(v["config"].clone()).map_err(err)?;
            cfg.ciks.sort();
            cfg.ciks.dedup();
            cfg.watchlist = cfg
                .watchlist
                .into_iter()
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .collect();
            if cfg.watchlist.is_empty() {
                cfg.watchlist.push("UNIVERSE".into());
            }
            cfg.watchlist.sort();
            cfg.watchlist.dedup();
            cfg.validate()?;
            archive_schema::save_settings(&mut app.db()?.conn, &cfg, t)?;
            "Saved local preferences".into()
        }
        "research" | "daily" | "backtest" | "probe" | "sec" => {
            if action == "sec" {
                let last = get(&app.db()?.conn, "last_attempt", 0i64)?;
                if t - last < 60 {
                    return Err("Allow a minute between SEC checks".into());
                }
                put(&app.db()?.conn, "last_attempt", &t)?;
            }
            app.start(action, v["note"].as_str().unwrap_or("").to_owned())?;
            "Started. See the activity log for results.".into()
        }
        _ => return Err("Action unavailable in this workspace".into()),
    };
    Ok(json!({"message":msg}))
}
fn header<'a>(req: &'a Request, k: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(k))
        .map(|h| h.value.as_str())
}
fn respond_bytes(req: Request, status: u16, typ: &str, body: &[u8]) {
    let mut response = Response::from_data(body).with_status_code(status);
    for (k,v) in [("Content-Type",typ),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("Referrer-Policy","no-referrer"),("Content-Security-Policy","default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")]{
 response.add_header(Header::from_bytes(k,v).unwrap());
 }
    let _ = req.respond(response);
}
fn respond(req: Request, status: u16, typ: &str, body: String) {
    let mut response = Response::from_string(body).with_status_code(status);
    for (k,v) in [("Content-Type",typ),("Cache-Control","no-store"),("X-Content-Type-Options","nosniff"),("Referrer-Policy","no-referrer"),("Content-Security-Policy","default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")]{
 response.add_header(Header::from_bytes(k,v).unwrap());
 }
    let _ = req.respond(response);
}
fn serve(mut req: Request, token: &str, normal: &Arc<App>, demo: &Arc<App>) {
    if header(&req, "Host") != Some(URL) || header(&req, "Origin").is_some_and(|o| o != HOME) {
        return respond(req, 403, "text/plain", "Local clients only".into());
    }
    if req.method().as_str() == "GET" {
        match req.url() {
            "/" => {
                return respond(
                    req,
                    200,
                    "text/html; charset=utf-8",
                    include_str!("../ui/index.html").replace("@@TOKEN@@", token),
                )
            }
            "/app.js" => {
                return respond(
                    req,
                    200,
                    "text/javascript; charset=utf-8",
                    include_str!("../ui/app.js").into(),
                )
            }
            "/login_background.svg" => {
                return respond_bytes(
                    req,
                    200,
                    "image/svg+xml",
                    include_bytes!("../ui/login_background.svg"),
                )
            }
            _ => return respond(req, 404, "text/plain", "Unknown path".into()),
        }
    }
    if req.url() != "/api"
        || req.method().as_str() != "POST"
        || header(&req, "X-DeepGreen") != Some(token)
        || header(&req, "Content-Type") != Some("application/json")
    {
        return respond(req, 403, "text/plain", "Reopen dashboard".into());
    }
    let result = (|| -> R<Value> {
        let mut body = String::new();
        req.as_reader()
            .take(16_100_001)
            .read_to_string(&mut body)
            .map_err(err)?;
        if body.len() > 16_100_000 {
            return Err("File too large".into());
        }
        let v: Value = serde_json::from_str(&body).map_err(err)?;
        let app = match v["demo"].as_bool() {
            Some(true) => demo,
            Some(false) => normal,
            None => return Err("Choose a workspace".into()),
        };
        dispatch(app, &v)
    })();
    let reply = match result {
        Ok(v) => v,
        Err(e) => json!({"error":e}),
    };
    respond(req, 200, "application/json", reply.to_string())
}
fn launch() {
    #[cfg(windows)]
    {
        let Some(windows) = std::env::var_os("SystemRoot") else {
            return;
        };
        let mut cmd = std::process::Command::new(PathBuf::from(windows).join("explorer.exe"));
        environment::strip_env(&mut cmd);
        let _ = cmd.arg(HOME).spawn();
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        let mut cmd = std::process::Command::new("/usr/bin/open");
        #[cfg(not(target_os = "macos"))]
        let mut cmd = std::process::Command::new("xdg-open");
        environment::strip_env(&mut cmd);
        // Reap the short-lived browser launcher without blocking the HTTP server.
        thread::spawn(move || {
            if !cmd.arg(HOME).status().is_ok_and(|status| status.success()) {
                eprintln!("Open {HOME} in your browser.");
            }
        });
    }
}
fn default_root() -> R<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("Set HOME or specify --data PATH")?;
        Ok(home.join("Library/Application Support/DeepGreen"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(PathBuf::from(
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("HOME"))
                .ok_or("No user data directory")?,
        )
        .join("DeepGreen"))
    }
}
fn in_app_bundle() -> bool {
    #[cfg(target_os = "macos")]
    if let Ok(exe) = std::env::current_exe() {
        if let (Some(macos), Some(contents)) = (exe.parent(), exe.parent().and_then(|p| p.parent())) {
            if macos.file_name().and_then(|s| s.to_str()) == Some("MacOS")
                && contents.file_name().and_then(|s| s.to_str()) == Some("Contents")
                && contents.parent().and_then(|b| b.extension()).and_then(|s| s.to_str()) == Some("app")
            {
                return true;
            }
        }
    }
    false
}
fn run() -> R<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    args.retain(|a| !a.starts_with("-psn_"));
    if args.first().is_some_and(|a| a == "--help") {
        println!("DeepGreen [--env-file PATH | --no-env] [--init-env | --check-env | --headless | --self-test | --mcp] [--data PATH]\nDeepGreen --check-universe UNIVERSE|SYM1,SYM2,...\nDeepGreen --check-collection CIK SYMBOL\nDeepGreen --models-check [MODELS_DIR]\nDeepGreen --generate-signals-example OUTPUT.json\nDeepGreen --generate-signals INPUT.json OUTPUT.json [MODELS_DIR]\nDeepGreen --generate-signals-live SYM1,SYM2,... OUTPUT.json\nDeepGreen --enrich-backtest BACKTEST.json STUDY.json OUTPUT.json\nDeepGreen --price put|call SPOT STRIKE DAYS IV RATE\nDeepGreen --from-tft INPUT.json OUTPUT.json\nDeepGreen --tft-check MODEL_DIR\nDeepGreen --tft-example OUTPUT.json\nDeepGreen --tft-run MODEL_DIR INPUT.json OUTPUT.json\nDeepGreen --backtest-example OUTPUT.json\nDeepGreen --backtest INPUT.json OUTPUT.json [--cap-cents N] [--controls N] [--delay-secs N] [--spread-mult F] [--research-cost-cents N] [--hold-sessions N]\nDeepGreen --backtest-verify INPUT.json [--cutoff UNIX_SECS]\n{}", sources::USAGE);
        return Ok(());
    }
    if environment::configure(&mut args)? {
        return Ok(());
    }
    if let [flag, list] = args.as_slice() {
        if flag == "--check-universe" {
            return universe::check(list);
        }
    }
    if let [flag, cik, ticker] = args.as_slice() {
        if flag == "--check-collection" {
            if !(1..=10).contains(&cik.len())
                || !cik.bytes().all(|b| b.is_ascii_digit())
                || !symbol(ticker)
                || ticker.contains("..")
            {
                return Err("Use --check-collection CIK SYMBOL".into());
            }
            let filings = ingest::check(&format!("{cik:0>10}"), now())?;
            println!("Massive · {filings} supported filings in the first page of the last 60 days");
            return market::check(ticker);
        }
    }
    if signals::run(&args)? {
        return Ok(());
    }
    if args.first().is_some_and(|x| x == "--mcp") {
        let mut rest = &args[1..];
        let mut custom_root = None;
        while let Some((flag, tail)) = rest.split_first() {
            match flag.as_str() {
                "--data"
                    if tail
                        .first()
                        .is_some_and(|v| !v.is_empty() && !v.starts_with("--")) =>
                {
                    custom_root = Some(PathBuf::from(&tail[0]));
                    rest = &tail[1..];
                }
                _ => return Err("Use DeepGreen --mcp [--data PATH]".into()),
            }
        }
        let root = match custom_root {
            Some(p) => p,
            None => default_root()?,
        };
        ops::ensure_dirs(&root)?;
        let app = Arc::new(App::new(root, false)?);
        return mcp::serve_stdio(&app);
    }
    if args.first().is_some_and(|x| matches!(x.as_str(), "--backtest" | "--backtest-example" | "--backtest-verify")) {
        return backtest::run_cli(&args);
    }
    if args.first().is_some_and(|x| x == "--fetch") {
        return sources::fetch(&args[1..]);
    }
    if args.first().is_some_and(|x| x.starts_with("--tft-")) {
        return tft::run(&args);
    }
    if args.first().is_some_and(|x| x == "--from-tft") {
        return forecast::run(&args);
    }
    if args.first().is_some_and(|x| x == "--price") {
        return pricing::print_scenario(&args);
    }
    // A typo in a config or research command must not launch a scheduled session.
    let mut rest = args.as_slice();
    while let Some((flag, tail)) = rest.split_first() {
        rest = match flag.as_str() {
            "--headless" | "--self-test" => tail,
            "--data"
                if tail
                    .first()
                    .is_some_and(|v| !v.is_empty() && !v.starts_with("--")) =>
            {
                &tail[1..]
            }
            _ => return Err(
                "Unknown or incomplete command. See --help. Put --env-file PATH or --no-env first."
                    .into(),
            ),
        }
    }
    if args.iter().any(|a| a == "--self-test") {
        tft::config()?;
        let a = App::new(PathBuf::new(), true)?;
        let snap = a.db()?.snapshot(DEMO_START)?;
        if snap["rankings"].as_array().is_none_or(|r| r.len() != 10) {
            return Err("Sample failed".into());
        }
        let bt_ds = backtest::BacktestDataset::example();
        let bt_cfg = backtest::BacktestConfig {
            random_controls: 20,
            bootstrap_iters: 20,
            ..Default::default()
        };
        let bt_rep = backtest::run_backtest(&bt_ds, &bt_cfg)?;
        if !bt_rep.chronology.passed {
            return Err("Backtest chronology check failed".into());
        }
        println!("DeepGreen 0.3.0 · TFT configuration, SQLite, ten-instrument sample, and historical backtest engine passed. No broker access.");
        return Ok(());
    }
    let root = if let Some(i) = args.iter().position(|v| v == "--data") {
        PathBuf::from(args.get(i + 1).ok_or("--data needs a directory")?)
    } else {
        default_root()?
    };
    let server = match Server::http(URL) {
        Ok(s) => s,
        Err(e) => {
            if in_app_bundle() && args.is_empty() {
                launch();
                thread::sleep(Duration::from_millis(250));
                return Ok(());
            }
            return Err(format!("Cannot bind {HOME}. Is another instance already running? {e}"));
        }
    };
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::DirBuilderExt;
        // Private on first creation. Preserve permissions of user-provided folders.
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)
            .map_err(err)?;
    }
    ops::ensure_dirs(&root)?;
    let app = Arc::new(App::new(root.clone(), false)?);
    let demo = Arc::new(App::new(root.clone(), true)?);
    let token: String = app
        .db()?
        .conn
        .query_row("SELECT lower(hex(randomblob(32)))", [], |r| r.get(0))
        .map_err(err)?;
    app.event("Startup", "Alpaca Paper · no live route");
    println!("DeepGreen 0.3.0   |   Local paper workspace\n{HOME}\nData: {}\nLeave this console open. Press Ctrl+C to stop.",root.display());
    let runner = app.clone();
    thread::spawn(move || {
        let mut next = 0;
        let mut last_error = String::new();
        loop {
            let result = (|| -> R<()> {
                if now() >= next {
                    schedule_pass(&runner)?;
                    next = now() + 30
                }
                let enabled = runner.db()?.config()?.inbox;
                if enabled {
                    ops::scan(&runner)?
                }
                Ok(())
            })();
            if let Err(e) = result {
                if e != last_error {
                    runner.event("Error", &e);
                    last_error = e;
                }
                thread::sleep(Duration::from_secs(4));
            } else {
                last_error.clear()
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
    if !args.iter().any(|arg| arg == "--headless") {
        launch()
    }
    let shared = Arc::new(server);
    for _ in 0..3 {
        let (srv, key, base, ex) = (shared.clone(), token.clone(), app.clone(), demo.clone());
        thread::spawn(move || {
            for req in srv.incoming_requests() {
                serve(req, &key, &base, &ex)
            }
        });
    }
    for req in shared.incoming_requests() {
        serve(req, &token, &app, &demo)
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("DeepGreen: {e}");
        std::process::exit(1)
    }
}
