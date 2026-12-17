//! One local operator, one process, one writable paper ledger.
mod collection;
mod desktop;
mod execution;
mod models;
mod research;
mod runtime;
#[cfg(test)]
mod tests;

use collection::{archive, archive_schema, credit, ingest, market, sources, universe};
use execution::{alpaca, equity, evidence, health, notifications, risk, screen};
use models::{chronos, forecast, kronos, safetensors, tft};
use research::{alpha, backtest, baselines, calendar, engine, pricing, signals};
use runtime::{azure, environment, mcp, ops, store};
use engine::*;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::*;
pub(crate) const DEMO_START: i64 = 1797261300;
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
const CREDIT_COLLECTOR: usize = 3;
#[derive(Clone, Copy)]
enum CollectionJob {
    Credit,
    Stocks,
    Options,
    Backup { automatic: bool },
}
pub struct App {
    db: Mutex<Store>,
    demo: bool,
    root: PathBuf,
    started_at: i64,
    collectors: [AtomicBool; 4],
    sec_busy: AtomicBool,
    paper_busy: AtomicBool,
    llm_busy: AtomicBool,
    agent_activity: Mutex<Value>,
    signal_busy: AtomicBool,
    azure_busy: AtomicBool,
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
        Ok(Self::with_store(root,demo,db))
    }
    fn with_store(root: PathBuf, demo: bool, db: Store) -> Self {
        Self {
            db: Mutex::new(db),
            demo,
            root,
            started_at: now(),
            collectors: Default::default(),
            sec_busy: AtomicBool::new(false),
            paper_busy: AtomicBool::new(false),
            llm_busy: AtomicBool::new(false),
            agent_activity: Mutex::new(json!({})),
            signal_busy: AtomicBool::new(false),
            azure_busy: AtomicBool::new(false),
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
        }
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
    fn push_agent_step_entry(latest: &mut Value, ts: i64, phase: &str, detail: &str) {
        if !latest["steps"].is_array() {
            latest["steps"] = json!([]);
        }
        if let Some(arr) = latest["steps"].as_array_mut() {
            let duplicate = arr.last().is_some_and(|last| {
                last["phase"].as_str() == Some(phase) && last["detail"].as_str() == Some(detail)
            });
            if !duplicate {
                arr.push(json!({"at": ts, "phase": phase, "detail": detail}));
                if arr.len() > 40 {
                    let extra = arr.len() - 40;
                    arr.drain(0..extra);
                }
            }
        }
    }
    pub fn begin_agent(
        &self,
        job: &str,
        trigger: &str,
        model: &str,
        detail: &str,
        note_chars: usize,
    ) {
        let ts = now();
        let total = match job {
            "probe" => 2,
            "daily" | "research" => 5,
            "backtest" => 6,
            _ => 4,
        };
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            activity["latest"] = json!({
                "active": true,
                "trigger": trigger,
                "kind": job,
                "model": model,
                "model_digest": Value::Null,
                "phase": "starting",
                "step": 0,
                "total": total,
                "detail": clean,
                "started": ts,
                "updated_at": ts,
                "finished": Value::Null,
                "ok": Value::Null,
                "error": Value::Null,
                "note_chars": note_chars,
                "context_summary": "",
                "tools_used": [],
                "inference": {
                    "calls": 0,
                    "prompt_chars": 0,
                    "response_chars": 0,
                    "prompt_tokens": 0,
                    "output_tokens": 0,
                    "load_ms": 0,
                    "eval_ms": 0,
                    "wall_ms": 0,
                },
                "steps": [{"at": ts, "phase": "starting", "detail": clean}],
            });
        }
    }
    pub fn ensure_agent_started(&self, job: &str, trigger: &str, model: &str, note_chars: usize) {
        let already_active = self
            .agent_activity
            .lock()
            .ok()
            .is_some_and(|a| a["latest"]["active"].as_bool() == Some(true));
        if !already_active {
            self.begin_agent(job, trigger, model, &format!("Starting {job}"), note_chars);
        } else if let Ok(mut activity) = self.agent_activity.lock() {
            if activity["latest"]["model"].as_str().unwrap_or("").is_empty() {
                activity["latest"]["model"] = json!(model);
            }
        }
    }
    pub fn agent_progress(&self, phase: &str, step: usize, total: usize, detail: &str) {
        let ts = now();
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            latest["active"] = json!(true);
            latest["phase"] = json!(phase);
            latest["step"] = json!(step);
            latest["total"] = json!(total);
            latest["detail"] = json!(clean);
            latest["updated_at"] = json!(ts);
            Self::push_agent_step_entry(latest, ts, phase, &clean);
        }
    }
    pub fn agent_substep(&self, phase: &str, detail: &str) {
        let ts = now();
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            let step = latest["step"].as_u64().unwrap_or(0) as usize + 1;
            let total = (latest["total"].as_u64().unwrap_or(0) as usize + 1).max(step);
            latest["active"] = json!(true);
            latest["phase"] = json!(phase);
            latest["step"] = json!(step);
            latest["total"] = json!(total);
            latest["detail"] = json!(clean);
            latest["updated_at"] = json!(ts);
            Self::push_agent_step_entry(latest, ts, phase, &clean);
        }
    }
    pub fn agent_step_next(&self, phase: &str, detail: &str) {
        let ts = now();
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            let total = latest["total"].as_u64().unwrap_or(1) as usize;
            let step = (latest["step"].as_u64().unwrap_or(0) as usize + 1).min(total.max(1));
            latest["active"] = json!(true);
            latest["phase"] = json!(phase);
            latest["step"] = json!(step);
            latest["total"] = json!(total.max(step));
            latest["detail"] = json!(clean);
            latest["updated_at"] = json!(ts);
            Self::push_agent_step_entry(latest, ts, phase, &clean);
        }
    }
    pub fn agent_log_step(&self, phase: &str, detail: &str) {
        let ts = now();
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            latest["phase"] = json!(phase);
            latest["detail"] = json!(clean);
            latest["updated_at"] = json!(ts);
            Self::push_agent_step_entry(latest, ts, phase, &clean);
        }
    }
    pub fn agent_set_context(&self, digest: Option<&str>, context_summary: Option<&str>) {
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            if let Some(d) = digest {
                latest["model_digest"] = json!(d);
            }
            if let Some(ctx) = context_summary {
                latest["context_summary"] = json!(environment::redact_secrets(ctx));
            }
        }
    }
    pub fn agent_record_tool(&self, tool: &str) {
        if tool.is_empty() {
            return;
        }
        if let Ok(mut activity) = self.agent_activity.lock() {
            let latest = &mut activity["latest"];
            if !latest["tools_used"].is_array() {
                latest["tools_used"] = json!([]);
            }
            if let Some(arr) = latest["tools_used"].as_array_mut() {
                if !arr.iter().any(|x| x.as_str() == Some(tool)) {
                    arr.push(json!(tool));
                }
            }
        }
    }
    pub fn agent_record_inference(
        &self,
        prompt_chars: usize,
        response_chars: usize,
        prompt_tokens: Option<u64>,
        output_tokens: Option<u64>,
        load_ms: Option<u64>,
        eval_ms: Option<u64>,
        wall_ms: u64,
    ) {
        if let Ok(mut activity) = self.agent_activity.lock() {
            let inf = &mut activity["latest"]["inference"];
            if !inf.is_object() {
                *inf = json!({
                    "calls": 0,
                    "prompt_chars": 0,
                    "response_chars": 0,
                    "prompt_tokens": 0,
                    "output_tokens": 0,
                    "load_ms": 0,
                    "eval_ms": 0,
                    "wall_ms": 0,
                });
            }
            let add_u64 = |obj: &mut Value, key: &str, delta: u64| {
                let prev = obj[key].as_u64().unwrap_or(0);
                obj[key] = json!(prev.saturating_add(delta));
            };
            add_u64(inf, "calls", 1);
            add_u64(inf, "prompt_chars", prompt_chars as u64);
            add_u64(inf, "response_chars", response_chars as u64);
            if let Some(pt) = prompt_tokens {
                add_u64(inf, "prompt_tokens", pt);
            }
            if let Some(ot) = output_tokens {
                add_u64(inf, "output_tokens", ot);
            }
            if let Some(lm) = load_ms {
                add_u64(inf, "load_ms", lm);
            }
            if let Some(em) = eval_ms {
                add_u64(inf, "eval_ms", em);
            }
            add_u64(inf, "wall_ms", wall_ms);
        }
    }
    pub fn finish_agent(&self, trigger: &str, ok: bool, detail: &str) {
        let ts = now();
        let clean = environment::redact_secrets(detail);
        if let Ok(mut activity) = self.agent_activity.lock() {
            let phase = if ok { "done" } else { "error" };
            {
                let latest = &mut activity["latest"];
                latest["active"] = json!(false);
                latest["ok"] = json!(ok);
                latest["finished"] = json!(ts);
                latest["updated_at"] = json!(ts);
                latest["phase"] = json!(phase);
                latest["detail"] = json!(clean);
                latest["error"] = if ok { Value::Null } else { json!(clean) };
                if ok {
                    let total = latest["total"].as_u64().unwrap_or(1).max(1);
                    latest["step"] = json!(total);
                    latest["total"] = json!(total);
                }
                Self::push_agent_step_entry(latest, ts, phase, &clean);
            }
            if trigger != "Manual" {
                activity["automatic"] = activity["latest"].clone();
            }
        }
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
            CollectionJob::Credit => (CREDIT_COLLECTOR, "Credit markets"),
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
                CollectionJob::Credit => credit::collect(&app),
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
            azure::trigger_if_active(&app);
        });
        Ok(())
    }
    fn start(self: &Arc<Self>, job: &str, note: String) -> R<()> {
        self.start_from(job, note, "Manual")
    }
    fn start_from(self: &Arc<Self>, job: &str, note: String, trigger: &'static str) -> R<()> {
        if !matches!(
            job,
            "research" | "daily" | "backtest" | "sec" | "probe" | "signals"
        ) {
            return Err("Unknown job".into());
        }
        let sec = job == "sec";
        let sig = job == "signals";
        if !sec
            && !sig
            && (note.chars().count() > 3500 || environment::contains_secret(&note))
        {
            return Err("Use up to 3,500 characters of public notes without credentials".into());
        }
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
        if !sec && !sig {
            let model = self
                .db()
                .ok()
                .and_then(|d| d.config().ok())
                .map(|c| c.model)
                .unwrap_or_else(|| "Ollama".into());
            let initial_detail = match job {
                "probe" => format!("Checking local Ollama model ({model})"),
                "research" => "Starting weekend research review".into(),
                "backtest" => "Starting backtest audit".into(),
                _ => "Starting daily brief".into(),
            };
            self.begin_agent(job, trigger, &model, &initial_detail, note.chars().count());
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
                let res = ops::run_signals(&app, None, &note);
                if res.is_ok() {
                    if let Ok(cfg) = app_clone_config(&app) {
                        if cfg.autopilot {
                            if cfg.agent && !app.llm_busy.load(Ordering::Acquire) {
                                let _ = app.start_from("daily", String::new(), "After signals");
                            }
                            if cfg.alpaca
                                && alpaca::enabled()
                                && !app.demo
                                && !app.paper_busy.load(Ordering::Acquire)
                            {
                                let _ = alpaca::start(
                                    &app,
                                    if cfg.scheduled_long_orders && alpaca::automation_enabled() {
                                        "scheduled"
                                    } else {
                                        "sync"
                                    },
                                    None,
                                );
                                app.append_progress_step(
                                    "alpaca",
                                    if cfg.scheduled_long_orders && alpaca::automation_enabled() {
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
                    app.agent_progress(
                        "model",
                        1,
                        2,
                        &format!("Querying local Ollama tags for {model}"),
                    );
                    let digest = ops::model_ready(&model)?;
                    let short: String = digest.chars().take(12).collect();
                    app.agent_set_context(Some(&short), Some("Local Ollama /api/tags verified"));
                    app.agent_log_step("model", &format!("Model {model} verified (digest {short})"));
                    Ok(format!("{model} available locally"))
                })()
            } else {
                app.append_progress_step("agent", &format!("Running local agent ({job})"));
                let r = ops::brief(&app, &job, &note, trigger);
                match &r {
                    Ok(m) => app.append_progress_step("agent", m),
                    Err(e) => app.append_progress_step("agent", e),
                }
                r
            };
            if !sec && !sig {
                let detail = result.as_ref().map_or_else(String::as_str, String::as_str);
                app.finish_agent(trigger, result.is_ok(), detail);
            }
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
            azure::trigger_if_active(&app);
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
    if environment::get(environment::CREDIT) == Some("1") {
        app.collect(CollectionJob::Credit, 6 * 3600, t)?;
    }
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
            if cfg.scheduled_long_orders && alpaca::automation_enabled() {
                "scheduled"
            } else {
                "sync"
            },
            None,
        );
    }
    if let Some(kind) = ops::schedule(t) {
        let key = format!("{kind}-{}", day(t));
        if kind == "research" && !get(&app.db()?.conn, &key, false)? {
            ops::save_report(app, t)?;
            put(&app.db()?.conn, &key, &true)?;
        }
        let k = format!("auto-{key}");
        // A due refresh and a daily review often coincide on startup. Retry the
        // review on the next pass after collection, including partial failures.
        if cfg.agent && !get(&app.db()?.conn, &k, false)?
            && !app.collectors[CREDIT_COLLECTOR].load(Ordering::Acquire)
            && !app.llm_busy.load(Ordering::Acquire)
        {
            app.start_from(kind, String::new(), "Scheduled")?;
            put(&app.db()?.conn, &k, &true)?;
        }
    }
    if cfg.azure_telemetry
        && environment::azure_enabled()
        && !app.demo
        && !app.azure_busy.load(Ordering::Acquire)
    {
        let busy_now = app.signal_busy.load(Ordering::Acquire)
            || app.sec_busy.load(Ordering::Acquire)
            || app.paper_busy.load(Ordering::Acquire)
            || app.llm_busy.load(Ordering::Acquire);
        let interval = if busy_now { 10 } else { azure::SYNC_INTERVAL_SECS };
        let last_az = get(&app.db()?.conn, "last_azure_attempt", 0i64)?;
        if t - last_az >= interval {
            put(&app.db()?.conn, "last_azure_attempt", &t)?;
            let _ = azure::start(app, false);
        }
    }
    let db=app.db()?;
    put(&db.conn, "paper_runtime", &json!({
        "sync":cfg.alpaca && alpaca::enabled(),
        "armed":cfg.alpaca && cfg.scheduled_long_orders && alpaca::enabled() && alpaca::automation_enabled()
    }))?;
    put(&db.conn, "last_scan", &t)
}
pub(crate) fn dispatch(app: &Arc<App>, v: &Value) -> R<Value> {
    let key = v["key"].as_str().unwrap_or("");
    let t = app.time()?;
    let action = v["action"].as_str().unwrap_or("");
    let msg = match action {
        "state" => {
            let db = app.db()?;
            let mut view = db.snapshot(t)?;
            if let Some(archived) = v["report_archive"].as_bool() {
                view["report_page"] = db.brief_page(archived, v["offset"].as_i64().unwrap_or(0))?;
            }
            if !app.demo {
                view["sources"] = environment::status();
                view["credit_markets"] = credit::summary(&db.conn, t)?;
                view["credit_collection"] = json!(environment::get(environment::CREDIT) == Some("1"));
            }
            view["paper_keys"] = json!(!app.demo && alpaca::enabled());
            view["automation_enabled"] = json!(!app.demo && alpaca::automation_enabled());
            view["writes"] = json!(!app.demo && alpaca::writes());
            view["paper_busy"] = json!(app.paper_busy.load(Ordering::Acquire));
            view["sec_busy"] = json!(app.sec_busy.load(Ordering::Acquire));
            view["llm_busy"] = json!(app.llm_busy.load(Ordering::Acquire));
            view["agent_activity"] = app.agent_activity.lock().map_err(|_| "Agent status unavailable")?.clone();
            if !app.demo && view["config"]["agent"] == true {
                let attempted = match ops::schedule(t) {
                    Some(kind) => get(&db.conn, &format!("auto-{kind}-{}", day(t)), false)?,
                    None => false,
                };
                view["next_brief"] = json!(ops::next_brief(t, attempted));
            }
            view["signal_busy"] = json!(app.signal_busy.load(Ordering::Acquire));
            view["azure_ready"] = json!(!app.demo && environment::azure_ready());
            view["azure_enabled"] = json!(!app.demo && environment::azure_enabled());
            view["azure_busy"] = json!(app.azure_busy.load(Ordering::Acquire));
            view["automation_progress"] = app.progress_snapshot();
            view["directory"] = if app.demo {
                json!("Isolated sample • memory only")
            } else {
                json!(app.root)
            };
            return Ok(view);
        }
        "move_report" => {
            let id = v["id"].as_i64().filter(|id| *id > 0).ok_or("Missing report ID")?;
            let archived = v["archived"].as_bool().ok_or("Missing archive status")?;
            app.db()?.set_brief_archived(id, archived, t)?
        }
        "archive_reports" => {
            let id = v["through"].as_i64().filter(|id| *id > 0).ok_or("Missing archive cutoff")?;
            app.db()?.archive_briefs_through(id, t)?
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
                "paper_alerts":health::history(&db.conn,false)?,
                "screen_history":load::<Value>(&db.conn,"SELECT body FROM option_screens ORDER BY id")?,
                "journal": db.logs()?,
                "current": stats,
                "weekend": get(&db.conn,"weekend",Value::Null)?,
                "filings": db.filings()?,
                "briefs": load::<Value>(&db.conn,"SELECT v FROM agent_reports ORDER BY id DESC LIMIT 14")?,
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
                azure::trigger_if_active(app);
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
            let cfg = serde_json::from_value(v.get("config").cloned().unwrap_or_else(|| json!({})))
                .map_err(err)?;
            let chk = backtest::verify_chronology(&ds, &cfg, cutoff)?;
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
        "refresh_review" if !app.demo && !key.is_empty() => {
            ops::reviewed_row(&*app.db()?, key, t)?;
            app.start("signals", key.to_string())?;
            "Started a new decision with fresh market data".into()
        }
        "generate_signals" => {
            if let Some(sv) = v.get("study").filter(|x| !x.is_null()) {
                let study: signals::SignalStudyInput =
                    serde_json::from_value(sv.clone()).map_err(err)?;
                ops::run_signals(app, Some(study), "")?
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
        "review" if !app.demo => {
            let msg = archive::review(&mut *app.db()?, &v["review"], t)?;
            azure::trigger_if_active(app);
            msg
        }
        "backup" if !app.demo => {
            app.collect(CollectionJob::Backup { automatic: false }, 60, t)?;
            "Check backup status in SEC filings".into()
        }
        "run_baselines" if !app.demo => {
            let rep = baselines::persist_workspace_baselines(&app.db()?.conn, t)?;
            azure::trigger_if_active(app);
            format!(
                "Baselines evaluated: {} docs · {} legal · {} footnotes · {} earnings",
                rep.documents_scanned,
                rep.litigation_evaluated,
                rep.footnote_evaluated,
                rep.earnings_evaluated
            )
        }
        "verify_row" => {
            let msg = app.db()?.verify_row(key, t)?;
            azure::trigger_if_active(app);
            msg
        }
        "autopilot_start" if !app.demo => {
            let cfg = app.db()?.set_autopilot(true,t)?;
            let _ = app.start("signals", String::new());
            if cfg.edgar {
                let _ = app.start("sec", String::new());
            }
            if cfg.alpaca && alpaca::enabled() && !app.paper_busy.load(Ordering::Acquire) {
                let _ = alpaca::start(
                    app,
                    if cfg.scheduled_long_orders && alpaca::automation_enabled() {
                        "scheduled"
                    } else {
                        "sync"
                    },
                    None,
                );
            }
            azure::trigger_if_active(app);
            if cfg.scheduled_long_orders && alpaca::enabled() && alpaca::automation_enabled() {
                "Full automation active: signals (TFT+Kronos+Chronos+MVO), local agent, and scheduled paper trades running.".into()
            } else {
                "Autopilot is running research and monitoring. Scheduled paper orders need both process switches and explicit permission in Settings.".into()
            }
        }
        "autopilot_stop" if !app.demo => {
            app.db()?.set_autopilot(false,t)?;
            azure::trigger_if_active(app);
            "Signal scheduling and automatic entries and exits stopped. Review outstanding orders in Alpaca.".into()
        }
        "sync" if !app.demo => alpaca::start(app, action, None)?,
        "buy" | "buy_stock" | "sell" if !app.demo => {
            let preview = alpaca::preview(&app.db()?.snapshot(t)?, action, key)?;
            if v["approval"] != json!(preview) { return Err("Review and confirm the current paper order".into()); }
            alpaca::start(app,action,Some(preview))?
        }
        "azure_sync" if !app.demo => azure::start(app, true)?,
        "pause" | "resume" => {
            app.db()?.action_pause(t, action == "pause")?;
            azure::trigger_if_active(app);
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
            azure::trigger_if_active(app);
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
            {
                let mut db = app.db()?;
                archive_schema::save_confirmed(&mut db.conn, &cfg, t, &v["confirmed_risk"])?;
            }
            azure::trigger_if_active(app);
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
            if action == "sec" { "Started SEC check.".into() } else { "Started. Follow progress on Local agent.".into() }
        }
        _ => return Err("Action unavailable in this workspace".into()),
    };
    Ok(json!({"message":msg}))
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
fn run() -> R<()> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    args.retain(|a| !a.starts_with("-psn_"));
    if args.first().is_some_and(|a| a == "--help") {
        println!("DeepGreen --collect-credit | --daily-brief [--data PATH]");
        println!("DeepGreen --paper-check [--data PATH]");
        println!("DeepGreen --paper-health | --watch-paper | --screen-report | --baselines-report [--data PATH]");
        println!("DeepGreen --check-options opra|indicative SYM1,SYM2,...");
        println!("DeepGreen [--env-file PATH | --no-env] [--init-env | --check-env | --headless | --self-test | --mcp] [--data PATH]\nDeepGreen --azure-check | --azure-init-schema | --azure-sync [--data PATH]\nDeepGreen --check-universe UNIVERSE|SYM1,SYM2,...\nDeepGreen --check-collection CIK SYMBOL\nDeepGreen --models-check [MODELS_DIR]\nDeepGreen --generate-signals-example OUTPUT.json\nDeepGreen --generate-signals INPUT.json OUTPUT.json [MODELS_DIR]\nDeepGreen --generate-signals-live SYM1,SYM2,... OUTPUT.json|--summary [--feed opra|indicative]\nDeepGreen --enrich-backtest BACKTEST.json STUDY.json OUTPUT.json\nDeepGreen --price put|call SPOT STRIKE DAYS IV RATE\nDeepGreen --from-tft INPUT.json OUTPUT.json\nDeepGreen --tft-check MODEL_DIR\nDeepGreen --tft-v32-check MODEL_DIR\nDeepGreen --tft-v32-run MODEL_DIR INPUT.json OUTPUT.json\nDeepGreen --generate-signals-v32 INPUT.json OUTPUT.json [MODELS_DIR]\nDeepGreen --generate-signals-v3 INPUT.json OUTPUT.json [MODELS_DIR]\nDeepGreen --tft-v31-check MODEL_DIR\nDeepGreen --tft-v31-run MODEL_DIR INPUT.json OUTPUT.json\nDeepGreen --generate-signals-v31 INPUT.json OUTPUT.json [MODELS_DIR]\nDeepGreen --tft-example OUTPUT.json\nDeepGreen --tft-run MODEL_DIR INPUT.json OUTPUT.json\nDeepGreen --backtest-example OUTPUT.json\nDeepGreen --backtest INPUT.json OUTPUT.json [--cap-cents N] [--starting-cash-cents N] [--controls N] [--delay-secs N] [--spread-mult F] [--research-cost-cents N] [--hold-sessions N] [--max-open-positions N]\nDeepGreen --backtest-verify INPUT.json [--cutoff UNIX_SECS] [--max-open-positions N]\n{}", sources::USAGE);
        return Ok(());
    }
    if health::cli(&args)? || environment::configure(&mut args)? {
        return Ok(());
    }
    if args.first().is_some_and(|a| matches!(a.as_str(), "--collect-credit" | "--daily-brief")) {
        let root = match &args[1..] {
            [] => default_root()?,
            [flag, path] if flag == "--data" && !path.is_empty() && !path.starts_with("--") => PathBuf::from(path),
            _ => return Err(format!("Use {} [--data PATH]", args[0])),
        };
        ops::ensure_dirs(&root)?;
        let app = App::new(root, false)?;
        if args[0] == "--daily-brief" {
            println!("{}", ops::brief(&app, "daily", "", "Manual")?);
            return Ok(());
        }
        let result = credit::collect(&app);
        let summary = credit::summary(&app.db()?.conn, now())?;
        println!("{}", serde_json::to_string_pretty(&summary).map_err(err)?);
        return result.map(|_| ());
    }
    if args.first().is_some_and(|a|a=="--paper-check") {
        let root = match &args[1..] {
            [] => default_root()?,
            [flag, path] if flag == "--data" && !path.is_empty() && !path.starts_with("--") => PathBuf::from(path),
            _ => return Err("Use --paper-check [--data PATH]".into()),
        };
        let report = alpaca::check(&root, &alpaca::Paper)?;
        println!("{}",serde_json::to_string_pretty(&report).map_err(err)?);
        return Ok(());
    }
    if let [flag, feed, syms] = args.as_slice() {
        if flag == "--check-options" {
            return screen::check(feed, syms);
        }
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
    if azure::run_cli(&args)? {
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
        if !bt_rep
            .model_comparison
            .iter()
            .any(|m| m.name == "Gap-only baseline")
        {
            return Err("Baseline comparison check failed".into());
        }
        let fn_chk = baselines::evaluate_footnote_baseline(&baselines::FootnoteBaselineInput {
            issuer_id: "SELF".into(),
            ticker: "SELF".into(),
            form: "10-Q".into(),
            period_end: None,
            usable_at: DEMO_START,
            current_text: "Note 9. Loss Contingencies\nThe Company recorded a litigation accrual of $11 million.".into(),
            prior_comparable_text: Some("Note 9. Loss Contingencies\nThe Company recorded a litigation accrual of $3 million.".into()),
            prior_year_text: None,
            prior_release_hashes: vec![],
            prior_disclosed_amounts_usd: vec![],
            lagged_assets_usd: Some(800_000_000.0),
            mkt_cap_usd: Some(400_000_000.0),
        });
        if fn_chk
            .accrual_change_over_mkt_cap
            .is_none_or(|v| (v - 0.02).abs() > 1e-6)
        {
            return Err("Footnote baseline check failed".into());
        }
        println!("DeepGreen 0.3.0 · TFT configuration, SQLite, ten-instrument sample, February baselines and historical backtest engine passed. No broker access.");
        return Ok(());
    }
    let root = if let Some(i) = args.iter().position(|v| v == "--data") {
        PathBuf::from(args.get(i + 1).ok_or("--data needs a directory")?)
    } else {
        default_root()?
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
    app.event("Startup", "Alpaca Paper · no live route");
    azure::trigger_if_active(&app);
    println!(
        "DeepGreen 0.3.0   |   Local paper workspace\nData: {}",
        root.display()
    );
    notifications::start(app.clone());
    let runner = app.clone();
    thread::spawn(move || {
        let mut next = 0;
        let mut last_error = String::new();
        loop {
            let result = (|| -> R<()> {
                if now() >= next {
                    schedule_pass(&runner)?;
                    let fast_az = runner.signal_busy.load(Ordering::Acquire)
                        || runner.sec_busy.load(Ordering::Acquire)
                        || runner.paper_busy.load(Ordering::Acquire)
                        || runner.llm_busy.load(Ordering::Acquire);
                    next = now() + if fast_az { 10 } else { 30 };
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
    if args.iter().any(|arg| arg == "--headless") {
        println!("Running headlessly. Press Ctrl+C to stop.");
        loop {
            thread::sleep(Duration::from_secs(60));
        }
    }
    desktop::run(app, demo)
}
fn main() {
    if let Err(e) = run() {
        eprintln!("DeepGreen: {e}");
        std::process::exit(1)
    }
}
