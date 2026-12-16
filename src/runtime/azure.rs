//! Read-only-source to remote-telemetry Azure SQL Database publisher.
//! Pushes operational state, live pipeline progress, activity logs, Alpaca Paper
//! execution ledgers, model/MVO signal outputs, collector health counts, agent
//! briefs, and backtest summaries to Azure SQL Database.
//!
//! Strictly EXCLUDES raw collected data: SEC document bytes (`documents`), raw
//! market quote samples (`samples`, `quote_archive`), raw discoveries/filings/
//! downloads payloads, raw OHLCV bars/option chains (`signal_history.inputs`),
//! raw review passages (`reviews`, `event_archive`), and raw `obs`/`labels` rows.

use crate::{
    archive_schema,
    engine::{day, research, R},
    environment, now, ops,
    store::*,
    App,
};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    process::Command,
    sync::{atomic::Ordering, Arc, OnceLock},
    time::Duration,
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel, error::Error as TdsError};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

const SCHEMA_SQL: &str = include_str!("../../sql/azure_ops_schema.sql");
pub const SYNC_INTERVAL_SECS: i64 = 30;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const SYNC_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct AzureConfig {
    pub server: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub password: String,
    pub instance_override: Option<String>,
}

impl AzureConfig {
    pub fn from_env() -> R<Self> {
        let server = environment::get(environment::AZURE_SERVER)
            .ok_or("Missing DG_AZURE_SQL_SERVER")?
            .to_string();
        let database = environment::get(environment::AZURE_DATABASE)
            .ok_or("Missing DG_AZURE_SQL_DATABASE")?
            .to_string();
        let user = environment::get(environment::AZURE_USER)
            .ok_or("Missing DG_AZURE_SQL_USER")?
            .to_string();
        let password = environment::get(environment::AZURE_PASSWORD)
            .ok_or("Missing DG_AZURE_SQL_PASSWORD")?
            .to_string();
        let instance_override = environment::get(environment::AZURE_INSTANCE)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        Ok(Self {
            server,
            port: 1433,
            database,
            user,
            password,
            instance_override,
        })
    }
}

pub fn enabled_for_cfg(cfg: &Settings) -> bool {
    cfg.azure_telemetry && environment::azure_enabled()
}

pub fn host_name() -> &'static str {
    static HOST: OnceLock<String> = OnceLock::new();
    HOST.get_or_init(|| {
        for key in ["COMPUTERNAME", "HOSTNAME", "HOST"] {
            if let Ok(v) = std::env::var(key) {
                let clean = sanitize_ident(&v, 128);
                if !clean.is_empty() {
                    return clean;
                }
            }
        }
        #[cfg(not(windows))]
        {
            let mut cmd = Command::new("/bin/hostname");
            environment::strip_env(&mut cmd);
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    let clean = sanitize_ident(&String::from_utf8_lossy(&out.stdout), 128);
                    if !clean.is_empty() {
                        return clean;
                    }
                }
            }
        }
        "workstation".to_string()
    })
}

pub fn instance_id(root: &std::path::Path, override_name: Option<&str>) -> String {
    if let Some(custom) = override_name.map(str::trim).filter(|s| !s.is_empty()) {
        let clean = sanitize_ident(custom, 64);
        if !clean.is_empty() {
            return clean;
        }
    }
    let material = format!("{}|{}", host_name(), root.display());
    format!("dg-{}", &ops::digest(material.as_bytes())[..24])
}

fn sanitize_ident(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(max_chars)
        .collect()
}

