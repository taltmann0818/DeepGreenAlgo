use crate::{
    backtest::{BacktestDataset, BacktestReport, EventVersion, HistoricalOptionQuote, HistoricalStockQuote},
    engine::*,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn history_days() -> i64 {
    365
}
fn default_on() -> bool {
    true
}
fn default_watchlist() -> Vec<String> {
    vec!["UNIVERSE".to_string()]
}
fn default_signal_interval() -> i64 {
    60
}
fn default_risk_aversion() -> f64 {
    3.0
}
fn default_max_positions() -> usize {
    30
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub model: String,
    pub contact: String,
    #[serde(default)]
    pub ciks: Vec<String>,
    #[serde(default = "default_on")]
    pub follow_watchlist: bool,
    pub edgar: bool,
    pub agent: bool,
    pub inbox: bool,
    pub alpaca: bool,
    #[serde(default = "default_on")]
    pub desktop_alerts: bool,
    #[serde(default)]
    pub risk: crate::risk::Risk,
    pub indicative: bool,
    // Old builds allowed only options. Never extend that consent to stocks.
    #[serde(default, rename = "automation", skip_serializing)]
    pub _legacy_automation: bool,
    #[serde(default)]
    pub scheduled_long_orders: bool,
    #[serde(default)]
    pub local_filing_review: bool,
    #[serde(default)]
    pub alpha_fallback: bool,
    #[serde(default = "default_watchlist")]
    pub watchlist: Vec<String>,
    #[serde(default)]
    pub autopilot: bool,
    #[serde(default)]
    #[serde(skip_serializing)]
    pub auto_verify_events: bool, // read legacy settings only
    #[serde(default)]
    pub archive: bool,
    #[serde(default)]
    pub massive_filings: bool,
    #[serde(default)]
    pub capture_quotes: bool,
    #[serde(default)]
    pub issuer_book: String,
    #[serde(default = "history_days")]
    pub history_days: i64,
    #[serde(default = "default_signal_interval")]
    pub signal_interval_mins: i64,
    #[serde(default = "default_risk_aversion")]
    pub risk_aversion: f64,
    #[serde(default = "default_max_positions")]
    pub max_positions: usize,
    #[serde(default = "default_on")]
    pub azure_telemetry: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            model: String::new(),
            contact: String::new(),
            ciks: Vec::new(),
            follow_watchlist: true,
            edgar: false,
            agent: false,
            inbox: false,
            alpaca: false,
            desktop_alerts: true,
            risk: Default::default(),
            indicative: false,
            _legacy_automation: false,
            scheduled_long_orders: false,
            local_filing_review: false,
            alpha_fallback: false,
            watchlist: default_watchlist(),
            autopilot: false,
            auto_verify_events: false,
            archive: false,
            massive_filings: false,
            capture_quotes: false,
            issuer_book: String::new(),
            history_days: history_days(),
            signal_interval_mins: default_signal_interval(),
            risk_aversion: default_risk_aversion(),
            max_positions: default_max_positions(),
            azure_telemetry: true,
        }
    }
}
impl Settings {
    pub fn initial() -> Self {
        Self {
            model: "qwen3:4b".into(),
            ..Self::default()
        }
    }
    pub fn validate(&self) -> R<()> {
        crate::archive_schema::validate_settings(self)?;
        self.risk.validate()?;
        if self.scheduled_long_orders && !self.alpaca {
            return Err("Turn on Alpaca sync to allow scheduled paper orders".into());
        }
        if self.model.is_empty()
            || self.model.len() > 96
            || self.model.to_lowercase().contains("cloud")
            || !self
                .model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b":_.-/".contains(&c))
        {
            return Err("Choose a local Ollama model tag".into());
        }
        if self.ciks.len() > 1500
            || self
                .ciks
                .iter()
                .any(|s| s.len() != 10 || s == "0000000000" || !s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("Use up to 1,500 ten-digit SEC CIKs".into());
        }
        if self.watchlist.len() > 1500
            || self
                .watchlist
                .iter()
                .any(|s| !(symbol(s) || matches!(s.as_str(), "*" | "UNIVERSE" | "ALL")))
        {
            return Err(
                "Use \"UNIVERSE\" (or \"*\") or up to 1,500 valid uppercase ticker symbols in watchlist"
                    .into(),
            );
        }
        if !(5..=1440).contains(&self.signal_interval_mins) {
            return Err("Signal generation interval must be between 5 and 1440 minutes".into());
        }
        if !self.risk_aversion.is_finite() || !(0.1..=25.0).contains(&self.risk_aversion) {
            return Err("Risk aversion must be between 0.1 and 25.0".into());
        }
        if !(1..=100).contains(&self.max_positions) {
            return Err("Max positions must be between 1 and 100".into());
        }
        if self.contact.len() > 120
            || !self
                .contact
                .bytes()
                .all(|b| b.is_ascii_graphic() || b == b' ')
            || (self.edgar
                && ((!self.contact.contains('@')
                    && crate::environment::get(crate::environment::SEC).is_none())
                    || (!self.follow_watchlist
                        && self.ciks.is_empty()
                        && self.issuer_book.trim().is_empty())))
        {
            return Err(
                "SEC monitoring needs a contact email and either the signal watchlist or a manual issuer".into(),
            );
        }
        Ok(())
    }
}
pub struct Store {
    pub conn: Connection,
    pub demo: bool,
}
pub fn audit(c: &Connection, t: i64, k: &str, s: &str) -> R<()> {
    c.execute(
        "INSERT INTO log(t,kind,detail) VALUES(?1,?2,?3)",
        params![t, k, s],
    )
    .map_err(err)?;
    Ok(())
}
pub fn put(c: &Connection, k: &str, v: &impl Serialize) -> R<()> {
    c.execute(
        "INSERT OR REPLACE INTO kv(k,v) VALUES (?1,?2)",
        params![k, serde_json::to_string(v).map_err(err)?],
    )
    .map_err(err)?;
    Ok(())
}
pub fn get<T: serde::de::DeserializeOwned>(c: &Connection, k: &str, fallback: T) -> R<T> {
    let s: Option<String> = c
        .query_row("SELECT v FROM kv WHERE k=?1", [k], |r| r.get(0))
        .optional()
        .map_err(err)?;
    match s {
        Some(x) => serde_json::from_str(&x).map_err(err),
        None => Ok(fallback),
    }
}
pub fn load<T: serde::de::DeserializeOwned>(c: &Connection, sql: &str) -> R<Vec<T>> {
    let mut q = c.prepare(sql).map_err(err)?;
    let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
    rows.map(|s| serde_json::from_str(&s.map_err(err)?).map_err(err))
        .collect()
}
pub(crate) fn insert(c: &Connection, table: &str, key: &str, v: &impl Serialize) -> R<usize> {
    let s = serde_json::to_string(v).map_err(err)?;
    let old: Option<String> = c
        .query_row(&format!("SELECT v FROM {table} WHERE k=?1"), [key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)?;
    if let Some(prev) = old {
        if s == prev {
            return Ok(0);
        }
        return Err(format!("Conflicting immutable record {key}"));
    }
    c.execute(
        &format!("INSERT INTO {table}(k,v) VALUES(?1,?2)"),
        params![key, s],
    )
    .map_err(err)
}
impl Store {
    pub fn open(file: &Path, demo: bool) -> R<Self> {
        let conn = Connection::open(file).map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_secs(6))
            .map_err(err)?;
        // Connection-local views leave retired reports and journal entries intact on disk.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS kv(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS equity_history(t INTEGER PRIMARY KEY,cash INTEGER NOT NULL,equity INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS orders(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS fills(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS intents(cid TEXT PRIMARY KEY,at INTEGER NOT NULL,body TEXT NOT NULL,terminal INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS obs(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS labels(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS log(id INTEGER PRIMARY KEY,t INTEGER NOT NULL,kind TEXT NOT NULL,detail TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS filings(k TEXT PRIMARY KEY,t INTEGER NOT NULL,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS briefs(id INTEGER PRIMARY KEY,t INTEGER NOT NULL,v TEXT NOT NULL);
 CREATE TEMP VIEW activity_log AS SELECT id,t,kind,detail FROM log
     WHERE kind <> 'experiment' AND NOT (kind='Error' AND detail GLOB 'experiment · *');
 CREATE TEMP VIEW agent_reports AS SELECT id,t,v FROM briefs
     WHERE json_extract(v,'$.kind') IN ('daily','research','backtest');
 CREATE TABLE IF NOT EXISTS archived_briefs(
     brief_id INTEGER PRIMARY KEY REFERENCES briefs(id), archived_at INTEGER NOT NULL
 );
 CREATE TABLE IF NOT EXISTS backtest_runs(id TEXT PRIMARY KEY,created_at INTEGER NOT NULL,name TEXT NOT NULL,config_json TEXT NOT NULL,summary_json TEXT NOT NULL,report_json TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS backtest_trades(run_id TEXT NOT NULL,ledger TEXT NOT NULL,seq INTEGER NOT NULL,detail_json TEXT NOT NULL,PRIMARY KEY(run_id,ledger,seq));
 CREATE TABLE IF NOT EXISTS event_archive(event_id TEXT NOT NULL,revision INTEGER NOT NULL,issuer_id TEXT NOT NULL,usable_at INTEGER NOT NULL,status TEXT NOT NULL,body_json TEXT NOT NULL,PRIMARY KEY(event_id,revision));
 CREATE TABLE IF NOT EXISTS quote_archive(symbol TEXT NOT NULL,kind TEXT NOT NULL,at INTEGER NOT NULL,body_json TEXT NOT NULL,PRIMARY KEY(symbol,kind,at));
 CREATE TABLE IF NOT EXISTS paper_alerts(id INTEGER PRIMARY KEY,at INTEGER NOT NULL,kind TEXT NOT NULL,message TEXT NOT NULL,identity TEXT UNIQUE,delivery TEXT NOT NULL DEFAULT 'queued',attempted INTEGER NOT NULL DEFAULT 0);
 CREATE INDEX IF NOT EXISTS queued_alerts ON paper_alerts(delivery,attempted);
 CREATE TABLE IF NOT EXISTS option_screens(id INTEGER PRIMARY KEY, at INTEGER NOT NULL, body TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS row_approvals(k TEXT PRIMARY KEY,verified_at INTEGER NOT NULL);").map_err(err)?;
        crate::archive_schema::init(&conn)?;
        Ok(Self { conn, demo })
    }
    // Archive changes leave report content and telemetry watermarks intact.
    fn brief_rows(&self, archived: bool, limit: i64, offset: i64) -> R<Vec<Value>> {
        let mut stmt = self.conn.prepare(
            "SELECT b.id,b.v FROM agent_reports b LEFT JOIN archived_briefs a ON a.brief_id=b.id
             WHERE (a.brief_id IS NOT NULL)=?1 ORDER BY b.id DESC LIMIT ?2 OFFSET ?3"
        ).map_err(err)?;
        let rows = stmt.query_map(params![archived,limit,offset], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        }).map_err(err)?;
        rows.map(|row| {
            let (id, body) = row.map_err(err)?;
            let mut report: Value = serde_json::from_str(&body).map_err(err)?;
            report["id"] = json!(id);
            Ok(report)
        }).collect()
    }

    pub fn brief_page(&self, archived: bool, requested: i64) -> R<Value> {
        const PAGE: i64 = 10;
        let (total, newest): (i64, i64) = self.conn.query_row(
            "SELECT count(*),coalesce(max(b.id),0) FROM agent_reports b
             LEFT JOIN archived_briefs a ON a.brief_id=b.id WHERE (a.brief_id IS NOT NULL)=?1",
            [archived], |r| Ok((r.get(0)?,r.get(1)?))
        ).map_err(err)?;
        let offset = requested.max(0).min((total - 1).max(0)) / PAGE * PAGE;
        Ok(json!({"archived":archived,"offset":offset,"requested":requested,"total":total,
            "newest":newest,"limit":PAGE,"rows":self.brief_rows(archived, PAGE, offset)?}))
    }

    pub fn set_brief_archived(&self, id: i64, archived: bool, t: i64) -> R<String> {
        let changed = if archived {
            self.conn.execute(
                "INSERT OR IGNORE INTO archived_briefs SELECT id,?2 FROM agent_reports WHERE id=?1",
                params![id,t])
        } else {
            self.conn.execute(
                "DELETE FROM archived_briefs WHERE brief_id=?1 AND EXISTS
                 (SELECT 1 FROM agent_reports WHERE id=?1)", [id])
        }.map_err(err)?;
        if changed == 0 {
            return Err("Report missing or already moved".into());
        }
        Ok(if archived { "Report archived" } else { "Report restored" }.into())
    }

    pub fn archive_briefs_through(&self, newest: i64, t: i64) -> R<String> {
        // A review completed while the confirmation was visible stays active.
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO archived_briefs SELECT id,?2 FROM agent_reports WHERE id<=?1",
            params![newest,t]
        ).map_err(err)?;
        Ok(format!("Archived {n} reports"))
    }

    pub fn config(&self) -> R<Settings> {
        let mut c: Settings = get(&self.conn, "config", Settings::initial())?;
        c.auto_verify_events = false;
        c.validate()?;
        Ok(c)
    }
    // Update scheduling under the same write lock as risk preferences. A
    // simultaneous settings change must never be overwritten by a stale copy.
    pub fn set_autopilot(&mut self, active: bool, t: i64) -> R<Settings> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut cfg = get(&tx, "config", Settings::initial())?;
        cfg.autopilot = active;
        put(&tx, "paper_basis", &Value::Null)?;
        cfg.auto_verify_events = false;
        if active {
            cfg.agent=true;
            cfg.alpaca |= crate::alpaca::enabled();
            if (cfg.follow_watchlist || !cfg.ciks.is_empty() || !cfg.issuer_book.trim().is_empty())
                && (cfg.contact.contains('@') || crate::environment::get(crate::environment::SEC).is_some())
            {
                cfg.edgar=true;
            }
            put(&tx,"last_signals_attempt",&t)?;
        } else {
            cfg.scheduled_long_orders=false;
        }
        cfg.validate()?;
        put(&tx,"config",&cfg)?;
        audit(&tx,t,"Autopilot",&format!("Signals enabled {active} · paper sync {} · scheduled orders allowed {}",cfg.alpaca,cfg.scheduled_long_orders))?;
        tx.commit().map_err(err)?;
        Ok(cfg)
    }
    pub fn data(&self) -> R<Batch> {
        let rows = load(&self.conn, "SELECT v FROM obs ORDER BY k")?;
        Ok(Batch {
            rows,
            outcomes: load(&self.conn, "SELECT v FROM labels ORDER BY k")?,
        })
    }
    pub fn verify_row(&mut self, key: &str, t: i64) -> R<String> {
        // Reviews are new decisions. Never overlay the approval on its source row.
        let tx = self.conn.transaction().map_err(err)?;
        let frozen: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM measurement WHERE k=?1)",
                [key],
                |r| r.get(0),
            )
            .map_err(err)?;
        if frozen {
            return Err("Use SEC filings to review a frozen collection decision".into());
        }
        let data: String = tx
            .query_row("SELECT v FROM obs WHERE k=?1", [key], |r| r.get(0))
            .map_err(err)?;
        let mut row: Row = serde_json::from_str(&data).map_err(err)?;
        if row.at >= t || row.verified {
            return Err("Review needs an unverified observation and a later decision time".into());
        }
        // Approval cannot rejuvenate a quote, its Greeks or its scenarios.
        row.option = None;
        row.stock = None;
        row.at = t;
        row.verified = true;
        row.validate(t)?;
        insert(&tx, "obs", &row.key(), &row)?;
        crate::archive_schema::save_row_features(&tx, &row, None, "manual-verify/v1")?;
        tx.execute(
            "INSERT INTO row_approvals(k,verified_at) VALUES(?1,?2)",
            params![key, t],
        )
        .map_err(err)?;
        audit(
            &tx,
            t,
            "Review",
            &format!("Verified {key} as {}", row.key()),
        )?;
        tx.commit().map_err(err)?;
        Ok(format!("Verified at new decision {}", row.key()))
    }
    pub fn filings(&self) -> R<Vec<Value>> {
        load(
            &self.conn,
            "SELECT v FROM filings ORDER BY t DESC,k DESC LIMIT 60",
        )
    }
    pub fn save_batch(&mut self, data: Batch, t: i64) -> R<usize> {
        self.save_screened_batch(data, t, None)
    }
    pub fn save_screened_batch(&mut self, data: Batch, t: i64, report: Option<&Value>) -> R<usize> {
        if data.rows.len() + data.outcomes.len() > 15_000
            || data.rows.is_empty() && data.outcomes.is_empty()
        {
            return Err("Import 1 to 15,000 observations or outcomes".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut n = 0;
        for row in data.rows {
            row.validate(t)?;
            if !self.demo && row.option.as_ref().is_some_and(|q| q.feed == "synthetic") {
                return Err("Use the sample workspace for synthetic options".into());
            }
            if report.is_none() {
                crate::archive_schema::save_row_features(&tx, &row, None, "batch-import/v1")?;
            }
            n += insert(&tx, "obs", &row.key(), &row)?;
        }
        for y in data.outcomes {
            let key = id(&y.ticker, y.at);
            let found: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM obs WHERE k=?1)", [&key], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            if !found
                || y.known <= y.at
                || y.known > t
                || !y.excess_bps.is_finite()
                || y.excess_bps.abs() > 1e7
            {
                return Err(format!("Unmatched or invalid realized outcome {key}"));
            }
            n += insert(&tx, "labels", &key, &y)?;
        }
        if let Some(report) = report {
            tx.execute("INSERT INTO option_screens(at,body) VALUES(?1,?2)", params![t,report.to_string()]).map_err(err)?;
            put(&tx, "last_screen", report)?;
            put(&tx, "paper_basis", &report["paper_basis"])?;
        }
        if n > 0 {
            audit(&tx, t, "Import", &format!("Added {n} records"))?;
        }
        tx.commit().map_err(err)?;
        Ok(n)
    }
    pub fn book(&self) -> R<Book> {
        get(&self.conn, "book", Book::default())
    }
    pub fn action_pause(&mut self, t: i64, halt: bool) -> R<()> {
        let tx = self.conn.transaction().map_err(err)?;
        let mut b: Book = get(&tx, "book", Book::default())?;
        b.halted = halt;
        put(&tx, "book", &b)?;
        audit(
            &tx,
            t,
            "Risk",
            if halt {
                "Manual pause"
            } else {
                "Manual pause released. Loss limits remain active."
            },
        )?;
        tx.commit().map_err(err)
    }
    pub fn logs(&self) -> R<Vec<Value>> {
        let mut q = self
            .conn
            .prepare("SELECT t,kind,detail FROM activity_log ORDER BY id DESC LIMIT 60")
            .map_err(err)?;
        let it=q.query_map([],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"detail":r.get::<_,String>(2)?}))).map_err(err)?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }
    pub fn variants_tried(&self) -> R<usize> {
        get(&self.conn, "backtest_variants", 0usize)
    }
    pub fn next_variant_count(&mut self) -> R<usize> {
        let next = self.variants_tried()?.saturating_add(1);
        put(&self.conn, "backtest_variants", &next)?;
        Ok(next)
    }
    pub fn save_backtest_run(&mut self, report: &BacktestReport, t: i64) -> R<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let summary = json!({
            "id": report.id,
            "dataset_name": report.dataset_name,
            "created_at": report.created_at,
            "eval_cutoff": report.eval_cutoff,
            "resolved_decisions": report.resolved_decisions,
            "quarantined_events": report.quarantined_events,
            "capped_net_cents": report.capped_ledger.net_pnl_cents,
            "capped_trades": report.capped_ledger.trade_count,
            "capped_dd_cents": report.capped_ledger.max_drawdown_cents,
            "uncapped_net_cents": report.uncapped_ledger.net_pnl_cents,
            "uncapped_trades": report.uncapped_ledger.trade_count,
            "uncapped_dd_cents": report.uncapped_ledger.max_drawdown_cents,
            "chronology_passed": report.chronology.passed,
            "capped_p_value": report.random_controls.capped_p_value,
            "uncapped_p_value": report.random_controls.uncapped_p_value,
            "combined_capped_net_cents": report.combined_capped_net_cents,
            "combined_uncapped_net_cents": report.combined_uncapped_net_cents,
            "warnings": report.warnings
        });
        tx.execute(
            "INSERT OR REPLACE INTO backtest_runs(id,created_at,name,config_json,summary_json,report_json) VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                report.id,
                report.created_at,
                report.dataset_name,
                serde_json::to_string(&report.config).map_err(err)?,
                summary.to_string(),
                serde_json::to_string(report).map_err(err)?
            ],
        )
        .map_err(err)?;
        tx.execute("DELETE FROM backtest_trades WHERE run_id=?1", [&report.id])
            .map_err(err)?;
        for (ledger, trades) in [
            ("capped", &report.capped_ledger.trades),
            ("uncapped", &report.uncapped_ledger.trades),
        ] {
            for (i, tr) in trades.iter().enumerate() {
                tx.execute(
                    "INSERT INTO backtest_trades(run_id,ledger,seq,detail_json) VALUES(?1,?2,?3,?4)",
                    params![
                        report.id,
                        ledger,
                        i as i64,
                        serde_json::to_string(tr).map_err(err)?
                    ],
                )
                .map_err(err)?;
            }
        }
        audit(
            &tx,
            t,
            "Backtest",
            &format!(
                "{} · capped {}c ({} fills) · uncapped {}c ({} fills) · chronology {}",
                report.id,
                report.capped_ledger.net_pnl_cents,
                report.capped_ledger.trade_count,
                report.uncapped_ledger.net_pnl_cents,
                report.uncapped_ledger.trade_count,
                if report.chronology.passed { "PASS" } else { "FAIL" }
            ),
        )?;
        tx.commit().map_err(err)
    }
    pub fn list_backtest_runs(&self, limit: usize) -> R<Vec<Value>> {
        let mut q = self
            .conn
            .prepare("SELECT summary_json FROM backtest_runs ORDER BY created_at DESC LIMIT ?1")
            .map_err(err)?;
        let rows = q
            .query_map([limit.clamp(1, 100) as i64], |r| r.get::<_, String>(0))
            .map_err(err)?;
        rows.map(|s| serde_json::from_str(&s.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn get_backtest_run(&self, id: &str) -> R<Option<BacktestReport>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT report_json FROM backtest_runs WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        raw.map(|s| serde_json::from_str(&s).map_err(err)).transpose()
    }
    pub fn latest_backtest_summary(&self) -> R<Option<Value>> {
        Ok(self.list_backtest_runs(1)?.into_iter().next())
    }
    pub fn archive_backtest_dataset(&mut self, ds: &BacktestDataset) -> R<usize> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut n = 0usize;
        for ev in &ds.event_versions {
            let usable = ev
                .usable_at
                .unwrap_or(ev.public_at.max(ev.first_seen_at).max(ev.parsed_at).max(ev.validated_at));
            n += tx
                .execute(
                    "INSERT OR IGNORE INTO event_archive(event_id,revision,issuer_id,usable_at,status,body_json) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        ev.event_id,
                        ev.revision,
                        ev.issuer_id,
                        usable,
                        ev.status,
                        serde_json::to_string(ev).map_err(err)?
                    ],
                )
                .map_err(err)?;
            crate::archive_schema::upsert_event_record(&tx, ev)?;
        }
        for m in &ds.issuer_map {
            let sec_id = m.security_id.as_deref().unwrap_or(&m.issuer_id);
            let cik = m.cik.as_deref().unwrap_or(&m.issuer_id);
            let class = m.share_class.as_deref().unwrap_or("common");
            let sector = m.sector.as_deref().unwrap_or("");
            let size = m.size_group.as_deref().unwrap_or("");
            let aliases = m.aliases.as_deref().unwrap_or("");
            let subs = m.subsidiaries.as_deref().unwrap_or("");
            let src = m.mapping_source.as_deref().unwrap_or("dataset_archive");
            tx.execute(
                "INSERT OR IGNORE INTO issuer_map(
                    security_id,issuer_id,cik,class,ticker,sector,size_group,aliases,subsidiaries,
                    effective_from,effective_to,known_at,mapping_source
                ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![
                    sec_id,
                    m.issuer_id,
                    cik,
                    class,
                    m.ticker,
                    sector,
                    size,
                    aliases,
                    subs,
                    m.effective_from,
                    m.effective_to,
                    m.known_at,
                    src,
                ],
            )
            .map_err(err)?;
        }
        for d in &ds.decisions {
            let sec_id = d.issuer_id.as_deref().unwrap_or(&d.ticker);
            let last_ev = d.event_at.unwrap_or(d.at).min(d.at);
            if let Some(sigs) = d.signals {
                let names = ["legal", "earnings", "footnotes", "insiders", "bdc", "forecast"];
                let mut vals = serde_json::Map::new();
                let mut missing = serde_json::Map::new();
                for (idx, name) in names.iter().enumerate() {
                    vals.insert((*name).to_string(), json!(sigs[idx]));
                    missing.insert((*name).to_string(), json!(sigs[idx].is_none()));
                }
                crate::archive_schema::upsert_feature(
                    &tx,
                    sec_id,
                    &d.ticker,
                    d.at,
                    3,
                    "signals",
                    "dataset-archive/v1",
                    last_ev,
                    &Value::Object(vals),
                    &Value::Object(missing),
                )?;
            }
            let last_mkt = d.spot_at.unwrap_or(d.at).min(d.at);
            if d.spot_close.is_some()
                || d.mkt_cap_usd.is_some()
                || d.adv20.is_some()
                || d.realized_vol.is_some()
                || d.sector.is_some()
            {
                crate::archive_schema::upsert_feature(
                    &tx,
                    sec_id,
                    &d.ticker,
                    d.at,
                    3,
                    "market",
                    "dataset-archive/v1",
                    last_mkt,
                    &json!({
                        "spot_close": d.spot_close,
                        "mkt_cap_usd": d.mkt_cap_usd,
                        "adv20": d.adv20,
                        "realized_vol": d.realized_vol,
                        "sector": d.sector,
                    }),
                    &json!({
                        "spot_close": d.spot_close.is_none(),
                        "mkt_cap_usd": d.mkt_cap_usd.is_none(),
                        "adv20": d.adv20.is_none(),
                        "realized_vol": d.realized_vol.is_none(),
                        "sector": d.sector.is_none(),
                    }),
                )?;
            }
            for (model_key, &score) in &d.models {
                crate::archive_schema::upsert_feature(
                    &tx,
                    sec_id,
                    &d.ticker,
                    d.at,
                    3,
                    "forecast",
                    model_key,
                    last_mkt,
                    &json!({"model_key": model_key, "score": score}),
                    &json!({"score": !score.is_finite()}),
                )?;
            }
        }
        for q in &ds.stock_quotes {
            n += tx
                .execute(
                    "INSERT OR IGNORE INTO quote_archive(symbol,kind,at,body_json) VALUES(?1,'stock',?2,?3)",
                    params![q.ticker, q.at, serde_json::to_string(q).map_err(err)?],
                )
                .map_err(err)?;
        }
        for q in &ds.option_quotes {
            n += tx
                .execute(
                    "INSERT OR IGNORE INTO quote_archive(symbol,kind,at,body_json) VALUES(?1,'option',?2,?3)",
                    params![q.symbol, q.at, serde_json::to_string(q).map_err(err)?],
                )
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(n)
    }
    pub fn workspace_backtest_dataset(&self, t: i64) -> R<BacktestDataset> {
        let data = self.data()?;
        let mut ds = BacktestDataset::from_batch("Workspace SQLite Archive", &data);
        ds.event_versions = load::<EventVersion>(
            &self.conn,
            "SELECT body_json FROM event_archive ORDER BY usable_at, revision,event_id",
        )?;
        ds.stock_quotes = load::<HistoricalStockQuote>(
            &self.conn,
            "SELECT body_json FROM quote_archive WHERE kind='stock' ORDER BY at",
        )?;
        ds.option_quotes = load::<HistoricalOptionQuote>(
            &self.conn,
            "SELECT body_json FROM quote_archive WHERE kind='option' ORDER BY at",
        )?;
        crate::archive::extend_replay(&self.conn, &mut ds, t)?;
        if ds.decisions.is_empty() && ds.event_versions.is_empty() {
            return Err(format!(
                "No observations or archived events in workspace at {t}. Import JSON or run the sample backtest."
            ));
        }
        Ok(ds)
    }
    pub fn snapshot(&self, t: i64) -> R<Value> {
        let data = self.data()?;
        let book = self.book()?;
        let config = self.config()?;
        let mut rankings = vec![];
        let changed=get(&self.conn,"optimizer_changed",0i64)?;
        for row in current(&data.rows, t).values() {
            let active = crate::archive::still_active(&self.conn, row, t)?;
            let basis=crate::evidence::basis(&self.conn,&config,row,t)?;
            let scheduled=basis.is_some() && config.risk.block(&book,t).is_none()
                && (option_gate(row,&book,row.at,false,config.indicative,config.risk,true)=="Paper eligible"
                   || crate::equity::stock_gate(row,&book,row.at,config.risk,true).is_ok());
            let eligible=crate::alpaca::eligibility(row,&book,&config,t,self.demo,active,changed);
            let requestable=eligible.option=="Paper eligible";
            let stock_requestable=eligible.stock.is_ok();
            let current_gate=|requestable:bool, status:&str, oldest:i64| -> String {
                if requestable && t-oldest>5 { "Check quote".into() } else {status.into()}
            };
            rankings.push(json!({
                "row":row,"key":row.key(),"score":row.score(),
                "scheduled_candidate":scheduled,"scheduled_basis":basis.as_ref().map(|b|b.label()),
                "gate":current_gate(requestable,eligible.option,row.option.as_ref().map_or(t,|q|q.quote_at.min(q.spot_at))),
                "stock_gate":current_gate(stock_requestable,eligible.stock.map_or_else(|e|e, |_|"Paper eligible"),row.stock.as_ref().map_or(t,|s|s.iex.quote_at)),
                "option_requestable":requestable,"stock_requestable":stock_requestable,
                "stock_ticket":row.stock.as_ref().and_then(|s| s.ticket(&book, config.risk).ok()),
                "review_active":active
            }));
        }
        rankings.sort_by(|a, b| {
            b["score"]
                .as_f64()
                .unwrap()
                .total_cmp(&a["score"].as_f64().unwrap())
        });
        let briefs = self.brief_rows(false, 5, 0)?;
        let prospective_capture = crate::market::cached_capture_report(&self.conn)?;
        let baseline_features: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM features WHERE family LIKE 'baseline_%'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(json!({
            "at":t,
            "demo":self.demo,
            "book":book,
            "budget":config.risk.budget(&book),
            "paper":get(&self.conn,"paper",Value::Null)?,
            "paper_alerts":crate::health::history(&self.conn,true)?,
            "paper_issues":crate::health::active(&self.conn)?,
            "paper_error":get(&self.conn,"paper_error",String::new())?,
            "rankings":rankings,
            "research":research(&data,t),
            "filings":self.filings()?,
            "archive":crate::archive_schema::status(&self.conn)?,
            "prospective_capture":prospective_capture,
            "baseline_features":baseline_features,
            "briefs":briefs,
            "log":self.logs()?,
            "config":config,
            "last_sec":get(&self.conn,"last_sec",0i64)?,
            "last_scan":get(&self.conn,"last_scan",0i64)?,
            "last_signals":get(&self.conn,"last_signals",0i64)?,
            "last_azure_sync":get(&self.conn,"last_azure_sync",0i64)?,
            "azure_sync_error":get(&self.conn,"azure_sync_error",String::new())?,
            "azure_sync_info":get(&self.conn,"azure_sync_info",Value::Null)?,
            "latest_alpha":get(&self.conn,"latest_alpha",Value::Null)?,
            "last_screen":get(&self.conn,"last_screen",Value::Null)?,
            "backtest_runs":self.list_backtest_runs(15)?,
            "variants_tried":self.variants_tried()?
        }))
    }
}