fn trunc(s: &str, max_chars: usize) -> String {
    let clean = environment::redact_secrets(s);
    if clean.chars().count() <= max_chars {
        clean
    } else {
        clean.chars().take(max_chars).collect()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SyncWatermark {
    #[serde(default)]
    pub last_log_id: i64,
    #[serde(default)]
    pub last_brief_id: i64,
    #[serde(default)]
    pub last_equity_t: i64,
    #[serde(default)]
    pub last_equity_sig: String,
    #[serde(default)]
    pub last_signal_as_of: i64,
    #[serde(default)]
    pub last_progress_sig: String,
    #[serde(default)]
    pub last_paper_sig: String,
    #[serde(default)]
    pub last_orders_sig: String,
    #[serde(default)]
    pub last_fills_sig: String,
    #[serde(default)]
    pub last_intents_sig: String,
    #[serde(default)]
    pub last_coverage_sig: String,
    #[serde(default)]
    pub last_missed_sig: String,
    #[serde(default)]
    pub last_backtest_sig: String,
    #[serde(default)]
    pub last_research_sig: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstanceHeartbeat {
    pub instance_id: String,
    pub host_name: String,
    pub os_platform: String,
    pub app_version: String,
    pub started_at_utc: i64,
    pub last_heartbeat_utc: i64,
    pub autopilot_enabled: bool,
    pub agent_enabled: bool,
    pub alpaca_enabled: bool,
    pub indicative_quotes: bool,
    pub paper_automation_enabled: bool,
    pub paper_orders_env_enabled: bool,
    pub paper_automation_env_enabled: bool,
    pub edgar_enabled: bool,
    pub archive_enabled: bool,
    pub massive_filings_enabled: bool,
    pub capture_quotes_enabled: bool,
    pub inbox_enabled: bool,
    pub ollama_model: String,
    pub signal_interval_mins: i32,
    pub risk_aversion: f64,
    pub max_positions: i32,
    pub watchlist_count: i32,
    pub sec_busy: bool,
    pub paper_busy: bool,
    pub llm_busy: bool,
    pub signal_busy: bool,
    pub collectors_busy_mask: i32,
    pub last_sec_utc: i64,
    pub last_scan_utc: i64,
    pub last_signals_utc: i64,
    pub last_backup_utc: i64,
    pub last_capture_utc: i64,
    pub capture_requested: i32,
    pub capture_fresh: i32,
    pub latest_review_utc: Option<i64>,
    pub filings_count: i32,
    pub pending_downloads_count: i32,
    pub retrying_downloads_count: i32,
    pub documents_count: i32,
    pub reviews_count: i32,
    pub panels_count: i32,
    pub measurements_complete: i32,
    pub measurements_gaps: i32,
    pub measurements_waiting: i32,
    pub missed_sessions_count: i32,
    pub mapped_issuers_count: i32,
    pub obs_count: i32,
    pub labels_count: i32,
    pub variants_tried: i32,
    pub universe_selected_count: Option<i32>,
    pub universe_resolved_count: Option<i32>,
    pub universe_missing_count: Option<i32>,
    pub universe_ambiguous_count: Option<i32>,
    pub universe_source: Option<String>,
    pub paper_error: String,
    pub azure_sync_error: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProgressRow {
    pub active: bool,
    pub job: String,
    pub phase: String,
    pub step: i32,
    pub total: i32,
    pub symbol: String,
    pub detail: String,
    pub started_at_utc: i64,
    pub updated_at_utc: i64,
    pub error_text: Option<String>,
    pub steps_json: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogRow {
    pub log_id: i64,
    pub at_utc: i64,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaperAccountRow {
    pub synced_at_utc: i64,
    pub account_binding_hash: String,
    pub account_status: String,
    pub cash_cents: i64,
    pub equity_cents: i64,
    pub buying_power_cents: i64,
    pub last_equity_cents: i64,
    pub high_watermark_cents: i64,
    pub daily_pnl_cents: i64,
    pub book_date: String,
    pub last_trade_utc: i64,
    pub book_busy: bool,
    pub book_halted: bool,
    pub broker_blocked: bool,
    pub trading_blocked: bool,
    pub account_blocked: bool,
    pub options_trading_level: Option<i32>,
    pub options_approved_level: Option<i32>,
    pub market_is_open: bool,
    pub open_orders_count: i32,
    pub positions_count: i32,
    pub unresolved_intents_count: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EquityRow {
    pub at_utc: i64,
    pub cash_cents: i64,
    pub equity_cents: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OrderRow {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub submitted_at_utc: Option<i64>,
    pub symbol: String,
    pub qty: String,
    pub side: String,
    pub status: String,
    pub filled_qty: Option<String>,
    pub filled_avg_price: Option<String>,
    pub filled_at_utc: Option<i64>,
    pub limit_price: Option<String>,
    pub position_intent: Option<String>,
    pub updated_at_utc: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FillRow {
    pub fill_id: String,
    pub order_id: Option<String>,
    pub transaction_at_utc: i64,
    pub symbol: String,
    pub price: String,
    pub qty: String,
    pub side: String,
    pub fill_type: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IntentRow {
    pub cid: String,
    pub at_utc: i64,
    pub symbol: Option<String>,
    pub side: Option<String>,
    pub limit_price: Option<String>,
    pub terminal: bool,
    pub body_json: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PositionRow {
    pub symbol: String,
    pub synced_at_utc: i64,
    pub asset_class: String,
    pub qty: String,
    pub side: String,
    pub avg_entry_price: Option<String>,
    pub market_value: Option<String>,
    pub unrealized_pl: Option<String>,
    pub current_price: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalTargetRow {
    pub ticker: String,
    pub sector: String,
    pub close_px: f64,
    pub tft_r_hat_h: Option<f64>,
    pub tft_sigma_h: Option<f64>,
    pub kronos_r_hat_h: Option<f64>,
    pub kronos_sigma_h: Option<f64>,
    pub chronos_r_hat_h: Option<f64>,
    pub chronos_sigma_h: Option<f64>,
    pub ensemble_r_hat_h: f64,
    pub ensemble_sigma_h: f64,
    pub ir_norm: f64,
    pub mkt_beta: f64,
    pub smb_exposure: f64,
    pub alpha_pure: f64,
    pub sigma_idio_daily: f64,
    pub bl_posterior_mu: f64,
    pub opt_weight: f64,
    pub target_dollars: f64,
    pub target_shares: f64,
    pub option_signal: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalRunPayload {
    pub as_of_utc: i64,
    pub models_used: String,
    pub warnings_count: i32,
    pub warnings_json: String,
    pub assets_scored: i32,
    pub active_positions: i32,
    pub net_exposure: f64,
    pub gross_exposure: f64,
    pub net_beta: f64,
    pub net_smb: f64,
    pub alpha_beta_corr: f64,
    pub expected_annual_return: f64,
    pub annual_volatility: f64,
    pub expected_sharpe: f64,
    pub covariance_method: String,
    pub leftover_cash: f64,
    pub targets: Vec<SignalTargetRow>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoverageRow {
    pub source: String,
    pub attempt_utc: i64,
    pub success_utc: Option<i64>,
    pub error_text: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MissedSessionRow {
    pub session_date: String,
    pub detected_utc: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BriefRow {
    pub brief_id: i64,
    pub at_utc: i64,
    pub kind: String,
    pub model: String,
    pub model_digest: String,
    pub prompt_hash: String,
    pub mcp_tools_json: String,
    pub summary: String,
    pub risk: String,
    pub next_test: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BacktestSummaryRow {
    pub run_id: String,
    pub created_at_utc: i64,
    pub dataset_name: String,
    pub eval_cutoff_utc: i64,
    pub resolved_decisions: i32,
    pub quarantined_events: i32,
    pub capped_net_cents: i64,
    pub capped_trades: i32,
    pub capped_dd_cents: i64,
    pub uncapped_net_cents: i64,
    pub uncapped_trades: i32,
    pub uncapped_dd_cents: i64,
    pub chronology_passed: bool,
    pub capped_p_value: Option<f64>,
    pub uncapped_p_value: Option<f64>,
    pub combined_capped_net_cents: i64,
    pub combined_uncapped_net_cents: i64,
    pub warnings_json: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResearchMetricRow {
    pub family_name: String,
    pub updated_at_utc: i64,
    pub eligible: i32,
    pub n_outcomes: i32,
    pub dates: i32,
    pub ic: Option<f64>,
    pub spread_bps: Option<f64>,
    pub spread_dates: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TelemetryPayload {
    pub heartbeat: InstanceHeartbeat,
    pub progress: Option<ProgressRow>,
    pub logs: Vec<LogRow>,
    pub paper_account: Option<PaperAccountRow>,
    pub positions: Vec<PositionRow>,
    pub positions_synced_at: Option<i64>,
    pub equity_points: Vec<EquityRow>,
    pub orders: Vec<OrderRow>,
    pub fills: Vec<FillRow>,
    pub intents: Vec<IntentRow>,
    pub signal_run: Option<SignalRunPayload>,
    pub coverage: Vec<CoverageRow>,
    pub missed_sessions: Vec<MissedSessionRow>,
    pub briefs: Vec<BriefRow>,
    pub backtests: Vec<BacktestSummaryRow>,
    pub research_metrics: Vec<ResearchMetricRow>,
    pub next_watermark: SyncWatermark,
}

fn parse_rfc3339_utc(v: &Value) -> Option<i64> {
    v.as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp())
}

fn parse_cents(v: &Value) -> i64 {
    v.as_f64()
        .or_else(|| v.as_str()?.parse::<f64>().ok())
        .filter(|x| x.is_finite())
        .map(|x| (x * 100.0).round() as i64)
        .unwrap_or(0)
}

fn sig_of(v: &impl Serialize) -> String {
    serde_json::to_vec(v)
        .map(|b| ops::digest(&b))
        .unwrap_or_default()
}

pub fn collect_payload(app: &App, instance_override: Option<&str>) -> R<TelemetryPayload> {
    if app.demo {
        return Err("Sample workspace telemetry is isolated and never pushed to Azure SQL".into());
    }
    let t = now();
    let inst_id = instance_id(&app.root, instance_override);
    let progress_val = app.progress_snapshot();
    let sec_busy = app.sec_busy.load(Ordering::Acquire);
    let paper_busy = app.paper_busy.load(Ordering::Acquire);
    let llm_busy = app.llm_busy.load(Ordering::Acquire);
    let signal_busy = app.signal_busy.load(Ordering::Acquire);
    let collectors_mask = app
        .collectors
        .iter()
        .enumerate()
        .fold(0i32, |acc, (i, b)| {
            if b.load(Ordering::Acquire) {
                acc | (1 << i)
            } else {
                acc
            }
        });

    let db = app.db()?;
    let conn = &db.conn;
    let cfg = db.config()?;
    let book = db.book()?;
    let watermark: SyncWatermark = get(conn, "azure_watermark", SyncWatermark::default())?;
    let mut next_wm = watermark.clone();

    let archive_status = archive_schema::status(conn)?;
    let last_capture = get(conn, "last_capture", Value::Null)?;
    let last_sec = get(conn, "last_sec", 0i64)?;
    let last_scan = get(conn, "last_scan", 0i64)?;
    let last_signals = get(conn, "last_signals", 0i64)?;
    let last_backup = get(conn, "last_backup", 0i64)?;
    let paper_error = get(conn, "paper_error", String::new())?;
    let prev_azure_err = get(conn, "azure_sync_error", String::new())?;
    let variants_tried = db.variants_tried()? as i32;

    let (obs_count, labels_count, missed_count): (i32, i32, i32) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM obs), (SELECT COUNT(*) FROM labels), (SELECT COUNT(*) FROM missed_sessions)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?;

    let univ = &archive_status["universe"];
    let heartbeat = InstanceHeartbeat {
        instance_id: inst_id,
        host_name: host_name().to_string(),
        os_platform: std::env::consts::OS.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        started_at_utc: app.started_at,
        last_heartbeat_utc: t,
        autopilot_enabled: cfg.autopilot,
        agent_enabled: cfg.agent,
        alpaca_enabled: cfg.alpaca,
        indicative_quotes: cfg.indicative,
        paper_automation_enabled: cfg.scheduled_long_orders,
        paper_orders_env_enabled: crate::alpaca::writes(),
        paper_automation_env_enabled: crate::alpaca::automation_enabled(),
        edgar_enabled: cfg.edgar,
        archive_enabled: cfg.archive,
        massive_filings_enabled: cfg.massive_filings,
        capture_quotes_enabled: cfg.capture_quotes,
        inbox_enabled: cfg.inbox,
        ollama_model: trunc(&cfg.model, 96),
        signal_interval_mins: cfg.signal_interval_mins.clamp(1, 100_000) as i32,
        risk_aversion: cfg.risk_aversion,
        max_positions: cfg.max_positions as i32,
        watchlist_count: cfg.watchlist.len() as i32,
        sec_busy,
        paper_busy,
        llm_busy,
        signal_busy,
        collectors_busy_mask: collectors_mask,
        last_sec_utc: last_sec,
        last_scan_utc: last_scan,
        last_signals_utc: last_signals,
        last_backup_utc: last_backup,
        last_capture_utc: last_capture["at"].as_i64().unwrap_or(0),
        capture_requested: last_capture["requested"].as_i64().unwrap_or(0) as i32,
        capture_fresh: last_capture["fresh"].as_i64().unwrap_or(0) as i32,
        latest_review_utc: archive_status["latest_review"].as_i64(),
        filings_count: archive_status["filings"].as_i64().unwrap_or(0) as i32,
        pending_downloads_count: archive_status["pending"].as_i64().unwrap_or(0) as i32,
        retrying_downloads_count: archive_status["retrying"].as_i64().unwrap_or(0) as i32,
        documents_count: archive_status["documents"].as_i64().unwrap_or(0) as i32,
        reviews_count: archive_status["reviews"].as_i64().unwrap_or(0) as i32,
        panels_count: archive_status["panels"].as_i64().unwrap_or(0) as i32,
        measurements_complete: archive_status["measurements"].as_i64().unwrap_or(0) as i32,
        measurements_gaps: archive_status["gaps"].as_i64().unwrap_or(0) as i32,
        measurements_waiting: archive_status["waiting"].as_i64().unwrap_or(0) as i32,
        missed_sessions_count: missed_count,
        mapped_issuers_count: archive_status["mapped"]
            .as_array()
            .map(|a| a.len() as i32)
            .unwrap_or(0),
        obs_count,
        labels_count,
        variants_tried,
        universe_selected_count: univ["selected"].as_i64().map(|x| x as i32),
        universe_resolved_count: univ["resolved"].as_i64().map(|x| x as i32),
        universe_missing_count: univ["missing"].as_array().map(|a| a.len() as i32),
        universe_ambiguous_count: univ["ambiguous"].as_array().map(|a| a.len() as i32),
        universe_source: univ["source"].as_str().map(|s| trunc(s, 32)),
        paper_error: trunc(&paper_error, 1024),
        azure_sync_error: trunc(&prev_azure_err, 1024),
    };

    // 1. Live pipeline progress
    let progress_candidate = ProgressRow {
        active: progress_val["active"].as_bool().unwrap_or(false),
        job: trunc(progress_val["job"].as_str().unwrap_or(""), 64),
        phase: trunc(progress_val["phase"].as_str().unwrap_or("idle"), 64),
        step: progress_val["step"].as_i64().unwrap_or(0) as i32,
        total: progress_val["total"].as_i64().unwrap_or(0) as i32,
        symbol: trunc(progress_val["symbol"].as_str().unwrap_or(""), 64),
        detail: trunc(progress_val["detail"].as_str().unwrap_or(""), 1024),
        started_at_utc: progress_val["started_at"].as_i64().unwrap_or(0),
        updated_at_utc: progress_val["updated_at"].as_i64().unwrap_or(0),
        error_text: progress_val["error"].as_str().map(|s| trunc(s, 1024)),
        steps_json: environment::redact_secrets(&progress_val["steps"].to_string()),
    };
    let progress_sig = sig_of(&progress_candidate);
    let progress = if progress_sig != watermark.last_progress_sig {
        next_wm.last_progress_sig = progress_sig;
        Some(progress_candidate)
    } else {
        None
    };

    // 2. Activity log (incremental by log.id)
    let mut logs = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT id, t, kind, detail FROM log WHERE id > ?1 ORDER BY id ASC LIMIT 250")
            .map_err(err)?;
        let rows = q
            .query_map([watermark.last_log_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(err)?;
        for item in rows {
            let (id, at_utc, kind, detail) = item.map_err(err)?;
            next_wm.last_log_id = next_wm.last_log_id.max(id);
            logs.push(LogRow {
                log_id: id,
                at_utc,
                kind: trunc(&kind, 64),
                detail: environment::redact_secrets(&detail),
            });
        }
    }

    // 3. Alpaca Paper account, risk book & open positions
    let paper_val: Value = get(conn, "paper", Value::Null)?;
    let binding_hash: String = get(conn, "binding", String::new())?;
    let unresolved_count = paper_val["unresolved"]
        .as_array()
        .map(|a| a.len() as i32)
        .unwrap_or(0);
    let open_orders_count = paper_val["orders"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|o| {
                    !matches!(
                        o["status"].as_str(),
                        Some("filled" | "canceled" | "expired" | "rejected" | "replaced")
                    )
                })
                .count() as i32
        })
        .unwrap_or(0);
    let pos_arr = paper_val["positions"].as_array();
    let paper_synced = paper_val["synced"].as_i64().unwrap_or(0);
    let mut positions = Vec::new();
    if let Some(arr) = pos_arr {
        for p in arr {
            let sym = p["symbol"].as_str().unwrap_or("").trim();
            if sym.is_empty() {
                continue;
            }
            positions.push(PositionRow {
                symbol: trunc(sym, 64),
                synced_at_utc: paper_synced,
                asset_class: trunc(p["asset_class"].as_str().unwrap_or(""), 32),
                qty: trunc(p["qty"].as_str().unwrap_or("0"), 32),
                side: trunc(p["side"].as_str().unwrap_or(""), 16),
                avg_entry_price: p["avg_entry_price"].as_str().map(|s| trunc(s, 32)),
                market_value: p["market_value"].as_str().map(|s| trunc(s, 32)),
                unrealized_pl: p["unrealized_pl"].as_str().map(|s| trunc(s, 32)),
                current_price: p["current_price"].as_str().map(|s| trunc(s, 32)),
            });
        }
    }
    let paper_account_candidate = (!paper_val.is_null() || book.last_trade > 0 || book.halted).then(|| {
        let acct = &paper_val["account"];
        PaperAccountRow {
            synced_at_utc: paper_synced,
            account_binding_hash: trunc(&binding_hash, 128),
            account_status: trunc(acct["status"].as_str().unwrap_or("UNSYNCED"), 32),
            cash_cents: if paper_val.is_null() {
                book.cash
            } else {
                parse_cents(&acct["cash"])
            },
            equity_cents: if paper_val.is_null() {
                book.cash
            } else {
                parse_cents(&acct["equity"])
            },
            buying_power_cents: parse_cents(&acct["buying_power"]),
            last_equity_cents: parse_cents(&acct["last_equity"]),
            high_watermark_cents: book.high,
            daily_pnl_cents: book.daily,
            book_date: trunc(
                if book.date.is_empty() {
                    ""
                } else {
                    &book.date
                },
                16,
            ),
            last_trade_utc: book.last_trade,
            book_busy: book.busy,
            book_halted: book.halted,
            broker_blocked: paper_val["blocked"].as_bool().unwrap_or(false),
            trading_blocked: acct["trading_blocked"].as_bool().unwrap_or(false),
            account_blocked: acct["account_blocked"].as_bool().unwrap_or(false),
            options_trading_level: acct["options_trading_level"].as_i64().map(|x| x as i32),
            options_approved_level: acct["options_approved_level"].as_i64().map(|x| x as i32),
            market_is_open: paper_val["clock"]["is_open"].as_bool().unwrap_or(false),
            open_orders_count,
            positions_count: positions.len() as i32,
            unresolved_intents_count: unresolved_count,
        }
    });
    let paper_sig = sig_of(&(&paper_account_candidate, &positions));
    let (paper_account, positions, positions_synced_at) = if paper_sig != watermark.last_paper_sig {
        next_wm.last_paper_sig = paper_sig;
        let synced_mark = if paper_account_candidate.is_some() {
            Some(paper_synced.max(t))
        } else {
            None
        };
        (paper_account_candidate, positions, synced_mark)
    } else {
        (None, Vec::new(), None)
    };

    // 4. Equity curve (incremental by minute timestamp + signature check)
    let mut all_equity = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT t, cash, equity FROM equity_history WHERE t >= ?1 ORDER BY t ASC LIMIT 500")
            .map_err(err)?;
        let rows = q
            .query_map([watermark.last_equity_t], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            })
            .map_err(err)?;
        for item in rows {
            let (at_utc, cash_cents, equity_cents) = item.map_err(err)?;
            next_wm.last_equity_t = next_wm.last_equity_t.max(at_utc);
            all_equity.push(EquityRow {
                at_utc,
                cash_cents,
                equity_cents,
            });
        }
    }
    let equity_sig = sig_of(&all_equity);
    let equity_points = if equity_sig != watermark.last_equity_sig && !all_equity.is_empty() {
        next_wm.last_equity_sig = equity_sig;
        all_equity
    } else {
        if all_equity.is_empty() {
            next_wm.last_equity_sig = equity_sig;
        }
        Vec::new()
    };

    // 5. Paper orders, fills, intents
    let mut all_orders: Vec<OrderRow> = load::<Value>(conn, "SELECT v FROM orders")?
        .into_iter()
        .filter_map(|o| {
            let oid = o["id"].as_str()?.to_string();
            Some(OrderRow {
                order_id: trunc(&oid, 128),
                client_order_id: o["client_order_id"].as_str().map(|s| trunc(s, 128)),
                submitted_at_utc: parse_rfc3339_utc(&o["submitted_at"]),
                symbol: trunc(o["symbol"].as_str().unwrap_or(""), 64),
                qty: trunc(o["qty"].as_str().unwrap_or("0"), 32),
                side: trunc(o["side"].as_str().unwrap_or(""), 16),
                status: trunc(o["status"].as_str().unwrap_or(""), 32),
                filled_qty: o["filled_qty"].as_str().map(|s| trunc(s, 32)),
                filled_avg_price: o["filled_avg_price"].as_str().map(|s| trunc(s, 32)),
                filled_at_utc: parse_rfc3339_utc(&o["filled_at"]),
                limit_price: o["limit_price"].as_str().map(|s| trunc(s, 32)),
                position_intent: o["position_intent"].as_str().map(|s| trunc(s, 32)),
                updated_at_utc: 0,
            })
        })
        .collect();
    let orders_sig = sig_of(&all_orders);
    let orders = if orders_sig != watermark.last_orders_sig && !all_orders.is_empty() {
        next_wm.last_orders_sig = orders_sig;
        for o in &mut all_orders {
            o.updated_at_utc = t;
        }
        all_orders
    } else {
        if all_orders.is_empty() {
            next_wm.last_orders_sig = orders_sig;
        }
        Vec::new()
    };

    let all_fills: Vec<FillRow> = load::<Value>(conn, "SELECT v FROM fills")?
        .into_iter()
        .filter_map(|f| {
            let fid = f["id"].as_str()?.to_string();
            let tx_at = parse_rfc3339_utc(&f["transaction_time"]).unwrap_or(0);
            Some(FillRow {
                fill_id: trunc(&fid, 128),
                order_id: f["order_id"].as_str().map(|s| trunc(s, 128)),
                transaction_at_utc: tx_at,
                symbol: trunc(f["symbol"].as_str().unwrap_or(""), 64),
                price: trunc(f["price"].as_str().unwrap_or("0"), 32),
                qty: trunc(f["qty"].as_str().unwrap_or("0"), 32),
                side: trunc(f["side"].as_str().unwrap_or(""), 16),
                fill_type: f["type"].as_str().map(|s| trunc(s, 32)),
            })
        })
        .collect();
    let fills_sig = sig_of(&all_fills);
    let fills = if fills_sig != watermark.last_fills_sig && !all_fills.is_empty() {
        next_wm.last_fills_sig = fills_sig;
        all_fills
    } else {
        if all_fills.is_empty() {
            next_wm.last_fills_sig = fills_sig;
        }
        Vec::new()
    };

    let mut all_intents = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT cid, at, body, terminal FROM intents ORDER BY at DESC LIMIT 250")
            .map_err(err)?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, bool>(3)?,
                ))
            })
            .map_err(err)?;
        for item in rows {
            let (cid, at_utc, body_str, terminal) = item.map_err(err)?;
            let parsed: Value = serde_json::from_str(&body_str).unwrap_or(Value::Null);
            all_intents.push(IntentRow {
                cid: trunc(&cid, 128),
                at_utc,
                symbol: parsed["symbol"].as_str().map(|s| trunc(s, 64)),
                side: parsed["side"].as_str().map(|s| trunc(s, 16)),
                limit_price: parsed["limit_price"].as_str().map(|s| trunc(s, 32)),
                terminal,
                body_json: environment::redact_secrets(&body_str),
            });
        }
    }
    let intents_sig = sig_of(&all_intents);
    let intents = if intents_sig != watermark.last_intents_sig && !all_intents.is_empty() {
        next_wm.last_intents_sig = intents_sig;
        all_intents
    } else {
        if all_intents.is_empty() {
            next_wm.last_intents_sig = intents_sig;
        }
        Vec::new()
    };

    // 6. Latest model + MVO signal run (strictly model/portfolio output; NEVER signal_history.inputs)
    let latest_alpha: Value = get(conn, "latest_alpha", Value::Null)?;
    let signal_run = if let Some(as_of) = latest_alpha["as_of"].as_i64() {
        if as_of > watermark.last_signal_as_of {
            next_wm.last_signal_as_of = as_of;
            let models_used = latest_alpha["models_used"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("+")
                })
                .unwrap_or_default();
            let warnings_arr = latest_alpha["warnings"].as_array();
            let port = &latest_alpha["portfolio"];
            let assets = latest_alpha["assets"].as_array();
            let details = latest_alpha["details"].as_array();
            let mut targets = Vec::new();
            let mut seen_tickers = std::collections::BTreeSet::new();
            if let Some(asset_list) = assets {
                for a in asset_list {
                    let ticker = a["ticker"].as_str().unwrap_or("").trim();
                    if ticker.is_empty() || !seen_tickers.insert(ticker.to_ascii_uppercase()) {
                        continue;
                    }
                    let d = details.and_then(|ds| ds.iter().find(|x| x["ticker"].as_str() == Some(ticker)));
                    targets.push(SignalTargetRow {
                        ticker: trunc(ticker, 16),
                        sector: trunc(a["sector"].as_str().unwrap_or("Other"), 64),
                        close_px: a["close"].as_f64().unwrap_or(0.0),
                        tft_r_hat_h: d.and_then(|x| x["tft_r_hat_h"].as_f64()),
                        tft_sigma_h: d.and_then(|x| x["tft_sigma_h"].as_f64()),
                        kronos_r_hat_h: d.and_then(|x| x["kronos_r_hat_h"].as_f64()),
                        kronos_sigma_h: d.and_then(|x| x["kronos_sigma_h"].as_f64()),
                        chronos_r_hat_h: d.and_then(|x| x["chronos_r_hat_h"].as_f64()),
                        chronos_sigma_h: d.and_then(|x| x["chronos_sigma_h"].as_f64()),
                        ensemble_r_hat_h: d
                            .and_then(|x| x["ensemble_r_hat_h"].as_f64())
                            .unwrap_or_else(|| a["r_hat_h"].as_f64().unwrap_or(0.0)),
                        ensemble_sigma_h: d
                            .and_then(|x| x["ensemble_sigma_h"].as_f64())
                            .unwrap_or_else(|| a["sigma_pred_h"].as_f64().unwrap_or(0.0)),
                        ir_norm: a["ir_norm"].as_f64().unwrap_or(0.0),
                        mkt_beta: a["mkt_beta"].as_f64().unwrap_or(0.0),
                        smb_exposure: a["smb_exposure"].as_f64().unwrap_or(0.0),
                        alpha_pure: a["alpha_pure"].as_f64().unwrap_or(0.0),
                        sigma_idio_daily: a["sigma_idio_daily"].as_f64().unwrap_or(0.0),
                        bl_posterior_mu: a["bl_posterior_mu"].as_f64().unwrap_or(0.0),
                        opt_weight: a["opt_weight"].as_f64().unwrap_or(0.0),
                        target_dollars: a["target_dollars"].as_f64().unwrap_or(0.0),
                        target_shares: a["target_shares"].as_f64().unwrap_or(0.0),
                        option_signal: a["option_signal"].as_f64().unwrap_or(0.0),
                    });
                }
            }
            Some(SignalRunPayload {
                as_of_utc: as_of,
                models_used: trunc(&models_used, 256),
                warnings_count: warnings_arr.map(|a| a.len() as i32).unwrap_or(0),
                warnings_json: environment::redact_secrets(&latest_alpha["warnings"].to_string()),
                assets_scored: targets.len() as i32,
                active_positions: port["active_positions"].as_i64().unwrap_or(0) as i32,
                net_exposure: port["net_exposure"].as_f64().unwrap_or(0.0),
                gross_exposure: port["gross_exposure"].as_f64().unwrap_or(0.0),
                net_beta: port["net_beta"].as_f64().unwrap_or(0.0),
                net_smb: port["net_smb"].as_f64().unwrap_or(0.0),
                alpha_beta_corr: port["alpha_beta_corr"].as_f64().unwrap_or(0.0),
                expected_annual_return: port["expected_annual_return"].as_f64().unwrap_or(0.0),
                annual_volatility: port["annual_volatility"].as_f64().unwrap_or(0.0),
                expected_sharpe: port["expected_sharpe"].as_f64().unwrap_or(0.0),
                covariance_method: trunc(port["covariance_method"].as_str().unwrap_or(""), 64),
                leftover_cash: port["leftover_cash"].as_f64().unwrap_or(0.0),
                targets,
            })
        } else {
            None
        }
    } else {
        None
    };

    // 7. Collector source coverage health
    let mut all_coverage = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT source, attempt, success, error FROM coverage ORDER BY source")
            .map_err(err)?;
        let rows = q
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(err)?;
        for item in rows {
            let (source, attempt_utc, success_utc, error_text) = item.map_err(err)?;
            all_coverage.push(CoverageRow {
                source: trunc(&source, 64),
                attempt_utc,
                success_utc,
                error_text: error_text.map(|s| trunc(&s, 1024)),
            });
        }
    }
    let coverage_sig = sig_of(&all_coverage);
    let coverage = if coverage_sig != watermark.last_coverage_sig && !all_coverage.is_empty() {
        next_wm.last_coverage_sig = coverage_sig;
        all_coverage
    } else {
        if all_coverage.is_empty() {
            next_wm.last_coverage_sig = coverage_sig;
        }
        Vec::new()
    };

    // 8. Missed sessions
    let mut all_missed = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT session, detected FROM missed_sessions ORDER BY session")
            .map_err(err)?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(err)?;
        for item in rows {
            let (session_date, detected_utc) = item.map_err(err)?;
            all_missed.push(MissedSessionRow {
                session_date: trunc(&session_date, 16),
                detected_utc,
            });
        }
    }
    let missed_sig = sig_of(&all_missed);
    let missed_sessions = if missed_sig != watermark.last_missed_sig && !all_missed.is_empty() {
        next_wm.last_missed_sig = missed_sig;
        all_missed
    } else {
        if all_missed.is_empty() {
            next_wm.last_missed_sig = missed_sig;
        }
        Vec::new()
    };

    // 9. Local agent briefs (incremental by briefs.id)
    let mut briefs = Vec::new();
    {
        let mut q = conn
            .prepare("SELECT id, t, v FROM briefs WHERE id > ?1 ORDER BY id ASC LIMIT 50")
            .map_err(err)?;
        let rows = q
            .query_map([watermark.last_brief_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(err)?;
        for item in rows {
            let (brief_id, at_utc, raw_json) = item.map_err(err)?;
            next_wm.last_brief_id = next_wm.last_brief_id.max(brief_id);
            let b: Value = serde_json::from_str(&raw_json).unwrap_or(Value::Null);
            // Experiment plans can quote user-selected Markdown. Keep them local.
            if b["kind"] == "experiment" {
                continue;
            }
            briefs.push(BriefRow {
                brief_id,
                at_utc,
                kind: trunc(b["kind"].as_str().unwrap_or("daily"), 32),
                model: trunc(b["model"].as_str().unwrap_or(""), 96),
                model_digest: trunc(b["model_digest"].as_str().unwrap_or(""), 128),
                prompt_hash: trunc(b["prompt_hash"].as_str().unwrap_or(""), 128),
                mcp_tools_json: trunc(&b["mcp_tools"].to_string(), 512),
                summary: environment::redact_secrets(b["report"]["summary"].as_str().unwrap_or("")),
                risk: environment::redact_secrets(b["report"]["risk"].as_str().unwrap_or("")),
                next_test: environment::redact_secrets(b["report"]["next_test"].as_str().unwrap_or("")),
            });
        }
    }

    // 10. Backtest KPI summaries (never raw quotes/dataset JSON)
    let all_backtests: Vec<BacktestSummaryRow> = db
        .list_backtest_runs(50)?
        .into_iter()
        .filter_map(|s| {
            let run_id = s["id"].as_str()?.to_string();
            Some(BacktestSummaryRow {
                run_id: trunc(&run_id, 128),
                created_at_utc: s["created_at"].as_i64().unwrap_or(0),
                dataset_name: trunc(s["dataset_name"].as_str().unwrap_or(""), 256),
                eval_cutoff_utc: s["eval_cutoff"].as_i64().unwrap_or(0),
                resolved_decisions: s["resolved_decisions"].as_i64().unwrap_or(0) as i32,
                quarantined_events: s["quarantined_events"].as_i64().unwrap_or(0) as i32,
                capped_net_cents: s["capped_net_cents"].as_i64().unwrap_or(0),
                capped_trades: s["capped_trades"].as_i64().unwrap_or(0) as i32,
                capped_dd_cents: s["capped_dd_cents"].as_i64().unwrap_or(0),
                uncapped_net_cents: s["uncapped_net_cents"].as_i64().unwrap_or(0),
                uncapped_trades: s["uncapped_trades"].as_i64().unwrap_or(0) as i32,
                uncapped_dd_cents: s["uncapped_dd_cents"].as_i64().unwrap_or(0),
                chronology_passed: s["chronology_passed"].as_bool().unwrap_or(false),
                capped_p_value: s["capped_p_value"].as_f64(),
                uncapped_p_value: s["uncapped_p_value"].as_f64(),
                combined_capped_net_cents: s["combined_capped_net_cents"].as_i64().unwrap_or(0),
                combined_uncapped_net_cents: s["combined_uncapped_net_cents"].as_i64().unwrap_or(0),
                warnings_json: environment::redact_secrets(&s["warnings"].to_string()),
            })
        })
        .collect();
    let backtest_sig = sig_of(&all_backtests);
    let backtests = if backtest_sig != watermark.last_backtest_sig && !all_backtests.is_empty() {
        next_wm.last_backtest_sig = backtest_sig;
        all_backtests
    } else {
        if all_backtests.is_empty() {
            next_wm.last_backtest_sig = backtest_sig;
        }
        Vec::new()
    };

    // 11. Aggregate research metrics (recomputed only when obs/labels counts or UTC day change)
    let research_key = format!("{obs_count}:{labels_count}:{}", day(t));
    let research_metrics = if research_key != watermark.last_research_sig {
        next_wm.last_research_sig = research_key;
        let data = db.data()?;
        let stats = research(&data, t);
        let mut out = Vec::new();
        if let Some(tests) = stats["tests"].as_array() {
            for item in tests {
                let Some(name) = item["name"].as_str() else {
                    continue;
                };
                out.push(ResearchMetricRow {
                    family_name: trunc(name, 32),
                    updated_at_utc: t,
                    eligible: item["eligible"].as_i64().unwrap_or(0) as i32,
                    n_outcomes: item["n"].as_i64().unwrap_or(0) as i32,
                    dates: item["dates"].as_i64().unwrap_or(0) as i32,
                    ic: item["ic"].as_f64().filter(|x| x.is_finite()),
                    spread_bps: item["spread"].as_f64().filter(|x| x.is_finite()),
                    spread_dates: item["spread_dates"].as_i64().unwrap_or(0) as i32,
                });
            }
        }
        out
    } else {
        Vec::new()
    };

    Ok(TelemetryPayload {
        heartbeat,
        progress,
        logs,
        paper_account,
        positions,
        positions_synced_at,
        equity_points,
        orders,
        fills,
        intents,
        signal_run,
        coverage,
        missed_sessions,
        briefs,
        backtests,
        research_metrics,
        next_watermark: next_wm,
    })
}

async fn connect_tds(cfg: &AzureConfig) -> R<Client<Compat<TcpStream>>> {
    let mut tds_cfg = Config::new();
    tds_cfg.host(&cfg.server);
    tds_cfg.port(cfg.port);
    tds_cfg.database(&cfg.database);
    tds_cfg.authentication(AuthMethod::sql_server(&cfg.user, &cfg.password));
    tds_cfg.encryption(EncryptionLevel::Strict);
    tds_cfg.application_name("DeepGreen");
    tds_cfg.handshake_timeout(Some(CONNECT_TIMEOUT));
    tds_cfg.command_timeout(Some(Duration::from_secs(20)));

    for _hop in 0..3 {
        let addr = tds_cfg.get_addr();
        let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
            .await
            .map_err(|_| format!("Azure SQL TCP connection to {} timed out", tds_cfg.get_addr()))?
            .map_err(|e| format!("Azure SQL TCP error: {e}"))?;
        let _ = tcp.set_nodelay(true);
        match Client::connect(tds_cfg.clone(), tcp.compat_write()).await {
            Ok(client) => return Ok(client),
            Err(TdsError::Routing { host, port }) => {
                tds_cfg.host(&host);
                tds_cfg.port(port);
            }
            Err(e) => {
                return Err(environment::redact_secrets(&format!(
                    "Azure SQL login failed: {e}"
                )))
            }
        }
    }
    Err("Azure SQL routing exceeded maximum redirects".into())
}

fn sql_err(e: impl std::fmt::Display) -> String {
    environment::redact_secrets(&format!("Azure SQL error: {e}"))
}

async fn exec_schema(client: &mut Client<Compat<TcpStream>>) -> R<()> {
    for batch in split_go_batches(SCHEMA_SQL) {
        client.simple_query(batch).await.map_err(sql_err)?.into_results().await.map_err(sql_err)?;
    }
    Ok(())
}

pub fn split_go_batches(sql: &str) -> Vec<&str> {
    let mut batches = Vec::new();
    let mut start = 0usize;
    let mut offset = 0usize;
    for line in sql.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("GO") {
            let chunk = sql[start..offset].trim();
            if !chunk.is_empty() {
                batches.push(chunk);
            }
            start = offset + line.len();
        }
        offset += line.len();
    }
    let tail = sql[start..].trim();
    if !tail.is_empty() {
        batches.push(tail);
    }
    batches
}

async fn push_payload_async(cfg: &AzureConfig, p: &TelemetryPayload) -> R<String> {
    let mut client = connect_tds(cfg).await?;
    let id = &p.heartbeat.instance_id;

    // 1. Heartbeat / instance metadata
    let h = &p.heartbeat;
    client
        .execute(
            "MERGE ops.instances AS t
             USING (SELECT @P1 AS instance_id) AS s ON t.instance_id = s.instance_id
             WHEN MATCHED THEN UPDATE SET
                host_name=@P2, os_platform=@P3, app_version=@P4, started_at_utc=@P5, last_heartbeat_utc=@P6,
                autopilot_enabled=@P7, agent_enabled=@P8, alpaca_enabled=@P9, indicative_quotes=@P10,
                paper_automation_enabled=@P11, paper_orders_env_enabled=@P12, paper_automation_env_enabled=@P13,
                edgar_enabled=@P14, archive_enabled=@P15, massive_filings_enabled=@P16, capture_quotes_enabled=@P17,
                inbox_enabled=@P18, ollama_model=@P19, signal_interval_mins=@P20, risk_aversion=@P21,
                max_positions=@P22, watchlist_count=@P23, sec_busy=@P24, paper_busy=@P25, llm_busy=@P26,
                signal_busy=@P27, collectors_busy_mask=@P28, last_sec_utc=@P29, last_scan_utc=@P30,
                last_signals_utc=@P31, last_backup_utc=@P32, last_capture_utc=@P33, capture_requested=@P34,
                capture_fresh=@P35, latest_review_utc=@P36, filings_count=@P37, pending_downloads_count=@P38,
                retrying_downloads_count=@P39, documents_count=@P40, reviews_count=@P41, panels_count=@P42,
                measurements_complete=@P43, measurements_gaps=@P44, measurements_waiting=@P45,
                missed_sessions_count=@P46, mapped_issuers_count=@P47, obs_count=@P48, labels_count=@P49,
                variants_tried=@P50, universe_selected_count=@P51, universe_resolved_count=@P52,
                universe_missing_count=@P53, universe_ambiguous_count=@P54, universe_source=@P55,
                paper_error=@P56, azure_sync_error=@P57
             WHEN NOT MATCHED THEN INSERT (
                instance_id, host_name, os_platform, app_version, started_at_utc, last_heartbeat_utc,
                autopilot_enabled, agent_enabled, alpaca_enabled, indicative_quotes,
                paper_automation_enabled, paper_orders_env_enabled, paper_automation_env_enabled,
                edgar_enabled, archive_enabled, massive_filings_enabled, capture_quotes_enabled,
                inbox_enabled, ollama_model, signal_interval_mins, risk_aversion,
                max_positions, watchlist_count, sec_busy, paper_busy, llm_busy,
                signal_busy, collectors_busy_mask, last_sec_utc, last_scan_utc,
                last_signals_utc, last_backup_utc, last_capture_utc, capture_requested,
                capture_fresh, latest_review_utc, filings_count, pending_downloads_count,
                retrying_downloads_count, documents_count, reviews_count, panels_count,
                measurements_complete, measurements_gaps, measurements_waiting,
                missed_sessions_count, mapped_issuers_count, obs_count, labels_count,
                variants_tried, universe_selected_count, universe_resolved_count,
                universe_missing_count, universe_ambiguous_count, universe_source,
                paper_error, azure_sync_error
             ) VALUES (
                @P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12,@P13,@P14,@P15,@P16,@P17,@P18,@P19,@P20,
                @P21,@P22,@P23,@P24,@P25,@P26,@P27,@P28,@P29,@P30,@P31,@P32,@P33,@P34,@P35,@P36,@P37,@P38,
                @P39,@P40,@P41,@P42,@P43,@P44,@P45,@P46,@P47,@P48,@P49,@P50,@P51,@P52,@P53,@P54,@P55,@P56,@P57
             );",
            &[
                &h.instance_id,
                &h.host_name,
                &h.os_platform,
                &h.app_version,
                &h.started_at_utc,
                &h.last_heartbeat_utc,
                &h.autopilot_enabled,
                &h.agent_enabled,
                &h.alpaca_enabled,
                &h.indicative_quotes,
                &h.paper_automation_enabled,
                &h.paper_orders_env_enabled,
                &h.paper_automation_env_enabled,
                &h.edgar_enabled,
                &h.archive_enabled,
                &h.massive_filings_enabled,
                &h.capture_quotes_enabled,
                &h.inbox_enabled,
                &h.ollama_model,
                &h.signal_interval_mins,
                &h.risk_aversion,
                &h.max_positions,
                &h.watchlist_count,
                &h.sec_busy,
                &h.paper_busy,
                &h.llm_busy,
                &h.signal_busy,
                &h.collectors_busy_mask,
                &h.last_sec_utc,
                &h.last_scan_utc,
                &h.last_signals_utc,
                &h.last_backup_utc,
                &h.last_capture_utc,
                &h.capture_requested,
                &h.capture_fresh,
                &h.latest_review_utc,
                &h.filings_count,
                &h.pending_downloads_count,
                &h.retrying_downloads_count,
                &h.documents_count,
                &h.reviews_count,
                &h.panels_count,
                &h.measurements_complete,
                &h.measurements_gaps,
                &h.measurements_waiting,
                &h.missed_sessions_count,
                &h.mapped_issuers_count,
                &h.obs_count,
                &h.labels_count,
                &h.variants_tried,
                &h.universe_selected_count,
                &h.universe_resolved_count,
                &h.universe_missing_count,
                &h.universe_ambiguous_count,
                &h.universe_source.as_deref(),
                &h.paper_error,
                &h.azure_sync_error,
            ],
        )
        .await
        .map_err(sql_err)?;

    // 2. Pipeline progress
    if let Some(pr) = &p.progress {
        client
            .execute(
                "MERGE ops.pipeline_progress AS t
                 USING (SELECT @P1 AS instance_id) AS s ON t.instance_id = s.instance_id
                 WHEN MATCHED THEN UPDATE SET
                    active=@P2, job=@P3, phase=@P4, step=@P5, total=@P6, symbol=@P7, detail=@P8,
                    started_at_utc=@P9, updated_at_utc=@P10, error_text=@P11, steps_json=@P12
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, active, job, phase, step, total, symbol, detail,
                    started_at_utc, updated_at_utc, error_text, steps_json
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12);",
                &[
                    id,
                    &pr.active,
                    &pr.job,
                    &pr.phase,
                    &pr.step,
                    &pr.total,
                    &pr.symbol,
                    &pr.detail,
                    &pr.started_at_utc,
                    &pr.updated_at_utc,
                    &pr.error_text.as_deref(),
                    &pr.steps_json,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    // 3. Activity log (chunked parameterized MERGE)
    for chunk in p.logs.chunks(40) {
        let mut params: Vec<&dyn tiberius::ToSql> = Vec::with_capacity(1 + chunk.len() * 4);
        params.push(id);
        let mut values = Vec::with_capacity(chunk.len());
        for l in chunk {
            let base = params.len() + 1;
            params.push(&l.log_id);
            params.push(&l.at_utc);
            params.push(&l.kind);
            params.push(&l.detail);
            values.push(format!("(@P1,@P{base},@P{},@P{},@P{})", base + 1, base + 2, base + 3));
        }
        let sql = format!(
            "MERGE ops.activity_log AS t
             USING (VALUES {}) AS s(instance_id, log_id, at_utc, kind, detail)
             ON t.instance_id = s.instance_id AND t.log_id = s.log_id
             WHEN MATCHED THEN UPDATE SET at_utc=s.at_utc, kind=s.kind, detail=s.detail
             WHEN NOT MATCHED THEN INSERT (instance_id, log_id, at_utc, kind, detail)
             VALUES (s.instance_id, s.log_id, s.at_utc, s.kind, s.detail);",
            values.join(",")
        );
        client.execute(sql, &params).await.map_err(sql_err)?;
    }

    // 4. Paper account & positions
    if let Some(a) = &p.paper_account {
        client
            .execute(
                "MERGE ops.paper_account_state AS t
                 USING (SELECT @P1 AS instance_id) AS s ON t.instance_id = s.instance_id
                 WHEN MATCHED THEN UPDATE SET
                    synced_at_utc=@P2, account_binding_hash=@P3, account_status=@P4,
                    cash_cents=@P5, equity_cents=@P6, buying_power_cents=@P7, last_equity_cents=@P8,
                    high_watermark_cents=@P9, daily_pnl_cents=@P10, book_date=@P11, last_trade_utc=@P12,
                    book_busy=@P13, book_halted=@P14, broker_blocked=@P15, trading_blocked=@P16,
                    account_blocked=@P17, options_trading_level=@P18, options_approved_level=@P19,
                    market_is_open=@P20, open_orders_count=@P21, positions_count=@P22, unresolved_intents_count=@P23
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, synced_at_utc, account_binding_hash, account_status,
                    cash_cents, equity_cents, buying_power_cents, last_equity_cents,
                    high_watermark_cents, daily_pnl_cents, book_date, last_trade_utc,
                    book_busy, book_halted, broker_blocked, trading_blocked,
                    account_blocked, options_trading_level, options_approved_level,
                    market_is_open, open_orders_count, positions_count, unresolved_intents_count
                 ) VALUES (
                    @P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12,@P13,@P14,@P15,@P16,@P17,@P18,@P19,@P20,@P21,@P22,@P23
                 );",
                &[
                    id,
                    &a.synced_at_utc,
                    &a.account_binding_hash,
                    &a.account_status,
                    &a.cash_cents,
                    &a.equity_cents,
                    &a.buying_power_cents,
                    &a.last_equity_cents,
                    &a.high_watermark_cents,
                    &a.daily_pnl_cents,
                    &a.book_date,
                    &a.last_trade_utc,
                    &a.book_busy,
                    &a.book_halted,
                    &a.broker_blocked,
                    &a.trading_blocked,
                    &a.account_blocked,
                    &a.options_trading_level,
                    &a.options_approved_level,
                    &a.market_is_open,
                    &a.open_orders_count,
                    &a.positions_count,
                    &a.unresolved_intents_count,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    if let Some(synced_mark) = p.positions_synced_at {
        for pos in &p.positions {
            client
                .execute(
                    "MERGE ops.paper_positions AS t
                     USING (SELECT @P1 AS instance_id, @P2 AS symbol) AS s
                     ON t.instance_id = s.instance_id AND t.symbol = s.symbol
                     WHEN MATCHED THEN UPDATE SET
                        synced_at_utc=@P3, asset_class=@P4, qty=@P5, side=@P6,
                        avg_entry_price=@P7, market_value=@P8, unrealized_pl=@P9, current_price=@P10, is_open=1
                     WHEN NOT MATCHED THEN INSERT (
                        instance_id, symbol, synced_at_utc, asset_class, qty, side,
                        avg_entry_price, market_value, unrealized_pl, current_price, is_open
                     ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,1);",
                    &[
                        id,
                        &pos.symbol,
                        &synced_mark,
                        &pos.asset_class,
                        &pos.qty,
                        &pos.side,
                        &pos.avg_entry_price.as_deref(),
                        &pos.market_value.as_deref(),
                        &pos.unrealized_pl.as_deref(),
                        &pos.current_price.as_deref(),
                    ],
                )
                .await
                .map_err(sql_err)?;
        }
        client
            .execute(
                "UPDATE ops.paper_positions SET is_open=0, synced_at_utc=@P2 WHERE instance_id=@P1 AND synced_at_utc < @P2 AND is_open=1;",
                &[id, &synced_mark],
            )
            .await
            .map_err(sql_err)?;
    }

    // 5. Equity history (chunked parameterized MERGE)
    for chunk in p.equity_points.chunks(100) {
        let mut params: Vec<&dyn tiberius::ToSql> = Vec::with_capacity(1 + chunk.len() * 3);
        params.push(id);
        let mut values = Vec::with_capacity(chunk.len());
        for eq in chunk {
            let base = params.len() + 1;
            params.push(&eq.at_utc);
            params.push(&eq.cash_cents);
            params.push(&eq.equity_cents);
            values.push(format!("(@P1,@P{base},@P{},@P{})", base + 1, base + 2));
        }
        let sql = format!(
            "MERGE ops.equity_history AS t
             USING (VALUES {}) AS s(instance_id, at_utc, cash_cents, equity_cents)
             ON t.instance_id = s.instance_id AND t.at_utc = s.at_utc
             WHEN MATCHED THEN UPDATE SET cash_cents=s.cash_cents, equity_cents=s.equity_cents
             WHEN NOT MATCHED THEN INSERT (instance_id, at_utc, cash_cents, equity_cents)
             VALUES (s.instance_id, s.at_utc, s.cash_cents, s.equity_cents);",
            values.join(",")
        );
        client.execute(sql, &params).await.map_err(sql_err)?;
    }

    // 6. Paper orders, fills, intents
    for o in &p.orders {
        client
            .execute(
                "MERGE ops.paper_orders AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS order_id) AS s
                 ON t.instance_id = s.instance_id AND t.order_id = s.order_id
                 WHEN MATCHED THEN UPDATE SET
                    client_order_id=@P3, submitted_at_utc=@P4, symbol=@P5, qty=@P6, side=@P7,
                    status=@P8, filled_qty=@P9, filled_avg_price=@P10, filled_at_utc=@P11,
                    limit_price=@P12, position_intent=@P13, updated_at_utc=@P14
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, order_id, client_order_id, submitted_at_utc, symbol, qty, side,
                    status, filled_qty, filled_avg_price, filled_at_utc, limit_price, position_intent, updated_at_utc
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12,@P13,@P14);",
                &[
                    id,
                    &o.order_id,
                    &o.client_order_id.as_deref(),
                    &o.submitted_at_utc,
                    &o.symbol,
                    &o.qty,
                    &o.side,
                    &o.status,
                    &o.filled_qty.as_deref(),
                    &o.filled_avg_price.as_deref(),
                    &o.filled_at_utc,
                    &o.limit_price.as_deref(),
                    &o.position_intent.as_deref(),
                    &o.updated_at_utc,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    for f in &p.fills {
        client
            .execute(
                "MERGE ops.paper_fills AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS fill_id) AS s
                 ON t.instance_id = s.instance_id AND t.fill_id = s.fill_id
                 WHEN MATCHED THEN UPDATE SET
                    order_id=@P3, transaction_at_utc=@P4, symbol=@P5, price=@P6, qty=@P7, side=@P8, fill_type=@P9
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, fill_id, order_id, transaction_at_utc, symbol, price, qty, side, fill_type
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9);",
                &[
                    id,
                    &f.fill_id,
                    &f.order_id.as_deref(),
                    &f.transaction_at_utc,
                    &f.symbol,
                    &f.price,
                    &f.qty,
                    &f.side,
                    &f.fill_type.as_deref(),
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    for it in &p.intents {
        client
            .execute(
                "MERGE ops.paper_intents AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS cid) AS s
                 ON t.instance_id = s.instance_id AND t.cid = s.cid
                 WHEN MATCHED THEN UPDATE SET
                    at_utc=@P3, symbol=@P4, side=@P5, limit_price=@P6, terminal=@P7, body_json=@P8
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, cid, at_utc, symbol, side, limit_price, terminal, body_json
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8);",
                &[
                    id,
                    &it.cid,
                    &it.at_utc,
                    &it.symbol.as_deref(),
                    &it.side.as_deref(),
                    &it.limit_price.as_deref(),
                    &it.terminal,
                    &it.body_json,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    // 7. Signal run & targets
    if let Some(sr) = &p.signal_run {
        client
            .execute(
                "MERGE ops.signal_runs AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS as_of_utc) AS s
                 ON t.instance_id = s.instance_id AND t.as_of_utc = s.as_of_utc
                 WHEN MATCHED THEN UPDATE SET
                    models_used=@P3, warnings_count=@P4, warnings_json=@P5, assets_scored=@P6,
                    active_positions=@P7, net_exposure=@P8, gross_exposure=@P9, net_beta=@P10,
                    net_smb=@P11, alpha_beta_corr=@P12, expected_annual_return=@P13,
                    annual_volatility=@P14, expected_sharpe=@P15, covariance_method=@P16, leftover_cash=@P17
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, as_of_utc, models_used, warnings_count, warnings_json, assets_scored,
                    active_positions, net_exposure, gross_exposure, net_beta, net_smb, alpha_beta_corr,
                    expected_annual_return, annual_volatility, expected_sharpe, covariance_method, leftover_cash
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12,@P13,@P14,@P15,@P16,@P17);",
                &[
                    id,
                    &sr.as_of_utc,
                    &sr.models_used,
                    &sr.warnings_count,
                    &sr.warnings_json,
                    &sr.assets_scored,
                    &sr.active_positions,
                    &sr.net_exposure,
                    &sr.gross_exposure,
                    &sr.net_beta,
                    &sr.net_smb,
                    &sr.alpha_beta_corr,
                    &sr.expected_annual_return,
                    &sr.annual_volatility,
                    &sr.expected_sharpe,
                    &sr.covariance_method,
                    &sr.leftover_cash,
                ],
            )
            .await
            .map_err(sql_err)?;

        for chunk in sr.targets.chunks(25) {
            let mut params: Vec<&dyn tiberius::ToSql> = Vec::with_capacity(2 + chunk.len() * 21);
            params.push(id);
            params.push(&sr.as_of_utc);
            let mut values = Vec::with_capacity(chunk.len());
            for tg in chunk {
                let b = params.len() + 1;
                params.push(&tg.ticker);
                params.push(&tg.sector);
                params.push(&tg.close_px);
                params.push(&tg.tft_r_hat_h);
                params.push(&tg.tft_sigma_h);
                params.push(&tg.kronos_r_hat_h);
                params.push(&tg.kronos_sigma_h);
                params.push(&tg.chronos_r_hat_h);
                params.push(&tg.chronos_sigma_h);
                params.push(&tg.ensemble_r_hat_h);
                params.push(&tg.ensemble_sigma_h);
                params.push(&tg.ir_norm);
                params.push(&tg.mkt_beta);
                params.push(&tg.smb_exposure);
                params.push(&tg.alpha_pure);
                params.push(&tg.sigma_idio_daily);
                params.push(&tg.bl_posterior_mu);
                params.push(&tg.opt_weight);
                params.push(&tg.target_dollars);
                params.push(&tg.target_shares);
                params.push(&tg.option_signal);
                let mut cols = String::from("@P1,@P2");
                for offset in 0..21 {
                    cols.push_str(&format!(",@P{}", b + offset));
                }
                values.push(format!("({cols})"));
            }
            let sql = format!(
                "MERGE ops.signal_targets AS t
                 USING (VALUES {}) AS s(
                    instance_id, as_of_utc, ticker, sector, close_px, tft_r_hat_h, tft_sigma_h,
                    kronos_r_hat_h, kronos_sigma_h, chronos_r_hat_h, chronos_sigma_h,
                    ensemble_r_hat_h, ensemble_sigma_h, ir_norm, mkt_beta, smb_exposure,
                    alpha_pure, sigma_idio_daily, bl_posterior_mu, opt_weight,
                    target_dollars, target_shares, option_signal
                 )
                 ON t.instance_id = s.instance_id AND t.as_of_utc = s.as_of_utc AND t.ticker = s.ticker
                 WHEN MATCHED THEN UPDATE SET
                    sector=s.sector, close_px=s.close_px, tft_r_hat_h=s.tft_r_hat_h, tft_sigma_h=s.tft_sigma_h,
                    kronos_r_hat_h=s.kronos_r_hat_h, kronos_sigma_h=s.kronos_sigma_h,
                    chronos_r_hat_h=s.chronos_r_hat_h, chronos_sigma_h=s.chronos_sigma_h,
                    ensemble_r_hat_h=s.ensemble_r_hat_h, ensemble_sigma_h=s.ensemble_sigma_h,
                    ir_norm=s.ir_norm, mkt_beta=s.mkt_beta, smb_exposure=s.smb_exposure,
                    alpha_pure=s.alpha_pure, sigma_idio_daily=s.sigma_idio_daily,
                    bl_posterior_mu=s.bl_posterior_mu, opt_weight=s.opt_weight,
                    target_dollars=s.target_dollars, target_shares=s.target_shares, option_signal=s.option_signal
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, as_of_utc, ticker, sector, close_px, tft_r_hat_h, tft_sigma_h,
                    kronos_r_hat_h, kronos_sigma_h, chronos_r_hat_h, chronos_sigma_h,
                    ensemble_r_hat_h, ensemble_sigma_h, ir_norm, mkt_beta, smb_exposure,
                    alpha_pure, sigma_idio_daily, bl_posterior_mu, opt_weight,
                    target_dollars, target_shares, option_signal
                 ) VALUES (
                    s.instance_id, s.as_of_utc, s.ticker, s.sector, s.close_px, s.tft_r_hat_h, s.tft_sigma_h,
                    s.kronos_r_hat_h, s.kronos_sigma_h, s.chronos_r_hat_h, s.chronos_sigma_h,
                    s.ensemble_r_hat_h, s.ensemble_sigma_h, s.ir_norm, s.mkt_beta, s.smb_exposure,
                    s.alpha_pure, s.sigma_idio_daily, s.bl_posterior_mu, s.opt_weight,
                    s.target_dollars, s.target_shares, s.option_signal
                 );",
                values.join(",")
            );
            client.execute(sql, &params).await.map_err(sql_err)?;
        }
    }

    // 8. Collector coverage
    for c in &p.coverage {
        client
            .execute(
                "MERGE ops.source_coverage AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS source) AS s
                 ON t.instance_id = s.instance_id AND t.source = s.source
                 WHEN MATCHED THEN UPDATE SET attempt_utc=@P3, success_utc=@P4, error_text=@P5
                 WHEN NOT MATCHED THEN INSERT (instance_id, source, attempt_utc, success_utc, error_text)
                 VALUES (@P1,@P2,@P3,@P4,@P5);",
                &[
                    id,
                    &c.source,
                    &c.attempt_utc,
                    &c.success_utc,
                    &c.error_text.as_deref(),
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    // 9. Missed sessions
    for ms in &p.missed_sessions {
        client
            .execute(
                "MERGE ops.missed_sessions AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS session_date) AS s
                 ON t.instance_id = s.instance_id AND t.session_date = s.session_date
                 WHEN MATCHED THEN UPDATE SET detected_utc=@P3
                 WHEN NOT MATCHED THEN INSERT (instance_id, session_date, detected_utc)
                 VALUES (@P1,@P2,@P3);",
                &[id, &ms.session_date, &ms.detected_utc],
            )
            .await
            .map_err(sql_err)?;
    }

    // 10. Local agent briefs
    for b in &p.briefs {
        client
            .execute(
                "MERGE ops.briefs AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS brief_id) AS s
                 ON t.instance_id = s.instance_id AND t.brief_id = s.brief_id
                 WHEN MATCHED THEN UPDATE SET
                    at_utc=@P3, kind=@P4, model=@P5, model_digest=@P6, prompt_hash=@P7,
                    mcp_tools_json=@P8, summary=@P9, risk=@P10, next_test=@P11
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, brief_id, at_utc, kind, model, model_digest, prompt_hash,
                    mcp_tools_json, summary, risk, next_test
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11);",
                &[
                    id,
                    &b.brief_id,
                    &b.at_utc,
                    &b.kind,
                    &b.model,
                    &b.model_digest,
                    &b.prompt_hash,
                    &b.mcp_tools_json,
                    &b.summary,
                    &b.risk,
                    &b.next_test,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    // 11. Backtest KPI summaries
    for bt in &p.backtests {
        client
            .execute(
                "MERGE ops.backtest_runs AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS run_id) AS s
                 ON t.instance_id = s.instance_id AND t.run_id = s.run_id
                 WHEN MATCHED THEN UPDATE SET
                    created_at_utc=@P3, dataset_name=@P4, eval_cutoff_utc=@P5,
                    resolved_decisions=@P6, quarantined_events=@P7, capped_net_cents=@P8,
                    capped_trades=@P9, capped_dd_cents=@P10, uncapped_net_cents=@P11,
                    uncapped_trades=@P12, uncapped_dd_cents=@P13, chronology_passed=@P14,
                    capped_p_value=@P15, uncapped_p_value=@P16, combined_capped_net_cents=@P17,
                    combined_uncapped_net_cents=@P18, warnings_json=@P19
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, run_id, created_at_utc, dataset_name, eval_cutoff_utc,
                    resolved_decisions, quarantined_events, capped_net_cents, capped_trades, capped_dd_cents,
                    uncapped_net_cents, uncapped_trades, uncapped_dd_cents, chronology_passed,
                    capped_p_value, uncapped_p_value, combined_capped_net_cents, combined_uncapped_net_cents,
                    warnings_json
                 ) VALUES (
                    @P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9,@P10,@P11,@P12,@P13,@P14,@P15,@P16,@P17,@P18,@P19
                 );",
                &[
                    id,
                    &bt.run_id,
                    &bt.created_at_utc,
                    &bt.dataset_name,
                    &bt.eval_cutoff_utc,
                    &bt.resolved_decisions,
                    &bt.quarantined_events,
                    &bt.capped_net_cents,
                    &bt.capped_trades,
                    &bt.capped_dd_cents,
                    &bt.uncapped_net_cents,
                    &bt.uncapped_trades,
                    &bt.uncapped_dd_cents,
                    &bt.chronology_passed,
                    &bt.capped_p_value,
                    &bt.uncapped_p_value,
                    &bt.combined_capped_net_cents,
                    &bt.combined_uncapped_net_cents,
                    &bt.warnings_json,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    // 12. Research aggregate metrics
    for rm in &p.research_metrics {
        client
            .execute(
                "MERGE ops.research_metrics AS t
                 USING (SELECT @P1 AS instance_id, @P2 AS family_name) AS s
                 ON t.instance_id = s.instance_id AND t.family_name = s.family_name
                 WHEN MATCHED THEN UPDATE SET
                    updated_at_utc=@P3, eligible=@P4, n_outcomes=@P5, dates=@P6,
                    ic=@P7, spread_bps=@P8, spread_dates=@P9
                 WHEN NOT MATCHED THEN INSERT (
                    instance_id, family_name, updated_at_utc, eligible, n_outcomes, dates,
                    ic, spread_bps, spread_dates
                 ) VALUES (@P1,@P2,@P3,@P4,@P5,@P6,@P7,@P8,@P9);",
                &[
                    id,
                    &rm.family_name,
                    &rm.updated_at_utc,
                    &rm.eligible,
                    &rm.n_outcomes,
                    &rm.dates,
                    &rm.ic,
                    &rm.spread_bps,
                    &rm.spread_dates,
                ],
            )
            .await
            .map_err(sql_err)?;
    }

    Ok(format!(
        "Azure SQL synced ({} logs, {} eq, {} orders, {} fills, {} targets, {} briefs)",
        p.logs.len(),
        p.equity_points.len(),
        p.orders.len(),
        p.fills.len(),
        p.signal_run.as_ref().map_or(0, |s| s.targets.len()),
        p.briefs.len()
    ))
}

fn run_tokio<F, T>(fut: F) -> R<T>
where
    F: std::future::Future<Output = R<T>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Async runtime error: {e}"))?;
    rt.block_on(async move {
        tokio::time::timeout(SYNC_TIMEOUT, fut)
            .await
            .map_err(|_| "Azure SQL operation timed out".to_string())?
    })
}

pub fn init_schema() -> R<()> {
    let cfg = AzureConfig::from_env()?;
    run_tokio(async move {
        let mut client = connect_tds(&cfg).await?;
        exec_schema(&mut client).await
    })
}

pub fn check_connection() -> R<String> {
    let cfg = AzureConfig::from_env()?;
    run_tokio(async move {
        let mut client = connect_tds(&cfg).await?;
        let row = client
            .query(
                "SELECT
                    DB_NAME() AS db_name,
                    (SELECT COUNT(*) FROM sys.tables WHERE schema_id = SCHEMA_ID('ops')) AS table_cnt,
                    (SELECT COUNT(*) FROM sys.views WHERE schema_id = SCHEMA_ID('ops')) AS view_cnt",
                &[],
            )
            .await
            .map_err(sql_err)?
            .into_row()
            .await
            .map_err(sql_err)?
            .ok_or("Missing database metadata row")?;
        let db_name: &str = row.get(0).unwrap_or("");
        let tables: i32 = row.get(1).unwrap_or(0);
        let views: i32 = row.get(2).unwrap_or(0);
        Ok(format!(
            "Azure SQL connected · db={db_name} · ops_tables={tables} · ops_views={views}"
        ))
    })
}

pub fn sync_once(app: &App) -> R<String> {
    if app.demo {
        return Err("Sample workspace cannot push telemetry to Azure SQL".into());
    }
    let cfg = AzureConfig::from_env()?;
    let payload = collect_payload(app, cfg.instance_override.as_deref())?;
    let res = run_tokio(push_payload_async(&cfg, &payload));
    if let Ok(db) = app.db() {
        let ts = now();
        match &res {
            Ok(msg) => {
                let _ = put(&db.conn, "azure_watermark", &payload.next_watermark);
                let _ = put(&db.conn, "last_azure_sync", &ts);
                let _ = put(&db.conn, "azure_sync_error", &String::new());
                let _ = put(
                    &db.conn,
                    "azure_sync_info",
                    &json!({
                        "at": ts,
                        "instance_id": payload.heartbeat.instance_id,
                        "server": cfg.server,
                        "database": cfg.database,
                        "summary": msg,
                    }),
                );
            }
            Err(e) => {
                let clean = trunc(e, 1024);
                let _ = put(&db.conn, "azure_sync_error", &clean);
            }
        }
    }
    res
}

pub fn start(app: &Arc<App>, manual: bool) -> R<String> {
    if app.demo {
        return Err("Azure SQL telemetry is disabled in Sample mode".into());
    }
    let cfg = app.db()?.config()?;
    if !manual && !enabled_for_cfg(&cfg) {
        return Ok("Azure SQL telemetry inactive".into());
    }
    if manual && !environment::azure_ready() {
        return Err("Configure DG_AZURE_SQL_SERVER, DG_AZURE_SQL_DATABASE, DG_AZURE_SQL_USER, and DG_AZURE_SQL_PASSWORD in .env first".into());
    }
    if app.azure_busy.swap(true, Ordering::AcqRel) {
        return if manual {
            Err("Azure SQL telemetry sync already in progress".into())
        } else {
            Ok("Azure SQL telemetry sync already in progress".into())
        };
    }
    let app_cl = Arc::clone(app);
    std::thread::spawn(move || {
        let result = sync_once(&app_cl);
        if manual {
            match &result {
                Ok(msg) => app_cl.event("Azure SQL", msg),
                Err(e) => app_cl.event("Azure SQL error", e),
            }
        }
        app_cl.azure_busy.store(false, Ordering::Release);
    });
    Ok("Requested Azure SQL telemetry push".into())
}

pub fn trigger_if_active(app: &Arc<App>) {
    if app.demo || app.azure_busy.load(Ordering::Acquire) {
        return;
    }
    let Ok(cfg) = app.db().and_then(|d| d.config()) else {
        return;
    };
    if enabled_for_cfg(&cfg) {
        let _ = start(app, false);
    }
}

pub fn run_cli(args: &[String]) -> R<bool> {
    match args.first().map(String::as_str) {
        Some("--azure-check") => {
            if args.len() != 1 {
                return Err("Use --azure-check alone".into());
            }
            println!("{}", check_connection()?);
            Ok(true)
        }
        Some("--azure-init-schema") => {
            if args.len() != 1 {
                return Err("Use --azure-init-schema alone".into());
            }
            init_schema()?;
            println!("Azure SQL ops schema initialized cleanly.");
            Ok(true)
        }
        Some("--azure-sync") => {
            let mut rest = &args[1..];
            let mut custom_root = None;
            while let Some((flag, tail)) = rest.split_first() {
                match flag.as_str() {
                    "--data"
                        if tail
                            .first()
                            .is_some_and(|v| !v.is_empty() && !v.starts_with("--")) =>
                    {
                        custom_root = Some(std::path::PathBuf::from(&tail[0]));
                        rest = &tail[1..];
                    }
                    _ => return Err("Use DeepGreen --azure-sync [--data PATH]".into()),
                }
            }
            let root = match custom_root {
                Some(p) => p,
                None => crate::default_root()?,
            };
            ops::ensure_dirs(&root)?;
            let app = Arc::new(App::new(root, false)?);
            let msg = sync_once(&app)?;
            println!("{msg}");
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        backtest::{self, BacktestConfig},
        engine::fixtures,
        Book, DEMO_START,
    };
    use rusqlite::params;
    use std::path::PathBuf;

    #[test]
    fn schema_sql_splits_into_valid_go_batches() {
        let batches = split_go_batches(SCHEMA_SQL);
        assert!(batches.len() >= 18);
        assert!(batches[0].contains("CREATE SCHEMA ops"));
        assert!(batches.iter().all(|b| !b.trim().eq_ignore_ascii_case("GO")));
    }

    #[test]
    fn demo_workspace_is_never_exported_to_azure() {
        let demo = App::new(PathBuf::new(), true).unwrap();
        assert!(collect_payload(&demo, None).is_err());
    }

    #[test]
    fn payload_includes_operations_telemetry_and_excludes_raw_collected_data() {
        let t = now();
        let mut app = App::new(PathBuf::new(), true).unwrap();
        app.demo = false;
        let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();

        // Populate operational records AND raw collected data that MUST be excluded.
        put(
            &db.conn,
            "config",
            &Settings {
                contact: "operator@example.org".into(),
                alpaca: true,
                edgar: true,
                archive: true,
                capture_quotes: true,
                azure_telemetry: true,
                ..Settings::initial()
            },
        )
        .unwrap();
        put(
            &db.conn,
            "book",
            &Book {
                cash: 48_500,
                high: 50_000,
                daily: -200,
                date: "2026-12-15".into(),
                busy: false,
                last_trade: t - 60,
                halted: false,
            },
        )
        .unwrap();
        put(
            &db.conn,
            "paper",
            &json!({
                "synced": t - 10,
                "account": {
                    "status": "ACTIVE",
                    "cash": "485.00",
                    "equity": "502.50",
                    "buying_power": "485.00",
                    "last_equity": "504.50",
                    "trading_blocked": false,
                    "account_blocked": false,
                    "options_trading_level": 2,
                    "options_approved_level": 2
                },
                "positions": [{
                    "symbol": "ALDR270116P00010000",
                    "asset_class": "us_option",
                    "qty": "1",
                    "side": "long",
                    "avg_entry_price": "0.09",
                    "market_value": "17.50",
                    "unrealized_pl": "8.50",
                    "current_price": "0.175"
                }],
                "orders": [{
                    "id": "ord-1",
                    "client_order_id": "dg-abc",
                    "submitted_at": "2026-12-15T15:00:00Z",
                    "symbol": "ALDR270116P00010000",
                    "qty": "1",
                    "side": "buy",
                    "status": "filled",
                    "filled_qty": "1",
                    "filled_avg_price": "0.09",
                    "filled_at": "2026-12-15T15:00:05Z",
                    "limit_price": "0.09",
                    "position_intent": "buy_to_open"
                }],
                "unresolved": [],
                "blocked": false,
                "clock": {"is_open": true}
            }),
        )
        .unwrap();
        db.conn
            .execute(
                "INSERT INTO orders(k,v) VALUES('ord-1', ?1)",
                [json!({"id":"ord-1","symbol":"ALDR270116P00010000","qty":"1","side":"buy","status":"filled"}).to_string()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO fills(k,v) VALUES('fill-1', ?1)",
                [json!({"id":"fill-1","order_id":"ord-1","transaction_time":"2026-12-15T15:00:05Z","symbol":"ALDR270116P00010000","price":"0.09","qty":"1","side":"buy","type":"fill"}).to_string()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO intents(cid,at,body,terminal) VALUES('dg-abc',?1,?2,1)",
                params![t - 30, json!({"symbol":"ALDR270116P00010000","side":"buy","limit_price":"0.09"}).to_string()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO equity_history(t,cash,equity) VALUES(?1, 48500, 50250)",
                [t - (t % 60)],
            )
            .unwrap();
        audit(&db.conn, t - 5, "Signals", "Signals [TFT] · 10 tickers · Sharpe=1.20").unwrap();
        archive_schema::mark(&db.conn, "Stock quotes", t - 12, None).unwrap();
        db.conn
            .execute("INSERT INTO missed_sessions VALUES('2026-12-14', ?1)", [t - 100])
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO briefs(t,v) VALUES(?1,?2)",
                params![
                    t - 8,
                    json!({
                        "kind":"daily","model":"qwen3:4b","model_digest":"sha256:m","prompt_hash":"sha256:p",
                        "mcp_tools":[],"report":{"summary":"Desk healthy","risk":"Low cash","next_test":"Verify fills"}
                    })
                    .to_string()
                ],
            )
            .unwrap();

        db.conn.execute("INSERT INTO briefs(t,v) VALUES(?1,?2)",
            params![t, json!({"kind":"experiment","report":{"summary":"Local proposal"}}).to_string()]
        ).unwrap();
        // Latest alpha output (allowed) + raw signal_history.inputs (MUST be excluded!)
        put(
            &db.conn,
            "latest_alpha",
            &json!({
                "as_of": t - 5,
                "models_used": ["tempus-tft"],
                "warnings": [],
                "portfolio": {
                    "net_exposure": 0.0,
                    "gross_exposure": 0.4,
                    "net_beta": 0.001,
                    "net_smb": 0.0,
                    "alpha_beta_corr": 0.0,
                    "expected_annual_return": 0.12,
                    "annual_volatility": 0.10,
                    "expected_sharpe": 1.20,
                    "covariance_method": "factor+idio",
                    "active_positions": 1,
                    "leftover_cash": 300.0
                },
                "assets": [{
                    "ticker": "AAPL",
                    "sector": "Technology",
                    "close": 225.0,
                    "r_hat_h": 0.015,
                    "sigma_pred_h": 0.02,
                    "ir": 0.75,
                    "ir_norm": 1.0,
                    "mkt_beta": 1.1,
                    "smb_exposure": -0.2,
                    "alpha_pure": 0.8,
                    "sigma_idio_daily": 0.012,
                    "bl_posterior_mu": 0.05,
                    "opt_weight": 0.15,
                    "target_dollars": 75.0,
                    "target_shares": 0.33,
                    "option_signal": 0.8
                }],
                "details": [{
                    "ticker": "AAPL",
                    "close": 225.0,
                    "tft_r_hat_h": 0.015,
                    "tft_sigma_h": 0.02,
                    "ensemble_r_hat_h": 0.015,
                    "ensemble_sigma_h": 0.02
                }]
            }),
        )
        .unwrap();
        db.conn
            .execute(
                "INSERT INTO signal_history VALUES(?1,?2)",
                params![
                    t - 5,
                    json!({"inputs":{"secret_raw_ohlcv_marker":"RAW_OHLCV_BAR_DO_NOT_PUSH","bars":[1,2,3]},"alpha":{}}).to_string()
                ],
            )
            .unwrap();

        // Raw collected data tables that MUST NEVER enter telemetry payload:
        db.conn
            .execute(
                "INSERT INTO filings VALUES('0000320193/0001-26-000001', ?1, ?2)",
                params![t - 40, json!({"marker":"RAW_FILING_METADATA_DO_NOT_PUSH"}).to_string()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO documents VALUES('0000320193/0001-26-000001','https://sec.gov/x','h1',?1,?1,?2)",
                params![t - 35, b"RAW_SEC_DOCUMENT_BYTES_DO_NOT_PUSH".to_vec()],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO samples VALUES('stock','AAPL',?1,?1,'iex','RAW_QUOTE_JSON_DO_NOT_PUSH','RAW_NORM_DO_NOT_PUSH')",
                [t - 20],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO quote_archive VALUES('AAPL','stock',?1,'RAW_QUOTE_ARCHIVE_DO_NOT_PUSH')",
                [t - 20],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO reviews VALUES('0000320193/0001-26-000001','ev1',1,?1,'RAW_REVIEW_PASSAGE_DO_NOT_PUSH')",
                [t - 10],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO document_meta VALUES('0000320193/0001-26-000001','sec_edgar','h1','0001-26-000001','2026-12-15',?1,?1,?1,?1,'https://sec.gov/x','RAW_ARCHIVE_PATH_DO_NOT_PUSH','RAW_AMEND_PARENT_DO_NOT_PUSH')",
                [t - 35],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO events VALUES('ev1',1,'RAW_MATTER_DO_NOT_PUSH','0000320193','0000320193:common','AAPL','legal','defendant','RAW_EVENT_TYPE_DO_NOT_PUSH','disclosed',1.0,2.0,'USD','cmp1','0000320193/0001-26-000001',0,10,'verified',?1,-0.5)",
                [t - 10],
            )
            .unwrap();
        db.conn
            .execute(
                "INSERT INTO features VALUES('0000320193:common','AAPL',?1,3,'signals','v1',?1,'{\"RAW_FEATURE_DO_NOT_PUSH\":1.0}','{\"legal\":false}')",
                [t - 5],
            )
            .unwrap();
        let mut fx = fixtures(DEMO_START);
        for row in &mut fx.rows {
            if let Some(q) = &mut row.option {
                q.feed = "indicative".into();
            }
        }
        db.save_batch(fx, DEMO_START).unwrap();
        let bt_rep = backtest::run_backtest(
            &backtest::BacktestDataset::example(),
            &BacktestConfig {
                random_controls: 10,
                bootstrap_iters: 10,
                ..Default::default()
            },
        )
        .unwrap();
        db.save_backtest_run(&bt_rep, t).unwrap();

        app.db = std::sync::Mutex::new(db);
        app.begin_progress("signals", "Scoring universe");
        app.update_progress("alpha-mvo", 1, 2, "AAPL");

        let payload = collect_payload(&app, Some("test-desk")).unwrap();
        let serialized = serde_json::to_string(&payload).unwrap();

        // Assert ongoing operations telemetry is captured
        assert_eq!(payload.heartbeat.instance_id, "test-desk");
        assert_eq!(payload.heartbeat.documents_count, 1);
        assert_eq!(payload.heartbeat.filings_count, 1);
        assert_eq!(payload.heartbeat.reviews_count, 1);
        assert!(payload.progress.as_ref().is_some_and(|p| p.phase == "alpha-mvo"));
        assert!(!payload.logs.is_empty());
        assert!(payload.paper_account.is_some());
        assert_eq!(payload.positions.len(), 1);
        assert_eq!(payload.equity_points.len(), 1);
        assert_eq!(payload.orders.len(), 1);
        assert_eq!(payload.fills.len(), 1);
        assert_eq!(payload.intents.len(), 1);
        assert_eq!(payload.signal_run.as_ref().unwrap().targets.len(), 1);
        assert_eq!(payload.coverage.len(), 1);
        assert_eq!(payload.missed_sessions.len(), 1);
        assert_eq!(payload.briefs.len(), 1);
        assert_eq!(payload.backtests.len(), 1);
        assert_eq!(payload.research_metrics.len(), 7);

        // Assert ZERO raw collected data or private contact/secrets leaked into payload
        for forbidden in [
            "RAW_OHLCV_BAR_DO_NOT_PUSH",
            "RAW_FILING_METADATA_DO_NOT_PUSH",
            "RAW_SEC_DOCUMENT_BYTES_DO_NOT_PUSH",
            "RAW_QUOTE_JSON_DO_NOT_PUSH",
            "RAW_NORM_DO_NOT_PUSH",
            "RAW_QUOTE_ARCHIVE_DO_NOT_PUSH",
            "RAW_REVIEW_PASSAGE_DO_NOT_PUSH",
            "RAW_ARCHIVE_PATH_DO_NOT_PUSH",
            "RAW_AMEND_PARENT_DO_NOT_PUSH",
            "RAW_MATTER_DO_NOT_PUSH",
            "RAW_EVENT_TYPE_DO_NOT_PUSH",
            "RAW_FEATURE_DO_NOT_PUSH",
            "Fictional example",
            "operator@example.org",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "Raw collected or private field leaked: {forbidden}"
            );
        }

        // Verify incremental watermark avoids resending unchanged slices
        put(&app.db().unwrap().conn, "azure_watermark", &payload.next_watermark).unwrap();
        let second = collect_payload(&app, Some("test-desk")).unwrap();
        assert!(second.logs.is_empty());
        assert!(second.paper_account.is_none());
        assert!(second.positions.is_empty());
        assert!(second.equity_points.is_empty());
        assert!(second.briefs.is_empty());
        assert!(second.orders.is_empty());
        assert!(second.fills.is_empty());
        assert!(second.signal_run.is_none());
        assert!(second.backtests.is_empty());
        assert!(second.research_metrics.is_empty());
    }
}
