//! Point-in-time historical replay, contract execution simulator, and Section 8 validation suite.
//! Simulated fills and intents live exclusively in research results and never touch Alpaca tables.
use crate::{
    calendar::{et_date, SessionCalendar, TradingSession},
    engine::{day, parse_date, symbol, Batch, FAMILIES, R},
    ops::digest,
    pricing::{evaluate_scenario, ScenarioInput},
    store::err,
};
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct BacktestConfig {
    pub starting_cash_cents: i64,
    pub cap_cents: i64,
    pub uncapped_cash_cents: i64,
    pub budget_pct: f64,
    pub reserve_cents: i64,
    pub max_open_positions: usize,
    pub hold_sessions: usize,
    pub min_exit_dte: i64,
    pub quote_freshness_secs: i64,
    pub approval_delay_secs: i64,
    pub spread_multiplier: f64,
    pub fee_cents_per_contract: i64,
    pub exercise_fee_cents: i64,
    pub daily_loss_limit_cents: i64,
    pub cash_floor_pct: i64,
    pub feed_filter: String,
    pub allow_partial_fills: bool,
    pub require_verified: bool,
    pub require_event_feature: bool,
    pub random_controls: usize,
    pub bootstrap_iters: usize,
    pub bootstrap_block_days: usize,
    pub walk_forward_train_days: i64,
    pub walk_forward_val_days: i64,
    pub walk_forward_test_days: i64,
    pub embargo_days: i64,
    pub research_expense_cents: i64,
    pub seed: u64,
    pub variants_tried: usize,
    pub eval_cutoff: Option<i64>,
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            starting_cash_cents: 50_000,
            cap_cents: 50_000,
            uncapped_cash_cents: 10_000_000,
            budget_pct: 0.02,
            reserve_cents: 100,
            max_open_positions: 1,
            hold_sessions: 3,
            min_exit_dte: 14,
            quote_freshness_secs: 5,
            approval_delay_secs: 0,
            spread_multiplier: 1.0,
            fee_cents_per_contract: 65,
            exercise_fee_cents: 0,
            daily_loss_limit_cents: -1000,
            cash_floor_pct: 94,
            feed_filter: "any".into(),
            allow_partial_fills: true,
            require_verified: true,
            require_event_feature: true,
            random_controls: 1000,
            bootstrap_iters: 1000,
            bootstrap_block_days: 5,
            walk_forward_train_days: 730,
            walk_forward_val_days: 90,
            walk_forward_test_days: 90,
            embargo_days: 3,
            research_expense_cents: 0,
            seed: 2027_0101,
            variants_tried: 1,
            eval_cutoff: None,
        }
    }
}

impl BacktestConfig {
    pub fn capped_entry_budget(&self, cash_cents: i64, equity_cents: i64) -> i64 {
        let capital = cash_cents.min(equity_cents).min(self.cap_cents);
        (capital as f64 * self.budget_pct).floor() as i64
    }

    pub fn validate(&self) -> R<()> {
        if !(100..=1_000_000_000).contains(&self.starting_cash_cents)
            || !(100..=1_000_000_000).contains(&self.cap_cents)
            || !(100..=1_000_000_000).contains(&self.uncapped_cash_cents)
            || !(0.001..=1.0).contains(&self.budget_pct)
            || !(0..=100_000).contains(&self.reserve_cents)
            || !(1..=50).contains(&self.max_open_positions)
            || !(1..=60).contains(&self.hold_sessions)
            || !(0..=90).contains(&self.min_exit_dte)
            || !(0..=86_400).contains(&self.quote_freshness_secs)
            || !(0..=86_400).contains(&self.approval_delay_secs)
            || !(1.0..=10.0).contains(&self.spread_multiplier)
            || !(0..=50_000).contains(&self.fee_cents_per_contract)
            || !(0..=50_000).contains(&self.exercise_fee_cents)
            || !(50..=100).contains(&self.cash_floor_pct)
            || !matches!(
                self.feed_filter.as_str(),
                "any" | "confirmed" | "indicative" | "synthetic"
            )
            || self.random_controls > 5000
            || self.bootstrap_iters > 5000
            || !(1..=60).contains(&self.bootstrap_block_days)
            || !(1..=3650).contains(&self.walk_forward_train_days)
            || !(1..=3650).contains(&self.walk_forward_val_days)
            || !(1..=3650).contains(&self.walk_forward_test_days)
            || !(0..=90).contains(&self.embargo_days)
            || self.research_expense_cents < 0
        {
            return Err("Invalid backtest configuration bounds".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IssuerMapping {
    pub issuer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cik: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_class: Option<String>,
    pub ticker: String,
    pub effective_from: i64,
    #[serde(default)]
    pub effective_to: Option<i64>,
    pub known_at: i64,
    #[serde(default)]
    pub sector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsidiaries: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_source: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SourceSpan {
    pub key: String,
    pub hash: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct CorporateAction {
    pub issuer_or_ticker: String,
    pub effective_at: i64,
    #[serde(default)]
    pub known_at: Option<i64>,
    pub kind: String,
    #[serde(default)]
    pub factor: Option<f64>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct EventVersion {
    pub event_id: String,
    #[serde(default)]
    pub matter_id: Option<String>,
    pub revision: i64,
    pub issuer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_id: Option<String>,
    pub ticker: String,
    pub family: String,
    #[serde(default)]
    pub sector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparator_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<SourceSpan>,
    pub event_at: i64,
    #[serde(default)]
    pub public_at: i64,
    #[serde(default)]
    pub first_seen_at: i64,
    #[serde(default)]
    pub parsed_at: i64,
    #[serde(default)]
    pub validated_at: i64,
    #[serde(default)]
    pub usable_at: Option<i64>,
    pub status: String,
    #[serde(default)]
    pub signal: Option<f64>,
    pub evidence: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HistoricalContractCandidate {
    #[serde(default)]
    pub symbol: Option<String>,
    pub expiry: String,
    pub strike: i64,
    pub right: String,
    pub bid: i64,
    pub ask: i64,
    pub delta: f64,
    pub size: i64,
    pub oi: i64,
    #[serde(default)]
    pub oi_date: Option<String>,
    pub standard: bool,
    pub feed: String,
    pub quote_at: i64,
    pub spot_at: i64,
    pub base_net: i64,
    pub stress_net: i64,
    #[serde(default)]
    pub iv: Option<f64>,
    #[serde(default)]
    pub multiplier: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HistoricalObservation {
    pub ticker: String,
    #[serde(default)]
    pub issuer_id: Option<String>,
    pub at: i64,
    #[serde(default)]
    pub event_at: Option<i64>,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub verified: Option<bool>,
    #[serde(default)]
    pub signals: Option<[Option<f64>; 6]>,
    #[serde(default)]
    pub sector: Option<String>,
    #[serde(default)]
    pub mkt_cap_usd: Option<f64>,
    #[serde(default)]
    pub adv20: Option<f64>,
    #[serde(default)]
    pub realized_vol: Option<f64>,
    #[serde(default)]
    pub models: BTreeMap<String, f64>,
    #[serde(default)]
    pub spot_close: Option<f64>,
    #[serde(default)]
    pub spot_at: Option<i64>,
    #[serde(default)]
    pub option: Option<HistoricalContractCandidate>,
    #[serde(default)]
    pub matter_ids: Vec<String>,
}

impl HistoricalStockQuote {
    fn available(&self) -> i64 {
        self.received_at.unwrap_or(self.at).max(self.at)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HistoricalStockQuote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_at: Option<i64>,
    pub ticker: String,
    #[serde(default)]
    pub issuer_id: Option<String>,
    pub at: i64,
    pub bid: f64,
    pub ask: f64,
    #[serde(default)]
    pub close: Option<f64>,
    #[serde(default)]
    pub total_return_factor: Option<f64>,
}

impl HistoricalOptionQuote {
    fn available(&self) -> i64 {
        self.received_at.unwrap_or(self.at).max(self.at)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HistoricalOptionQuote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_at: Option<i64>,
    pub symbol: String,
    pub underlying: String,
    #[serde(default)]
    pub issuer_id: Option<String>,
    pub expiry: String,
    pub strike: i64,
    pub right: String,
    pub at: i64,
    pub bid: i64,
    pub ask: i64,
    #[serde(default)]
    pub bid_size: i64,
    #[serde(default)]
    pub ask_size: i64,
    pub oi: i64,
    #[serde(default)]
    pub oi_date: Option<String>,
    #[serde(default)]
    pub delta: Option<f64>,
    #[serde(default)]
    pub iv: Option<f64>,
    pub standard: bool,
    pub feed: String,
    #[serde(default)]
    pub multiplier: Option<i64>,
    #[serde(default)]
    pub base_net: Option<i64>,
    #[serde(default)]
    pub stress_net: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct HistoricalOutcome {
    pub ticker: String,
    pub at: i64,
    pub known: i64,
    pub excess_bps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon_sessions: Option<usize>,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct BacktestDataset {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub calendar: Vec<TradingSession>,
    #[serde(default)]
    pub issuer_map: Vec<IssuerMapping>,
    #[serde(default)]
    pub corporate_actions: Vec<CorporateAction>,
    #[serde(default)]
    pub event_versions: Vec<EventVersion>,
    #[serde(default)]
    pub decisions: Vec<HistoricalObservation>,
    #[serde(default)]
    pub stock_quotes: Vec<HistoricalStockQuote>,
    #[serde(default)]
    pub option_quotes: Vec<HistoricalOptionQuote>,
    #[serde(default)]
    pub outcomes: Vec<HistoricalOutcome>,
}

impl BacktestDataset {
    pub fn from_batch(name: &str, batch: &Batch) -> Self {
        let decisions = batch
            .rows
            .iter()
            .map(|r| HistoricalObservation {
                ticker: r.ticker.clone(),
                issuer_id: Some(r.ticker.clone()),
                at: r.at,
                event_at: Some(r.event_at),
                evidence: Some(r.evidence.clone()),
                verified: Some(r.verified),
                signals: Some(r.signals),
                sector: None,
                mkt_cap_usd: None,
                adv20: None,
                realized_vol: None,
                models: BTreeMap::new(),
                spot_close: None,
                spot_at: r.option.as_ref().map(|q| q.spot_at),
                option: r.option.as_ref().map(|q| HistoricalContractCandidate {
                    symbol: None,
                    expiry: q.expiry.clone(),
                    strike: q.strike,
                    right: q.right.clone(),
                    bid: q.bid,
                    ask: q.ask,
                    delta: q.delta,
                    size: q.size,
                    oi: q.oi,
                    oi_date: None,
                    standard: q.standard,
                    feed: q.feed.clone(),
                    quote_at: q.quote_at,
                    spot_at: q.spot_at,
                    base_net: q.base_net,
                    stress_net: q.stress_net,
                    iv: None,
                    multiplier: Some(100),
                }),
                matter_ids: vec![],
            })
            .collect();
        let outcomes = batch
            .outcomes
            .iter()
            .map(|o| HistoricalOutcome {
                ticker: o.ticker.clone(),
                at: o.at,
                known: o.known,
                excess_bps: o.excess_bps,
                horizon_sessions: None,
            })
            .collect();
        Self {
            name: name.into(),
            notes: Some("Converted from Row/Outcome ledger".into()),
            decisions,
            outcomes,
            ..Default::default()
        }
    }

    pub fn validate(&self) -> R<()> {
        if self.decisions.len() + self.event_versions.len() == 0 {
            return Err("Backtest dataset requires decisions or event_versions".into());
        }
        for m in &self.issuer_map {
            if m.issuer_id.trim().is_empty()
                || m.security_id.as_deref().is_some_and(|s| s.trim().is_empty())
                || m.cik.as_deref().is_some_and(|s| s.trim().is_empty())
                || !symbol(&m.ticker)
                || m.known_at <= 0
            {
                return Err(format!("Invalid issuer mapping for {}", m.ticker));
            }
        }
        for e in &self.event_versions {
            if e.event_id.trim().is_empty()
                || e.issuer_id.trim().is_empty()
                || !symbol(&e.ticker)
                || family_index(&e.family).is_none()
                || e.evidence.trim().is_empty()
                || e.evidence.len() > 1400
                || e.signal.is_some_and(|x| !x.is_finite() || x.abs() > 1.0)
                || e.amount_min.is_some_and(|x| !x.is_finite())
                || e.amount_max.is_some_and(|x| !x.is_finite())
                || matches!((e.amount_min, e.amount_max), (Some(lo), Some(hi)) if lo > hi)
                || e.currency.as_deref().is_some_and(|c| c.trim().is_empty() || c.len() > 16)
            {
                return Err(format!("Invalid event version {}", e.event_id));
            }
        }
        for d in &self.decisions {
            if !symbol(&d.ticker)
                || d.at <= 0
                || d.signals
                    .iter()
                    .flatten()
                    .flatten()
                    .any(|x| !x.is_finite() || x.abs() > 1.0)
            {
                return Err(format!("Invalid observation for {}", d.ticker));
            }
            if let Some(q) = &d.option {
                let _ = parse_date(&q.expiry)?;
                if !matches!(q.right.as_str(), "put" | "call")
                    || !matches!(q.feed.as_str(), "confirmed" | "indicative" | "synthetic")
                    || q.strike <= 0
                    || q.bid < 0
                    || q.ask < 0
                {
                    return Err(format!("Invalid candidate option for {}", d.ticker));
                }
            }
        }
        for q in &self.option_quotes {
            let _ = parse_date(&q.expiry)?;
            if !symbol(&q.underlying)
                || !matches!(q.right.as_str(), "put" | "call")
                || !matches!(q.feed.as_str(), "confirmed" | "indicative" | "synthetic")
                || q.strike <= 0
                || q.bid < 0
                || q.ask < 0
            {
                return Err(format!("Invalid option quote {}", q.symbol));
            }
        }
        Ok(())
    }

    /// Rich deterministic sample dataset covering all Section 3-8 features:
    /// point-in-time event versions, withdrawal revision, ticker rename, corporate action,
    /// $10-capped vs uncapped contracts, unfilled limit on delay, partial fill, IV crush,
    /// early-close session, and post-cutoff records for chronology verification.
    pub fn example() -> Self {
        let cal = SessionCalendar::default();
        // Start Monday 2026-10-12 at 10:15 ET for 16 trading sessions
        let mut sessions = Vec::new();
        let mut cursor = NaiveDate::from_ymd_opt(2026, 10, 12).unwrap();
        while sessions.len() < 16 {
            if cal.is_trading_day(cursor) {
                sessions.push(cursor);
            }
            cursor += Duration::days(1);
        }
        let session_ts = |idx: usize, secs_et: i64| -> i64 {
            crate::calendar::utc_from_et(sessions[idx], secs_et)
        };
        let t_open = 10 * 3600 + 15 * 60; // 10:15 ET decision clock

        let tickers = [
            ("ALDR", "ISS-ALDR", "Financial", 10.0),
            ("BRIK", "ISS-BRIK", "Industrial", 22.0),
            ("CRST", "ISS-CRST", "Technology", 18.0),
            ("DUNE", "ISS-DUNE", "Healthcare", 14.0),
            ("ELMS", "ISS-ELMS", "Consumer", 12.0),
            ("FARO", "ISS-FARO", "Financial", 15.0),
            ("GLEN", "ISS-GLEN", "Technology", 26.0),
            ("OLDR", "ISS-RENAME", "Industrial", 16.0),
            ("IVYR", "ISS-IVYR", "Healthcare", 11.0),
            ("JNPRX", "ISS-JNPRX", "Financial", 9.5),
            ("KEST", "ISS-KEST", "Consumer", 13.0),
            ("LARK", "ISS-LARK", "Technology", 19.0),
        ];

        let mut issuer_map = vec![];
        for &(tkr, iss, sec, _) in &tickers {
            issuer_map.push(IssuerMapping {
                issuer_id: iss.into(),
                ticker: tkr.into(),
                effective_from: session_ts(0, 0) - 86400 * 30,
                effective_to: if iss == "ISS-RENAME" {
                    Some(session_ts(6, 0))
                } else {
                    None
                },
                known_at: session_ts(0, 0) - 86400 * 30,
                sector: Some(sec.into()),
                ..Default::default()
            });
        }
        // Ticker rename OLDR -> NEWR known at session 6
        issuer_map.push(IssuerMapping {
            issuer_id: "ISS-RENAME".into(),
            ticker: "NEWR".into(),
            effective_from: session_ts(6, 0),
            effective_to: None,
            known_at: session_ts(6, 0),
            sector: Some("Industrial".into()),
            ..Default::default()
        });

        let corporate_actions = vec![CorporateAction {
            issuer_or_ticker: "ISS-KEST".into(),
            effective_at: session_ts(5, 0),
            known_at: Some(session_ts(4, 36000)),
            kind: "adjusted_option".into(),
            factor: Some(1.0),
            note: "Special distribution adjusts deliverable".into(),
        }];

        let mut event_versions = vec![];
        let mut decisions = vec![];
        let mut stock_quotes = vec![];
        let mut option_quotes = vec![];
        let mut outcomes = vec![];

        // Build stock quote history across all 16 sessions (entry & +3 sessions exit prices)
        for (i, &(tkr, iss, _, base_px)) in tickers.iter().enumerate() {
            for (d_idx, _) in sessions.iter().enumerate() {
                let active_tkr = if iss == "ISS-RENAME" && d_idx >= 6 {
                    "NEWR"
                } else {
                    tkr
                };
                let t = session_ts(d_idx, t_open);
                // Deterministic pseudo-return correlated slightly with issuer polarity
                let drift = match i % 4 {
                    0 => -0.008, // negative cases
                    1 => 0.009,  // positive cases
                    2 => -0.004,
                    _ => 0.004,
                };
                let wave = ((d_idx as f64 * 1.7 + i as f64 * 2.3).sin()) * 0.012;
                let px = (base_px * (1.0 + drift * (d_idx as f64 / 3.0) + wave)).max(2.0);
                stock_quotes.push(HistoricalStockQuote {
                    received_at: None,
                    ticker: active_tkr.into(),
                    issuer_id: Some(iss.into()),
                    at: t,
                    bid: (px * 100.0 - 1.0).round() / 100.0,
                    ask: (px * 100.0 + 1.0).round() / 100.0,
                    close: Some((px * 100.0).round() / 100.0),
                    total_return_factor: Some(1.0),
                });
                // Also add quote right after decision and at +60s for execution checks
                stock_quotes.push(HistoricalStockQuote {
                    received_at: None,
                    ticker: active_tkr.into(),
                    issuer_id: Some(iss.into()),
                    at: t + 60,
                    bid: (px * 100.0 - 1.0).round() / 100.0,
                    ask: (px * 100.0 + 1.0).round() / 100.0,
                    close: Some((px * 100.0).round() / 100.0),
                    total_return_factor: Some(1.0),
                });
            }
        }

        // Decision sessions 0..=11 (leave 12..=15 for 3-session exits & outcome observation)
        for d_idx in 0..=11usize {
            let t = session_ts(d_idx, t_open);
            let exit_t = session_ts(d_idx + 3, t_open);
            let exp_date = (sessions[d_idx] + Duration::days(42)).to_string();
            let oi_date = sessions[d_idx].to_string();

            for (i, &(tkr, iss, sec, base_px)) in tickers.iter().enumerate() {
                let active_tkr = if iss == "ISS-RENAME" && d_idx >= 6 {
                    "NEWR"
                } else {
                    tkr
                };
                let polarity = match i % 4 {
                    0 => -0.65,
                    1 => 0.70,
                    2 => -0.35,
                    _ => 0.30,
                };
                let noise = ((d_idx as f64 * 3.1 + i as f64 * 5.7).sin()) * 0.15;
                let sig = (polarity + noise).clamp(-0.95, 0.95);
                let tft_sig = (polarity * 0.6 - noise * 0.5).clamp(-0.95, 0.95);

                // Emit versioned events for selected firms
                if (i + d_idx) % 2 == 0 {
                    let ev_id = format!("EV-{iss}-{d_idx}");
                    let matter_id = format!("MAT-{iss}-{}", d_idx / 4);
                    let fam = FAMILIES[i % 5].to_lowercase();
                    event_versions.push(EventVersion {
                        event_id: ev_id.clone(),
                        matter_id: Some(matter_id.clone()),
                        revision: 1,
                        issuer_id: iss.into(),
                        ticker: active_tkr.into(),
                        family: fam.clone(),
                        sector: Some(sec.into()),
                        event_at: t - 3600,
                        public_at: t - 1800,
                        first_seen_at: t - 1200,
                        parsed_at: t - 600,
                        validated_at: t - 300,
                        usable_at: None,
                        status: "verified".into(),
                        signal: Some(sig),
                        evidence: format!("Sample {fam} filing disclosure for {active_tkr} session {d_idx}"),
                        ..Default::default()
                    });
                    // Demonstrate withdrawal revision on one observation before decision
                    if d_idx == 2 && i == 2 {
                        event_versions.push(EventVersion {
                            event_id: ev_id,
                            matter_id: Some(matter_id),
                            revision: 2,
                            issuer_id: iss.into(),
                            ticker: active_tkr.into(),
                            family: fam,
                            sector: Some(sec.into()),
                            event_at: t - 3600,
                            public_at: t - 1800,
                            first_seen_at: t - 1200,
                            parsed_at: t - 600,
                            validated_at: t - 60,
                            usable_at: None,
                            status: "withdrawn".into(),
                            signal: Some(sig),
                            evidence: "Withdrawn duplicate filing".into(),
                            ..Default::default()
                        });
                    }
                    // Demonstrate post-cutoff revision on d_idx==4 that MUST NOT affect d_idx==4
                    if d_idx == 4 && i == 0 {
                        event_versions.push(EventVersion {
                            event_id: format!("EV-{iss}-{d_idx}"),
                            matter_id: Some(format!("MAT-{iss}-1")),
                            revision: 2,
                            issuer_id: iss.into(),
                            ticker: active_tkr.into(),
                            family: FAMILIES[i % 5].to_lowercase(),
                            sector: Some(sec.into()),
                            event_at: t - 3600,
                            public_at: t + 7200,
                            first_seen_at: t + 7200,
                            parsed_at: t + 7300,
                            validated_at: t + 7400,
                            usable_at: None,
                            status: "withdrawn".into(),
                            signal: Some(0.0),
                            evidence: "Later revision discovered after decision time".into(),
                            ..Default::default()
                        });
                    }
                }

                let mut models = BTreeMap::new();
                models.insert("tft".into(), tft_sig);
                models.insert("kronos".into(), (polarity * 0.55 + noise * 0.2).clamp(-1.0, 1.0));
                models.insert("chronos".into(), (polarity * 0.45).clamp(-1.0, 1.0));

                decisions.push(HistoricalObservation {
                    ticker: active_tkr.into(),
                    issuer_id: Some(iss.into()),
                    at: t,
                    event_at: Some(t - 3600),
                    evidence: Some(format!("Panel decision {active_tkr} session {d_idx}")),
                    verified: Some(i != 6), // GLEN left unverified as a review-gate case
                    signals: Some([None, None, None, None, None, Some(tft_sig)]),
                    sector: Some(sec.into()),
                    mkt_cap_usd: Some(400_000_000.0 + (i as f64) * 150_000_000.0),
                    adv20: Some(1_200_000.0),
                    realized_vol: Some(0.28 + (i % 3) as f64 * 0.08),
                    models,
                    spot_close: Some(base_px),
                    spot_at: Some(t),
                    option: None,
                    matter_ids: vec![format!("MAT-{iss}-{}", d_idx / 4)],
                });

                // Option chains: mix of $0.08/$0.09 (affordable under $500) and $0.46/$0.49 (uncapped only)
                let is_call = polarity > 0.0;
                let right = if is_call { "call" } else { "put" };
                let delta = if is_call { 0.42 } else { -0.42 };
                let affordable_tier = i == 0 && d_idx % 8 == 0;
                let (entry_bid, entry_ask) = if affordable_tier { (8, 9) } else { (46, 49) };
                let strike_cents = (base_px * 100.0).round() as i64;
                let exp_naive = parse_date(&exp_date).unwrap();
                let occ_sym = format!(
                    "{}{}{}{:08}",
                    active_tkr,
                    exp_naive.format("%y%m%d"),
                    if is_call { "C" } else { "P" },
                    strike_cents * 10
                );
                let (base_net, stress_net) = if i == 11 {
                    (25, -5) // fails weak-edge stress check
                } else if affordable_tier {
                    (85, 20)
                } else {
                    (180, 115)
                };

                // Entry quote
                option_quotes.push(HistoricalOptionQuote {
                    received_at: None,
                    symbol: occ_sym.clone(),
                    underlying: active_tkr.into(),
                    issuer_id: Some(iss.into()),
                    expiry: exp_date.clone(),
                    strike: strike_cents,
                    right: right.into(),
                    at: t,
                    bid: entry_bid,
                    ask: entry_ask,
                    bid_size: 4,
                    ask_size: if i == 3 { 1 } else { 3 },
                    oi: if i == 9 { 45 } else { 320 }, // JNPRX fails OI < 100
                    oi_date: Some(oi_date.clone()),
                    delta: Some(delta),
                    iv: Some(0.40),
                    standard: true,
                    feed: "indicative".into(),
                    multiplier: Some(100),
                    base_net: Some(base_net),
                    stress_net: Some(stress_net),
                });

                // Quote 60s later for approval-delay sensitivity (make d_idx==3 ask jump for limit-miss test)
                option_quotes.push(HistoricalOptionQuote {
                    received_at: None,
                    symbol: occ_sym.clone(),
                    underlying: active_tkr.into(),
                    issuer_id: Some(iss.into()),
                    expiry: exp_date.clone(),
                    strike: strike_cents,
                    right: right.into(),
                    at: t + 60,
                    bid: entry_bid,
                    ask: if d_idx == 3 || (d_idx == 0 && i == 2) { entry_ask + 2 } else { entry_ask },
                    bid_size: 4,
                    ask_size: 2,
                    oi: if i == 9 { 45 } else { 320 },
                    oi_date: Some(oi_date.clone()),
                    delta: Some(delta),
                    iv: Some(0.40),
                    standard: true,
                    feed: "indicative".into(),
                    multiplier: Some(100),
                    base_net: Some(base_net),
                    stress_net: Some(stress_net),
                });

                // Exit quote at +3 trading sessions (simulate wins, losses, IV crush, and one missing exit retry)
                let pnl_shift = match (d_idx + i) % 5 {
                    0 => 5,
                    1 => 4,
                    2 => -3,
                    3 => 7,
                    _ => -2,
                };
                let exit_bid = (entry_bid + pnl_shift).max(1);
                let exit_ask = exit_bid + 4;
                let miss_first_exit = d_idx == 4 && i == 0;
                if !miss_first_exit {
                    option_quotes.push(HistoricalOptionQuote {
                        received_at: None,
                        symbol: occ_sym.clone(),
                        underlying: active_tkr.into(),
                        issuer_id: Some(iss.into()),
                        expiry: exp_date.clone(),
                        strike: strike_cents,
                        right: right.into(),
                        at: exit_t,
                        bid: exit_bid,
                        ask: exit_ask,
                        bid_size: 3,
                        ask_size: 3,
                        oi: 310,
                        oi_date: Some(sessions[d_idx + 3].to_string()),
                        delta: Some(delta),
                        iv: Some(if pnl_shift < 0 { 0.24 } else { 0.39 }),
                        standard: true,
                        feed: "indicative".into(),
                        multiplier: Some(100),
                        base_net: None,
                        stress_net: None,
                    });
                }
                // Delayed retry exit quote (+1 trading day)
                if d_idx + 4 < sessions.len() {
                    option_quotes.push(HistoricalOptionQuote {
                        received_at: None,
                        symbol: occ_sym,
                        underlying: active_tkr.into(),
                        issuer_id: Some(iss.into()),
                        expiry: exp_date.clone(),
                        strike: strike_cents,
                        right: right.into(),
                        at: session_ts(d_idx + 4, t_open),
                        bid: (exit_bid - 1).max(1),
                        ask: exit_bid + 3,
                        bid_size: 3,
                        ask_size: 3,
                        oi: 300,
                        oi_date: Some(sessions[d_idx + 4].to_string()),
                        delta: Some(delta),
                        iv: Some(0.36),
                        standard: true,
                        feed: "indicative".into(),
                        multiplier: Some(100),
                        base_net: None,
                        stress_net: None,
                    });
                }

                // Realized 3-session peer-relative outcome (bps)
                let realized_bps = polarity * 95.0 + ((i as f64 * 11.3 + d_idx as f64 * 7.1).sin()) * 40.0;
                outcomes.push(HistoricalOutcome {
                    ticker: active_tkr.into(),
                    at: t,
                    known: exit_t,
                    excess_bps: (realized_bps * 10.0).round() / 10.0,
                    horizon_sessions: None,
                });
            }
        }

        Self {
            name: "DeepGreen Sample Historical Study (16 sessions · 12 issuers)".into(),
            notes: Some("Fictional point-in-time study exercising versioned events, ticker rename, corporate action exclusion, $500 cap vs uncapped ledger, and Section 8 validation.".into()),
            calendar: vec![],
            issuer_map,
            corporate_actions,
            event_versions,
            decisions,
            stock_quotes,
            option_quotes,
            outcomes,
        }
    }
}

pub fn family_index(s: &str) -> Option<usize> {
    match s.trim().to_ascii_lowercase().as_str() {
        "0" | "legal" => Some(0),
        "1" | "earnings" => Some(1),
        "2" | "footnotes" => Some(2),
        "3" | "insiders" => Some(3),
        "4" | "bdc" => Some(4),
        "5" | "forecast" => Some(5),
        _ => None,
    }
}

// ---------- Output Types ----------

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ConversionFunnel {
    pub total_observations: usize,
    pub verified_with_event: usize,
    pub optionable: usize,
    pub liquid: usize,
    pub positive_edge: usize,
    pub affordable: usize,
    pub risk_eligible: usize,
    pub attempted_entries: usize,
    pub filled_entries: usize,
    pub partial_fills: usize,
    pub unfilled_limits: usize,
    pub missing_quotes: usize,
    pub unfilled_exits: usize,
    pub expired_itm: usize,
    pub expired_worthless: usize,
    pub corporate_action_exits: usize,
    pub rejections_by_reason: BTreeMap<String, usize>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct SimTrade {
    pub seq: usize,
    pub ticker: String,
    pub issuer_id: String,
    pub option_symbol: String,
    pub right: String,
    pub strike_cents: i64,
    pub expiry: String,
    pub feed: String,
    pub sector: String,
    pub matter_ids: Vec<String>,
    pub decision_at: i64,
    pub entry_at: i64,
    pub target_exit_at: i64,
    pub exit_at: Option<i64>,
    pub contracts: i64,
    pub entry_ask_cents: i64,
    pub exit_bid_cents: i64,
    pub entry_debit_cents: i64,
    pub exit_proceeds_cents: i64,
    pub fees_cents: i64,
    pub gross_pnl_cents: i64,
    pub net_pnl_cents: i64,
    pub hold_sessions_target: usize,
    pub early_close_adjusted: bool,
    pub dst_shift_secs: i64,
    pub status: String,
    pub exit_reason: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct EquityPoint {
    pub at: i64,
    pub cash_cents: i64,
    pub equity_cents: i64,
    pub open_positions: usize,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct PortfolioLedgerSummary {
    pub label: String,
    pub capped: bool,
    pub starting_cash_cents: i64,
    pub ending_cash_cents: i64,
    pub ending_equity_cents: i64,
    pub gross_pnl_cents: i64,
    pub net_pnl_cents: i64,
    pub total_return_pct: f64,
    pub total_fees_cents: i64,
    pub total_premium_deployed_cents: i64,
    pub premium_loss_cents: i64,
    pub max_drawdown_cents: i64,
    pub max_drawdown_pct: f64,
    pub idle_cash_pct: f64,
    pub trade_count: usize,
    pub wins: usize,
    pub losses: usize,
    pub win_rate: f64,
    pub profit_factor: Option<f64>,
    pub sharpe_per_trade: Option<f64>,
    pub funnel: ConversionFunnel,
    pub trades: Vec<SimTrade>,
    pub equity_curve: Vec<EquityPoint>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ModelComparisonRow {
    pub name: String,
    pub observations: usize,
    pub matched_outcomes: usize,
    pub ic_dates: usize,
    pub mean_ic: Option<f64>,
    pub spread_dates: usize,
    pub mean_spread_bps: Option<f64>,
    pub coverage_pct: f64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WalkForwardFold {
    pub fold: usize,
    pub train_start: String,
    pub train_end: String,
    pub val_start: String,
    pub test_start: String,
    pub test_end: String,
    pub train_obs: usize,
    pub purged_obs: usize,
    pub embargoed_obs: usize,
    pub val_obs: usize,
    pub test_obs: usize,
    pub test_mean_ic: Option<f64>,
    pub test_mean_spread_bps: Option<f64>,
    pub test_capped_net_cents: i64,
    pub test_uncapped_net_cents: i64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct WalkForwardSummary {
    pub adaptive_windows: bool,
    pub note: String,
    pub folds: Vec<WalkForwardFold>,
    pub pooled_oos_ic: Option<f64>,
    pub pooled_oos_spread_bps: Option<f64>,
    pub pooled_oos_capped_net_cents: i64,
    pub pooled_oos_uncapped_net_cents: i64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct BootstrapInterval {
    pub metric: String,
    pub mean: Option<f64>,
    pub p02_5: Option<f64>,
    pub p05: Option<f64>,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub p97_5: Option<f64>,
    pub ci95_includes_zero: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct RandomControlSummary {
    pub iterations: usize,
    pub seed: u64,
    pub capped_actual_net_cents: i64,
    pub capped_ctrl_mean_cents: Option<f64>,
    pub capped_ctrl_median_cents: Option<f64>,
    pub capped_ctrl_p05_cents: Option<f64>,
    pub capped_ctrl_p95_cents: Option<f64>,
    pub capped_percentile: Option<f64>,
    pub capped_p_value: Option<f64>,
    pub uncapped_actual_net_cents: i64,
    pub uncapped_ctrl_mean_cents: Option<f64>,
    pub uncapped_ctrl_median_cents: Option<f64>,
    pub uncapped_ctrl_p05_cents: Option<f64>,
    pub uncapped_ctrl_p95_cents: Option<f64>,
    pub uncapped_percentile: Option<f64>,
    pub uncapped_p_value: Option<f64>,
    pub equal_weight_universe_bps: Option<f64>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ConcentrationSummary {
    pub top1_issuer_share_pct: f64,
    pub top5_issuer_share_pct: f64,
    pub top_matter_share_pct: f64,
    pub issuer_hhi: f64,
    pub ex_top5_capped_net_cents: i64,
    pub ex_top5_uncapped_net_cents: i64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct SensitivityRow {
    pub label: String,
    pub delay_secs: i64,
    pub spread_multiplier: f64,
    pub capped_net_cents: i64,
    pub uncapped_net_cents: i64,
    pub capped_fills: usize,
    pub uncapped_fills: usize,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ChronologyCheck {
    pub passed: bool,
    pub cutoff: i64,
    pub prefix_hash: String,
    pub full_prefix_hash: String,
    pub checked_decisions: usize,
    pub checked_intents: usize,
    pub mismatches: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct BacktestReport {
    pub id: String,
    pub dataset_name: String,
    pub created_at: i64,
    pub eval_cutoff: i64,
    pub config: BacktestConfig,
    pub quarantined_events: usize,
    pub resolved_decisions: usize,
    pub underlying_research: Value,
    pub model_comparison: Vec<ModelComparisonRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub horizon_10_comparison: Vec<ModelComparisonRow>,
    pub uncapped_ledger: PortfolioLedgerSummary,
    pub capped_ledger: PortfolioLedgerSummary,
    pub walk_forward: WalkForwardSummary,
    pub random_controls: RandomControlSummary,
    pub bootstrap: Vec<BootstrapInterval>,
    pub concentration_capped: ConcentrationSummary,
    pub concentration_uncapped: ConcentrationSummary,
    pub sensitivity: Vec<SensitivityRow>,
    pub chronology: ChronologyCheck,
    pub research_expense_cents: i64,
    pub combined_capped_net_cents: i64,
    pub combined_uncapped_net_cents: i64,
    pub warnings: Vec<String>,
}

// ---------- Deterministic PRNG & Stats Helpers ----------

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e3779b97f4a7c15 } else { seed })
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn usize_below(&mut self, n: usize) -> usize {
        if n <= 1 {
            0
        } else {
            (self.next_u64() % (n as u64)) as usize
        }
    }
}

fn ranks(x: &[f64]) -> Vec<f64> {
    let mut keys: Vec<usize> = (0..x.len()).collect();
    keys.sort_by(|&i, &j| x[i].total_cmp(&x[j]));
    let mut out = vec![0.0; x.len()];
    let mut i = 0;
    while i < x.len() {
        let mut j = i + 1;
        while j < x.len() && x[keys[j]] == x[keys[i]] {
            j += 1;
        }
        for &k in &keys[i..j] {
            out[k] = (i + j - 1) as f64 / 2.0;
        }
        i = j;
    }
    out
}

fn spearman(x: &[f64], y: &[f64]) -> Option<f64> {
    if x.len() < 3 || x.len() != y.len() {
        return None;
    }
    let (a, b) = (ranks(x), ranks(y));
    let mean = (a.len() - 1) as f64 / 2.0;
    let (mut s, mut l, mut r) = (0.0, 0.0, 0.0);
    for (v, w) in a.iter().zip(b.iter()) {
        s += (v - mean) * (w - mean);
        l += (v - mean).powi(2);
        r += (w - mean).powi(2);
    }
    (l * r > 0.0).then(|| s / (l * r).sqrt())
}

fn mean_opt(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

fn quantile_sorted(sorted: &[f64], q: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let pos = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] * (1.0 - frac) + sorted[hi] * frac)
}

/// Section 5 parity helper: cross-sectional OLS/ridge residualization of `y` on `X` (intercept added).
#[allow(dead_code)]
pub fn residualize_cross_section(y: &[f64], exposures: &[Vec<f64>], ridge: f64) -> R<Vec<f64>> {
    let n = y.len();
    if n < 3 || exposures.len() != n {
        return Err("Cross-sectional regression needs at least 3 aligned rows".into());
    }
    let p = exposures.first().map_or(0, Vec::len);
    let cols = p + 1;
    if exposures.iter().any(|r| r.len() != p) {
        return Err("Inconsistent factor column count".into());
    }
    let mut xtx = vec![vec![0.0; cols]; cols];
    let mut xty = vec![0.0; cols];
    for i in 0..n {
        let mut row = Vec::with_capacity(cols);
        row.push(1.0);
        row.extend_from_slice(&exposures[i]);
        for j in 0..cols {
            xty[j] += row[j] * y[i];
            for k in 0..cols {
                xtx[j][k] += row[j] * row[k];
            }
        }
    }
    for j in 1..cols {
        xtx[j][j] += ridge.max(1e-8);
    }
    xtx[0][0] += 1e-10;
    // Gaussian elimination with partial pivoting
    let mut aug = vec![vec![0.0; cols + 1]; cols];
    for j in 0..cols {
        aug[j][..cols].copy_from_slice(&xtx[j]);
        aug[j][cols] = xty[j];
    }
    for col in 0..cols {
        let mut piv = col;
        for r in (col + 1)..cols {
            if aug[r][col].abs() > aug[piv][col].abs() {
                piv = r;
            }
        }
        aug.swap(col, piv);
        let div = aug[col][col];
        if div.abs() < 1e-12 {
            return Err("Singular factor exposure matrix".into());
        }
        for c in col..=cols {
            aug[col][c] /= div;
        }
        for r in 0..cols {
            if r == col {
                continue;
            }
            let f = aug[r][col];
            for c in col..=cols {
                aug[r][c] -= f * aug[col][c];
            }
        }
    }
    let beta: Vec<f64> = aug.iter().map(|r| r[cols]).collect();
    let mut residuals = Vec::with_capacity(n);
    for i in 0..n {
        let mut hat = beta[0];
        for j in 0..p {
            hat += beta[j + 1] * exposures[i][j];
        }
        residuals.push(y[i] - hat);
    }
    Ok(residuals)
}

// ---------- Point-in-Time Resolution ----------

#[derive(Clone, Serialize, Deserialize, Debug)]
struct ResolvedDecision {
    ticker: String,
    issuer_id: String,
    at: i64,
    event_at: i64,
    evidence: String,
    verified: bool,
    signals: [Option<f64>; 6],
    sector: String,
    mkt_cap_usd: Option<f64>,
    realized_vol: Option<f64>,
    models: BTreeMap<String, f64>,
    spot_close: Option<f64>,
    spot_at: Option<i64>,
    attached_option: Option<HistoricalContractCandidate>,
    matter_ids: Vec<String>,
}

impl ResolvedDecision {
    fn score(&self) -> f64 {
        let vals: Vec<f64> = self.signals.iter().flatten().copied().collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    }
    fn has_event_feature(&self) -> bool {
        self.signals.iter().take(5).flatten().count() > 0
    }
}

fn event_usable_at(e: &EventVersion) -> Option<i64> {
    if e.status == "quarantined"
        || e.public_at <= 0
        || e.first_seen_at <= 0
        || e.parsed_at <= 0
        || e.validated_at <= 0
    {
        return None;
    }
    let derived = e
        .public_at
        .max(e.first_seen_at)
        .max(e.parsed_at)
        .max(e.validated_at);
    match e.usable_at {
        Some(u) if u >= derived => Some(u),
        Some(_) => None,
        None => Some(derived),
    }
}

fn resolve_issuer_at(
    issuer_or_ticker: &str,
    map: &[IssuerMapping],
    at: i64,
) -> (String, String, Option<String>) {
    let valid: Vec<&IssuerMapping> = map
        .iter()
        .filter(|m| {
            m.known_at <= at
                && m.effective_from <= at
                && m.effective_to.is_none_or(|end| at < end)
        })
        .collect();
    if let Some(m) = valid
        .iter()
        .find(|m| m.issuer_id == issuer_or_ticker || m.ticker == issuer_or_ticker)
    {
        return (m.issuer_id.clone(), m.ticker.clone(), m.sector.clone());
    }
    (issuer_or_ticker.to_string(), issuer_or_ticker.to_string(), None)
}

fn build_resolved_timeline(
    dataset: &BacktestDataset,
    cutoff: i64,
) -> (Vec<ResolvedDecision>, usize) {
    let mut quarantined_ids = BTreeSet::new();
    let mut valid_events = vec![];
    for e in &dataset.event_versions {
        if let Some(u) = event_usable_at(e) {
            if u <= cutoff {
                valid_events.push((u, e));
            }
        } else {
            quarantined_ids.insert(e.event_id.clone());
        }
    }

    let mut timestamps = BTreeSet::new();
    for d in &dataset.decisions {
        if d.at <= cutoff {
            timestamps.insert(d.at);
        }
    }
    if timestamps.is_empty() {
        for &(u, _) in &valid_events {
            timestamps.insert(u);
        }
    }

    let mut by_ts: BTreeMap<i64, Vec<&HistoricalObservation>> = BTreeMap::new();
    for d in &dataset.decisions {
        if d.at <= cutoff {
            by_ts.entry(d.at).or_default().push(d);
        }
    }

    let mut out = vec![];
    for &t in &timestamps {
        // Section 3 exact SQL pattern: group by (issuer_id, event_id),
        // take latest (usable_at DESC, revision DESC), then check status == 'verified'.
        // Exclude prior-decision events older than the 48-hour event freshness window.
        let mut latest: BTreeMap<(String, String), (i64, i64, &EventVersion)> = BTreeMap::new();
        for &(u, ev) in &valid_events {
            if u > t {
                continue;
            }
            let key = (ev.issuer_id.clone(), ev.event_id.clone());
            match latest.get(&key) {
                Some(&(prev_u, prev_rev, _)) if (prev_u, prev_rev) > (u, ev.revision) => {}
                _ => {
                    latest.insert(key, (u, ev.revision, ev));
                }
            }
        }

        // Group verified active events by issuer_id
        let mut issuer_events: BTreeMap<String, Vec<&EventVersion>> = BTreeMap::new();
        for (u, _, ev) in latest.values() {
            if ev.status == "verified"
                && t - u <= 172_800
                && ev.event_at <= t
                && t.saturating_sub(ev.event_at) <= 172800
            {
                issuer_events
                    .entry(ev.issuer_id.clone())
                    .or_default()
                    .push(*ev);
            }
        }

        let mut seen_issuers = BTreeSet::new();
        if let Some(obs_list) = by_ts.get(&t) {
            for obs in obs_list {
                let raw_id = obs.issuer_id.as_deref().unwrap_or(&obs.ticker);
                let (iss_id, mapped_tkr, mapped_sec) =
                    resolve_issuer_at(raw_id, &dataset.issuer_map, t);
                seen_issuers.insert(iss_id.clone());

                let mut signals = obs.signals.unwrap_or([None; 6]);
                let mut event_at = obs.event_at.unwrap_or(t);
                let mut evidence = obs.evidence.clone().unwrap_or_default();
                let mut verified = obs.verified.unwrap_or(false);
                let mut matters: BTreeSet<String> = obs.matter_ids.iter().cloned().collect();
                let mut ev_sector = None;

                if let Some(evs) = issuer_events.get(&iss_id) {
                    let mut fam_buckets: [Vec<f64>; 6] = Default::default();
                    let mut newest_ev = i64::MIN;
                    let mut ev_texts = vec![];
                    for ev in evs {
                        if let Some(fi) = family_index(&ev.family) {
                            if let Some(s) = ev.signal {
                                fam_buckets[fi].push(s);
                            }
                        }
                        if let Some(m) = &ev.matter_id {
                            matters.insert(m.clone());
                        }
                        newest_ev = newest_ev.max(ev.event_at);
                        ev_texts.push(ev.evidence.as_str());
                        if ev_sector.is_none() {
                            ev_sector = ev.sector.clone();
                        }
                    }
                    for fi in 0..6 {
                        if signals[fi].is_none() && !fam_buckets[fi].is_empty() {
                            let m = fam_buckets[fi].iter().sum::<f64>() / fam_buckets[fi].len() as f64;
                            signals[fi] = Some(m.clamp(-1.0, 1.0));
                        }
                    }
                    if obs.event_at.is_none() && newest_ev > i64::MIN {
                        event_at = newest_ev;
                    }
                    if evidence.trim().is_empty() && !ev_texts.is_empty() {
                        evidence = ev_texts.join(" | ").chars().take(1400).collect();
                    }
                    if obs.verified.is_none() {
                        verified = true;
                    }
                }
                if evidence.trim().is_empty() {
                    evidence = format!("Observation {mapped_tkr} at {t}");
                }
                let ticker = if obs.ticker != mapped_tkr && mapped_tkr != raw_id {
                    mapped_tkr
                } else {
                    obs.ticker.clone()
                };
                out.push(ResolvedDecision {
                    ticker,
                    issuer_id: iss_id,
                    at: t,
                    event_at,
                    evidence,
                    verified,
                    signals,
                    sector: obs
                        .sector
                        .clone()
                        .or(ev_sector)
                        .or(mapped_sec)
                        .unwrap_or_else(|| "Unclassified".into()),
                    mkt_cap_usd: obs.mkt_cap_usd,
                    realized_vol: obs.realized_vol,
                    models: obs.models.clone(),
                    spot_close: obs.spot_close,
                    spot_at: obs.spot_at,
                    attached_option: obs.option.clone(),
                    matter_ids: matters.into_iter().collect(),
                });
            }
        }

        // Emit any verified event-driven decisions not already represented in `decisions`
        for (iss_id, evs) in issuer_events {
            if seen_issuers.contains(&iss_id) {
                continue;
            }
            let (_, ticker, mapped_sec) = resolve_issuer_at(&iss_id, &dataset.issuer_map, t);
            let mut signals = [None; 6];
            let mut fam_buckets: [Vec<f64>; 6] = Default::default();
            let mut newest_ev = 0;
            let mut matters = BTreeSet::new();
            let mut ev_texts = vec![];
            let mut ev_sec = None;
            for ev in evs {
                if let Some(fi) = family_index(&ev.family) {
                    if let Some(s) = ev.signal {
                        fam_buckets[fi].push(s);
                    }
                }
                if let Some(m) = &ev.matter_id {
                    matters.insert(m.clone());
                }
                newest_ev = newest_ev.max(ev.event_at);
                ev_texts.push(ev.evidence.as_str());
                if ev_sec.is_none() {
                    ev_sec = ev.sector.clone();
                }
            }
            for fi in 0..6 {
                if !fam_buckets[fi].is_empty() {
                    signals[fi] = Some(
                        (fam_buckets[fi].iter().sum::<f64>() / fam_buckets[fi].len() as f64)
                            .clamp(-1.0, 1.0),
                    );
                }
            }
            out.push(ResolvedDecision {
                ticker,
                issuer_id: iss_id,
                at: t,
                event_at: newest_ev,
                evidence: ev_texts.join(" | ").chars().take(1400).collect(),
                verified: true,
                signals,
                sector: ev_sec.or(mapped_sec).unwrap_or_else(|| "Unclassified".into()),
                mkt_cap_usd: None,
                realized_vol: None,
                models: BTreeMap::new(),
                spot_close: None,
                spot_at: None,
                attached_option: None,
                matter_ids: matters.into_iter().collect(),
            });
        }
    }
    out.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.ticker.cmp(&b.ticker)));
    populate_causal_baselines(dataset, &mut out, cutoff);
    (out, quarantined_ids.len())
}

/// Derive strictly causal Section 4B / Section 5 baselines (`gap_only`, `sector_momentum`)
/// from stock quotes with `at <= d.at` and `available() <= d.at <= cutoff`. Never overwrites pre-supplied keys.
fn populate_causal_baselines(
    dataset: &BacktestDataset,
    decisions: &mut [ResolvedDecision],
    cutoff: i64,
) {
    if dataset.stock_quotes.is_empty() || decisions.is_empty() {
        return;
    }
    let mut quotes_by_issuer: BTreeMap<String, Vec<(i64, i64, f64)>> = BTreeMap::new();
    for q in &dataset.stock_quotes {
        let avail = q.available();
        if avail > cutoff {
            continue;
        }
        let px = if q.bid > 0.0 && q.ask >= q.bid {
            Some(0.5 * (q.bid + q.ask))
        } else {
            q.close
        }
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|p| p * q.total_return_factor.unwrap_or(1.0));
        let Some(p) = px else { continue };
        let raw = q.issuer_id.as_deref().unwrap_or(&q.ticker);
        let (iss, _, _) = resolve_issuer_at(raw, &dataset.issuer_map, q.at);
        quotes_by_issuer.entry(iss).or_default().push((q.at, avail, p));
    }
    for v in quotes_by_issuer.values_mut() {
        v.sort_by_key(|x| (x.0, x.1));
    }

    let mut ts_indices: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (idx, d) in decisions.iter().enumerate() {
        ts_indices.entry(d.at).or_default().push(idx);
    }
    for (t, idxs) in ts_indices {
        let mut trail_rets: Vec<Option<f64>> = Vec::with_capacity(idxs.len());
        for &idx in &idxs {
            let d = &mut decisions[idx];
            let d_day = et_date(t);
            let mut gap_val = None;
            let mut trail_val = None;
            if let Some(qs) = quotes_by_issuer.get(&d.issuer_id) {
                let causal: Vec<(i64, f64)> = qs
                    .iter()
                    .filter(|(qt, avail, _)| *qt <= t && *avail <= t)
                    .map(|(qt, _, p)| (*qt, *p))
                    .collect();
                let latest_same_day = causal.iter().rev().find(|(qt, _)| et_date(*qt) == d_day);
                let prev_day = causal.iter().rev().find(|(qt, _)| et_date(*qt) < d_day);
                if let (Some((_, cur_px)), Some((_, prev_px))) = (latest_same_day, prev_day) {
                    if *prev_px > 0.0 {
                        gap_val = Some((cur_px / prev_px - 1.0).clamp(-1.0, 1.0));
                    }
                }
                if let (Some((cur_qt, cur_px)), Some((base_qt, base_px))) = (
                    causal.last(),
                    causal
                        .iter()
                        .find(|(qt, _)| *qt >= t - 14 * 86400 && et_date(*qt) < d_day),
                ) {
                    if *base_px > 0.0 && *cur_qt > *base_qt {
                        trail_val = Some((cur_px / base_px - 1.0).clamp(-1.0, 1.0));
                    }
                }
            }
            if let Some(g) = gap_val {
                d.models.entry("gap_only".into()).or_insert(g);
            }
            trail_rets.push(trail_val);
        }

        // Cross-sectional leave-one-out sector momentum baseline
        for (pos, &idx) in idxs.iter().enumerate() {
            if decisions[idx].models.contains_key("sector_momentum") {
                continue;
            }
            let sec = &decisions[idx].sector;
            let mut same_sec = Vec::new();
            let mut all_peers = Vec::new();
            for (o_pos, &o_idx) in idxs.iter().enumerate() {
                if o_pos == pos {
                    continue;
                }
                if let Some(r) = trail_rets[o_pos] {
                    if &decisions[o_idx].sector == sec {
                        same_sec.push(r);
                    }
                    all_peers.push(r);
                }
            }
            let pool = if same_sec.len() >= 2 { same_sec } else { all_peers };
            if let Some(m) = mean_opt(&pool) {
                decisions[idx].models.insert("sector_momentum".into(), m);
            }
        }
    }
}

// ---------- Outcomes & Underlying Research ----------

fn compute_outcomes_map(
    dataset: &BacktestDataset,
    decisions: &[ResolvedDecision],
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    eval_cutoff: i64,
) -> BTreeMap<(String, i64), (i64, f64)> {
    compute_outcomes_map_for_horizon(dataset, decisions, calendar, cfg.hold_sessions, eval_cutoff)
}

fn compute_outcomes_map_for_horizon(
    dataset: &BacktestDataset,
    decisions: &[ResolvedDecision],
    calendar: &SessionCalendar,
    hold_sessions: usize,
    eval_cutoff: i64,
) -> BTreeMap<(String, i64), (i64, f64)> {
    let mut out = BTreeMap::new();
    // 1. Supplied outcomes with known <= eval_cutoff (indexed by both ticker and issuer_id)
    for o in &dataset.outcomes {
        if o.horizon_sessions.unwrap_or(3) == hold_sessions
            && o.known > o.at
            && o.known <= eval_cutoff
            && o.excess_bps.is_finite()
        {
            let (iss, _, _) = resolve_issuer_at(&o.ticker, &dataset.issuer_map, o.at);
            out.insert((iss, o.at), (o.known, o.excess_bps));
        }
    }
    if dataset.stock_quotes.is_empty() {
        return out;
    }

    // Prospective labels require the original peer basket and action checks.
    // Never substitute a later quote for a missed collector measurement.
    if dataset.stock_quotes.iter().all(|q| q.received_at.is_some()) {
        return out;
    }
    // 2. Fallback to stock_quotes when outcomes are not pre-supplied
    let mut quotes_by_issuer: BTreeMap<String, Vec<&HistoricalStockQuote>> = BTreeMap::new();
    for q in &dataset.stock_quotes {
        if q.received_at.is_none() && q.available() <= eval_cutoff {
            let raw = q.issuer_id.as_deref().unwrap_or(&q.ticker);
            let (iss, _, _) = resolve_issuer_at(raw, &dataset.issuer_map, q.at);
            quotes_by_issuer.entry(iss).or_default().push(q);
        }
    }
    for qs in quotes_by_issuer.values_mut() {
        qs.sort_by_key(|q| q.at);
    }

    let stock_px = |q: &HistoricalStockQuote| -> Option<f64> {
        let mid = if q.bid > 0.0 && q.ask >= q.bid {
            Some(0.5 * (q.bid + q.ask))
        } else {
            q.close
        };
        mid.filter(|v| v.is_finite() && *v > 0.0)
            .map(|p| p * q.total_return_factor.unwrap_or(1.0))
    };

    let mut by_ts: BTreeMap<i64, Vec<&ResolvedDecision>> = BTreeMap::new();
    for d in decisions {
        by_ts.entry(d.at).or_default().push(d);
    }
    for (t, group) in by_ts {
        let mut raw_rets: BTreeMap<String, (i64, f64, &str)> = BTreeMap::new();
        for d in &group {
            let Some(qs) = quotes_by_issuer.get(&d.issuer_id) else {
                continue;
            };
            // First tradable quote strictly AFTER decision timestamp `t`
            let Some(entry_q) = qs.iter().find(|q| q.at > t) else {
                continue;
            };
            let Some(target) = calendar.target_exit(entry_q.at, hold_sessions) else {
                continue;
            };
            let Some(exit_q) = qs.iter().find(|q| q.at >= target.target_utc) else {
                continue;
            };
            if exit_q.at > eval_cutoff {
                continue;
            }
            if let (Some(p0), Some(p1)) = (stock_px(entry_q), stock_px(exit_q)) {
                raw_rets.insert(d.issuer_id.clone(), (exit_q.at, p1 / p0 - 1.0, &d.sector));
            }
        }
        for (iss, (known, ret, sec)) in &raw_rets {
            if out.contains_key(&(iss.clone(), t)) {
                continue;
            }
            let same_sector: Vec<f64> = raw_rets
                .iter()
                .filter(|(k, (_, _, s))| *k != iss && *s == *sec)
                .map(|(_, (_, r, _))| *r)
                .collect();
            let peer_pool: Vec<f64> = if same_sector.len() >= 2 {
                same_sector
            } else {
                raw_rets
                    .iter()
                    .filter(|(k, _)| *k != iss)
                    .map(|(_, (_, r, _))| *r)
                    .collect()
            };
            let peer = mean_opt(&peer_pool).unwrap_or(0.0);
            out.insert((iss.clone(), t), (*known, (ret - peer) * 10_000.0));
        }
    }
    out
}

fn eval_score_series(
    decisions: &[ResolvedDecision],
    outcomes: &BTreeMap<(String, i64), (i64, f64)>,
    score_fn: impl Fn(&ResolvedDecision) -> Option<f64>,
) -> (usize, usize, Vec<(NaiveDate, f64)>, Vec<(NaiveDate, f64)>) {
    let mut days: BTreeMap<NaiveDate, BTreeMap<String, (f64, Option<f64>)>> = BTreeMap::new();
    let mut eligible = 0usize;
    let mut matched = 0usize;
    // First verified observation per issuer per UTC date
    for d in decisions {
        if !d.verified {
            continue;
        }
        let date = day(d.at);
        let entry = days.entry(date).or_default();
        if entry.contains_key(&d.issuer_id) {
            continue;
        }
        if let Some(s) = score_fn(d) {
            eligible += 1;
            let y = outcomes.get(&(d.issuer_id.clone(), d.at)).map(|v| v.1);
            if y.is_some() {
                matched += 1;
            }
            entry.insert(d.issuer_id.clone(), (s, y));
        }
    }
    let mut daily_ics = vec![];
    let mut daily_spreads = vec![];
    for (date, map) in days {
        let mut paired: Vec<(f64, f64)> = map
            .values()
            .filter_map(|(s, y)| y.map(|yy| (*s, yy)))
            .collect();
        let (xs, ys): (Vec<_>, Vec<_>) = paired.iter().copied().unzip();
        if let Some(c) = spearman(&xs, &ys) {
            daily_ics.push((date, c));
        }
        if paired.len() >= 5 {
            paired.sort_by(|a, b| a.0.total_cmp(&b.0));
            let k = paired.len() / 5;
            let lo = paired[k - 1].0;
            let hi = paired[paired.len() - k].0;
            if lo < hi {
                let top = mean_opt(
                    &paired
                        .iter()
                        .filter(|p| p.0 >= hi)
                        .map(|p| p.1)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let bot = mean_opt(
                    &paired
                        .iter()
                        .filter(|p| p.0 <= lo)
                        .map(|p| p.1)
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                daily_spreads.push((date, top - bot));
            }
        }
    }
    (eligible, matched, daily_ics, daily_spreads)
}

fn build_underlying_and_models(
    decisions: &[ResolvedDecision],
    outcomes: &BTreeMap<(String, i64), (i64, f64)>,
) -> (Value, Vec<ModelComparisonRow>, Vec<(NaiveDate, f64)>, Vec<(NaiveDate, f64)>) {
    let mut tests = vec![];
    let mut comp_ics = vec![];
    let mut comp_spreads = vec![];
    let verified_days: BTreeSet<NaiveDate> =
        decisions.iter().filter(|d| d.verified).map(|d| day(d.at)).collect();

    for j in 0..7 {
        let (elig, n, ics, spreads) = eval_score_series(decisions, outcomes, |d| {
            if j == 6 {
                d.signals.iter().any(Option::is_some).then(|| d.score())
            } else {
                d.signals[j]
            }
        });
        let ic_vals: Vec<f64> = ics.iter().map(|v| v.1).collect();
        let sp_vals: Vec<f64> = spreads.iter().map(|v| v.1).collect();
        if j == 6 {
            comp_ics = ics;
            comp_spreads = spreads;
        }
        tests.push(json!({
            "name": FAMILIES.get(j).unwrap_or(&"Composite"),
            "eligible": elig,
            "n": n,
            "dates": ic_vals.len(),
            "ic": mean_opt(&ic_vals),
            "spread": mean_opt(&sp_vals),
            "spread_dates": sp_vals.len()
        }));
    }
    let research = json!({
        "tests": tests,
        "rows": decisions.len(),
        "dates": verified_days.len()
    });

    let mut models = vec![];
    let total_verified = decisions.iter().filter(|d| d.verified).count().max(1);
    let mut push_model = |name: &str, f: &dyn Fn(&ResolvedDecision) -> Option<f64>| {
        let (elig, matched, ics, spreads) = eval_score_series(decisions, outcomes, f);
        let ic_vals: Vec<f64> = ics.iter().map(|v| v.1).collect();
        let sp_vals: Vec<f64> = spreads.iter().map(|v| v.1).collect();
        models.push(ModelComparisonRow {
            name: name.to_string(),
            observations: elig,
            matched_outcomes: matched,
            ic_dates: ic_vals.len(),
            mean_ic: mean_opt(&ic_vals),
            spread_dates: sp_vals.len(),
            mean_spread_bps: mean_opt(&sp_vals),
            coverage_pct: (elig as f64 / total_verified as f64) * 100.0,
        });
    };

    push_model("Composite (all 6)", &|d| {
        d.signals.iter().any(Option::is_some).then(|| d.score())
    });
    push_model("Event-only (0..5)", &|d| {
        let vals: Vec<f64> = d.signals.iter().take(5).flatten().copied().collect();
        (!vals.is_empty()).then(|| vals.iter().sum::<f64>() / vals.len() as f64)
    });
    push_model("Zero baseline", &|_| Some(0.0));
    push_model("Gap-only baseline", &|d| d.models.get("gap_only").copied());
    push_model("Sector momentum baseline", &|d| {
        d.models.get("sector_momentum").copied()
    });
    for (idx, fam) in FAMILIES.iter().enumerate() {
        push_model(fam, &|d| d.signals[idx]);
    }
    let mut custom_names = BTreeSet::new();
    for d in decisions {
        for k in d.models.keys() {
            if !matches!(k.as_str(), "gap_only" | "sector_momentum") {
                custom_names.insert(k.clone());
            }
        }
    }
    for name in custom_names {
        let key = name.clone();
        push_model(&format!("Model: {name}"), &|d| d.models.get(&key).copied());
    }
    (research, models, comp_ics, comp_spreads)
}

// ---------- Contract Selection & Execution Replay ----------

#[derive(Clone, Debug)]
struct SelectedOption {
    symbol: String,
    expiry: String,
    right: String,
    strike_cents: i64,
    bid: i64,
    ask: i64,
    ask_size: i64,
    delta: f64,
    oi: i64,
    standard: bool,
    feed: String,
    multiplier: i64,
    base_net: i64,
    stress_net: i64,
    quote_at: i64,
    spot_at: i64,
}

pub(crate) fn build_occ_symbol(ticker: &str, expiry: &str, right: &str, strike: i64) -> R<String> {
    if !ticker.bytes().all(|b| b.is_ascii_uppercase()) || ticker.len() > 6 || strike > 9_999_999 {
        return Err("Only simple standard US option roots supported".into());
    }
    let exp = parse_date(expiry)?;
    Ok(format!(
        "{}{}{}{:08}",
        ticker,
        exp.format("%y%m%d"),
        if right == "put" { "P" } else { "C" },
        strike * 10
    ))
}

fn has_known_corporate_action(
    actions: &[CorporateAction],
    issuer_id: &str,
    ticker: &str,
    at: i64,
    target_exit_utc: i64,
) -> bool {
    actions.iter().any(|a| {
        let known = a.known_at.unwrap_or(a.effective_at);
        (a.issuer_or_ticker == issuer_id || a.issuer_or_ticker == ticker)
            && known <= at
            && a.effective_at >= at - 86400
            && a.effective_at <= target_exit_utc
            && matches!(
                a.kind.as_str(),
                "adjusted_option" | "delisting" | "merger" | "split"
            )
    })
}

fn compute_quote_scenario_nets(
    right: &str,
    spot: f64,
    strike_cents: i64,
    entry_days: u32,
    exit_days: u32,
    bid_cents: i64,
    ask_cents: i64,
    iv: Option<f64>,
    score: f64,
    fees_cents: i64,
) -> Option<(i64, i64)> {
    let sign = if right == "call" { 1.0 } else { -1.0 };
    let move_pct = (score.abs() * 0.04).max(0.02);
    let exit_spot = spot * (1.0 + sign * move_pct);
    let res = evaluate_scenario(&ScenarioInput {
        right: right.into(),
        entry_spot: spot,
        exit_spot,
        strike: strike_cents as f64 / 100.0,
        entry_days,
        exit_days,
        rate: 0.04,
        entry_bid: bid_cents as f64 / 100.0,
        entry_ask: ask_cents as f64 / 100.0,
        entry_iv: iv,
        iv_shock: 0.10,
        spread_multiplier: 2.0,
        contracts: 1,
        multiplier: 100,
        fees_cents,
        steps: 60,
    })
    .ok()?;
    Some((res.base_net_cents, res.stress_net_cents))
}

#[allow(clippy::too_many_arguments)]
fn select_contract_for_decision(
    d: &ResolvedDecision,
    option_quotes: &[&HistoricalOptionQuote],
    actions: &[CorporateAction],
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    latest_spot: Option<(f64, i64)>,
) -> Result<SelectedOption, &'static str> {
    let mut candidates: Vec<SelectedOption> = vec![];
    let target_exit = calendar
        .target_exit(d.at, cfg.hold_sessions)
        .map_or(d.at + (cfg.hold_sessions as i64) * 86400, |te| te.target_utc);

    if has_known_corporate_action(actions, &d.issuer_id, &d.ticker, d.at, target_exit) {
        return Err("Corporate action");
    }

    let spot_info = d
        .spot_close
        .map(|s| (s, d.spot_at.unwrap_or(d.at)))
        .or(latest_spot);

    // Future archive rows must not disable a decision's attached quote.
    let mut latest_by_sym: BTreeMap<&str, &HistoricalOptionQuote> = BTreeMap::new();
    for q in option_quotes {
        if q.available() <= d.at && d.at - q.at <= cfg.quote_freshness_secs {
            match latest_by_sym.get(q.symbol.as_str()) {
                Some(prev) if prev.at >= q.at => {}
                _ => {
                    latest_by_sym.insert(q.symbol.as_str(), q);
                }
            }
        }
    }
    if !latest_by_sym.is_empty() {
        for q in latest_by_sym.values() {
            if q.received_at.is_some()
                && (spot_info.is_none_or(|(_, at)| at.abs_diff(q.at) > 2)
                    || !crate::market::oi_current(q, d.at)
                    || q.bid_size <= 0)
            {
                continue;
            }
            let spot_at = spot_info.map_or(q.at, |v| v.1);
            candidates.push(SelectedOption {
                symbol: q.symbol.clone(),
                expiry: q.expiry.clone(),
                right: q.right.clone(),
                strike_cents: q.strike,
                bid: q.bid,
                ask: q.ask,
                ask_size: q.ask_size,
                delta: q.delta.unwrap_or(0.0),
                oi: q.oi,
                standard: q.standard,
                feed: q.feed.clone(),
                multiplier: q.multiplier.unwrap_or(100),
                base_net: q.base_net.unwrap_or(i64::MIN),
                stress_net: q.stress_net.unwrap_or(i64::MIN),
                quote_at: q.at,
                spot_at,
            });
        }
    } else if let Some(q) = &d.attached_option {
        let sym = q.symbol.clone().unwrap_or_else(|| {
            build_occ_symbol(&d.ticker, &q.expiry, &q.right, q.strike).unwrap_or_default()
        });
        candidates.push(SelectedOption {
            symbol: sym,
            expiry: q.expiry.clone(),
            right: q.right.clone(),
            strike_cents: q.strike,
            bid: q.bid,
            ask: q.ask,
            ask_size: q.size,
            delta: q.delta,
            oi: q.oi,
            standard: q.standard,
            feed: q.feed.clone(),
            multiplier: q.multiplier.unwrap_or(100),
            base_net: q.base_net,
            stress_net: q.stress_net,
            quote_at: q.quote_at,
            spot_at: q.spot_at,
        });
    }

    if candidates.is_empty() {
        return Err("Study only");
    }

    // Track most specific rejection reason if no contract passes
    let mut best_valid: Option<SelectedOption> = None;
    let mut last_reason: &'static str = "Check quote";
    let d_day = day(d.at);
    let exit_day = et_date(target_exit);

    for c in candidates {
        let feed_ok = match cfg.feed_filter.as_str() {
            "any" => true,
            f => c.feed == f,
        };
        if !feed_ok
            || !c.standard
            || c.multiplier != 100
            || !(0..=cfg.quote_freshness_secs).contains(&(d.at - c.quote_at))
            || !(0..=cfg.quote_freshness_secs).contains(&(d.at - c.spot_at))
            || (c.quote_at - c.spot_at).abs()
                > if cfg.quote_freshness_secs <= 5 {
                    2
                } else {
                    cfg.quote_freshness_secs
                }
        {
            last_reason = "Check quote";
            continue;
        }
        let Ok(exp) = parse_date(&c.expiry) else {
            last_reason = "Maturity";
            continue;
        };
        let dte = (exp - d_day).num_days();
        let exit_dte = (exp - exit_day).num_days();
        if !(30..=60).contains(&dte) || exit_dte < cfg.min_exit_dte {
            last_reason = "Maturity";
            continue;
        }
        if c.oi < 100
            || c.bid <= 0
            || c.ask <= c.bid
            || c.ask_size <= 0
            || c.ask - c.bid > 5
            || 200 * (c.ask - c.bid) > 15 * (c.ask + c.bid)
        {
            last_reason = "Liquidity";
            continue;
        }
        if !(0.30..=0.60).contains(&c.delta.abs())
            || (c.right == "put") != (c.delta < 0.0)
            || d.score() * c.delta <= 0.0
        {
            last_reason = "Direction";
            continue;
        }
        let better = match &best_valid {
            None => true,
            Some(prev) => {
                let sp_new = c.ask - c.bid;
                let sp_old = prev.ask - prev.bid;
                let d_new = (c.delta.abs() - 0.45).abs();
                let d_old = (prev.delta.abs() - 0.45).abs();
                let m_new = (dte - 45).abs();
                let m_old = (parse_date(&prev.expiry).unwrap() - d_day).num_days() - 45;
                (sp_new, d_new, m_new, &c.symbol)
                    < (sp_old, d_old, m_old.abs(), &prev.symbol)
            }
        };
        if better {
            best_valid = Some(c);
        }
    }

    if let Some(mut best) = best_valid {
        if best.base_net == i64::MIN || best.stress_net == i64::MIN {
            let (b, s) = if let (Some((spot, _)), Ok(exp)) = (spot_info, parse_date(&best.expiry)) {
                let dte = (exp - d_day).num_days().max(1) as u32;
                let exit_dte = dte.saturating_sub(cfg.hold_sessions as u32);
                compute_quote_scenario_nets(
                    &best.right,
                    spot,
                    best.strike_cents,
                    dte,
                    exit_dte,
                    best.bid,
                    best.ask,
                    None,
                    d.score(),
                    cfg.fee_cents_per_contract * 2,
                )
                .unwrap_or((0, 0))
            } else {
                (0, 0)
            };
            if best.base_net == i64::MIN {
                best.base_net = b;
            }
            if best.stress_net == i64::MIN {
                best.stress_net = s;
            }
        }
        Ok(best)
    } else {
        Err(last_reason)
    }
}

#[derive(Clone)]
struct OpenPosition {
    seq: usize,
    ticker: String,
    issuer_id: String,
    symbol: String,
    right: String,
    strike_cents: i64,
    expiry: String,
    expiry_date: NaiveDate,
    feed: String,
    sector: String,
    matter_ids: Vec<String>,
    decision_at: i64,
    entry_at: i64,
    target_exit_at: i64,
    early_close_adjusted: bool,
    dst_shift_secs: i64,
    contracts: i64,
    multiplier: i64,
    entry_ask_cents: i64,
    entry_debit_cents: i64,
    entry_fee_cents: i64,
    last_bid_cents: i64,
}

#[derive(Clone, Serialize)]
struct SimIntent {
    decision_at: i64,
    exec_at: i64,
    ticker: String,
    issuer_id: String,
    symbol: String,
    side: String,
    limit_cents: i64,
    contracts: i64,
}

struct LedgerSimOut {
    summary: PortfolioLedgerSummary,
    intents: Vec<SimIntent>,
    entry_slots: Vec<(i64, String, Option<f64>, i64)>, // (entry_at, sector, vol, cap_budget)
}

fn adjusted_bid_ask(bid: i64, ask: i64, mult: f64) -> (i64, i64) {
    if (mult - 1.0).abs() < 1e-9 {
        return (bid, ask);
    }
    let mid = 0.5 * (bid + ask) as f64;
    let half = 0.5 * (ask - bid) as f64 * mult;
    let adj_bid = (mid - half).floor().max(0.0) as i64;
    let adj_ask = (mid + half).ceil().max(adj_bid as f64 + 1.0) as i64;
    (adj_bid, adj_ask)
}

#[allow(clippy::too_many_arguments)]
fn simulate_ledger(
    decisions: &[ResolvedDecision],
    dataset: &BacktestDataset,
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    capped: bool,
    eval_cutoff: i64,
) -> LedgerSimOut {
    let start_cash = if capped {
        cfg.starting_cash_cents
    } else {
        cfg.uncapped_cash_cents
    };
    let mut cash = start_cash;
    let mut high_water = start_cash;
    let mut daily_pnl: i64 = 0;
    let mut daily_date = None;
    let mut active_issuers_today = BTreeSet::new();
    let mut missed_exits_today = BTreeSet::new();
    let mut pending: BTreeMap<i64, Vec<(&ResolvedDecision, SelectedOption, i64)>> =
        BTreeMap::new();

    let mut stock_by_issuer: BTreeMap<String, Vec<&HistoricalStockQuote>> = BTreeMap::new();
    for q in &dataset.stock_quotes {
        if q.available() <= eval_cutoff {
            let raw = q.issuer_id.as_deref().unwrap_or(&q.ticker);
            let (iss, _, _) = resolve_issuer_at(raw, &dataset.issuer_map, q.at);
            stock_by_issuer.entry(iss).or_default().push(q);
        }
    }
    for v in stock_by_issuer.values_mut() {
        v.sort_by_key(|x| x.at);
    }

    let mut opt_by_issuer: BTreeMap<String, Vec<&HistoricalOptionQuote>> = BTreeMap::new();
    let mut opt_by_sym: BTreeMap<String, Vec<&HistoricalOptionQuote>> = BTreeMap::new();
    for q in &dataset.option_quotes {
        if q.available() <= eval_cutoff {
            let raw = q.issuer_id.as_deref().unwrap_or(&q.underlying);
            let (iss, _, _) = resolve_issuer_at(raw, &dataset.issuer_map, q.at);
            opt_by_issuer.entry(iss).or_default().push(q);
            opt_by_sym.entry(q.symbol.clone()).or_default().push(q);
        }
    }
    for v in opt_by_issuer.values_mut() {
        v.sort_by_key(|x| x.at);
    }
    for v in opt_by_sym.values_mut() {
        v.sort_by_key(|x| x.at);
    }

    let mut by_ts: BTreeMap<i64, Vec<&ResolvedDecision>> = BTreeMap::new();
    for d in decisions {
        if d.at <= eval_cutoff {
            by_ts.entry(d.at).or_default().push(d);
        }
    }
    let mut all_events_ts: BTreeSet<i64> = by_ts.keys().copied().collect();
    for q in &dataset.option_quotes {
        if q.available() <= eval_cutoff {
            all_events_ts.insert(q.available());
        }
    }

    let mut funnel = ConversionFunnel {
        total_observations: 0,
        verified_with_event: 0,
        optionable: 0,
        liquid: 0,
        positive_edge: 0,
        affordable: 0,
        risk_eligible: 0,
        attempted_entries: 0,
        filled_entries: 0,
        partial_fills: 0,
        unfilled_limits: 0,
        missing_quotes: 0,
        unfilled_exits: 0,
        expired_itm: 0,
        expired_worthless: 0,
        corporate_action_exits: 0,
        rejections_by_reason: BTreeMap::new(),
    };
    let mut record_rej = |reason: &str| {
        *funnel
            .rejections_by_reason
            .entry(reason.to_string())
            .or_insert(0) += 1;
    };

    let mut open_positions: Vec<OpenPosition> = vec![];
    let mut trades: Vec<SimTrade> = vec![];
    let mut intents: Vec<SimIntent> = vec![];
    let mut entry_slots = vec![];
    let mut equity_curve: Vec<EquityPoint> = vec![];
    let mut total_fees: i64 = 0;
    let mut total_premium: i64 = 0;
    let mut premium_loss: i64 = 0;
    let mut max_dd_cents: i64 = 0;
    let mut max_dd_pct: f64 = 0.0;
    let mut idle_cash_sum: f64 = 0.0;
    let mut eq_samples: usize = 0;
    let mut seq = 0usize;

    while let Some(t) = all_events_ts.pop_first() {
        let prior_trades = trades.len();
        let cur_day = Some(day(t));
        if cur_day != daily_date {
            daily_date = cur_day;
            daily_pnl = 0;
            active_issuers_today.clear();
            missed_exits_today.clear();
        }

        // 1. Manage open positions (exits, corporate actions, expiration)
        let mut remaining = vec![];
        for mut pos in open_positions.drain(..) {
            // Update mark-to-market bid
            if let Some(qs) = opt_by_sym.get(&pos.symbol) {
                if let Some(q) = qs.iter().rev().find(|q| q.available() <= t) {
                    let (adj_b, _) = adjusted_bid_ask(q.bid, q.ask, cfg.spread_multiplier);
                    pos.last_bid_cents = adj_b;
                }
            }

            // Corporate action mid-hold exit
            let corp_hit = dataset.corporate_actions.iter().find(|a| {
                (a.issuer_or_ticker == pos.issuer_id || a.issuer_or_ticker == pos.ticker)
                    && a.known_at.unwrap_or(a.effective_at) <= t
                    && a.effective_at > pos.entry_at
                    && a.effective_at <= t
                    && matches!(a.kind.as_str(), "delisting" | "merger")
            });
            if let Some(act) = corp_hit {
                let exit_bid = pos.last_bid_cents.max(0);
                let exit_fee = cfg.fee_cents_per_contract * pos.contracts;
                let proceeds = exit_bid * pos.multiplier * pos.contracts - exit_fee;
                let net = proceeds - pos.entry_debit_cents - pos.entry_fee_cents;
                cash += proceeds;
                daily_pnl += net;
                total_fees += exit_fee;
                if net < 0 {
                    premium_loss += -net;
                }
                funnel.corporate_action_exits += 1;
                active_issuers_today.insert(pos.issuer_id.clone());
                trades.push(SimTrade {
                    seq: pos.seq,
                    ticker: pos.ticker,
                    issuer_id: pos.issuer_id,
                    option_symbol: pos.symbol,
                    right: pos.right,
                    strike_cents: pos.strike_cents,
                    expiry: pos.expiry,
                    feed: pos.feed,
                    sector: pos.sector,
                    matter_ids: pos.matter_ids,
                    decision_at: pos.decision_at,
                    entry_at: pos.entry_at,
                    target_exit_at: pos.target_exit_at,
                    exit_at: Some(t),
                    contracts: pos.contracts,
                    entry_ask_cents: pos.entry_ask_cents,
                    exit_bid_cents: exit_bid,
                    entry_debit_cents: pos.entry_debit_cents,
                    exit_proceeds_cents: proceeds + exit_fee,
                    fees_cents: pos.entry_fee_cents + exit_fee,
                    gross_pnl_cents: (exit_bid - pos.entry_ask_cents) * pos.multiplier * pos.contracts,
                    net_pnl_cents: net,
                    hold_sessions_target: cfg.hold_sessions,
                    early_close_adjusted: pos.early_close_adjusted,
                    dst_shift_secs: pos.dst_shift_secs,
                    status: "closed".into(),
                    exit_reason: format!("corporate_action:{}", act.kind),
                });
                continue;
            }

            // Expiration check
            if et_date(t) >= pos.expiry_date {
                let spot_cents = stock_by_issuer
                    .get(&pos.issuer_id)
                    .and_then(|qs| qs.iter().rev().find(|q| q.available() <= t))
                    .and_then(|q| q.close.or(Some(0.5 * (q.bid + q.ask))))
                    .map_or(pos.strike_cents, |p| (p * 100.0).round() as i64);
                let intrinsic = if pos.right == "call" {
                    (spot_cents - pos.strike_cents).max(0)
                } else {
                    (pos.strike_cents - spot_cents).max(0)
                };
                let ex_fee = if intrinsic > 0 {
                    cfg.exercise_fee_cents * pos.contracts
                } else {
                    0
                };
                let gross = (intrinsic - pos.entry_ask_cents) * pos.multiplier * pos.contracts;
                let proceeds = intrinsic * pos.multiplier * pos.contracts - ex_fee;
                let net = proceeds - pos.entry_debit_cents - pos.entry_fee_cents;
                cash += proceeds;
                daily_pnl += net;
                total_fees += ex_fee;
                if net < 0 {
                    premium_loss += -net;
                }
                if intrinsic > 0 {
                    funnel.expired_itm += 1;
                } else {
                    funnel.expired_worthless += 1;
                }
                active_issuers_today.insert(pos.issuer_id.clone());
                trades.push(SimTrade {
                    seq: pos.seq,
                    ticker: pos.ticker,
                    issuer_id: pos.issuer_id,
                    option_symbol: pos.symbol,
                    right: pos.right,
                    strike_cents: pos.strike_cents,
                    expiry: pos.expiry,
                    feed: pos.feed,
                    sector: pos.sector,
                    matter_ids: pos.matter_ids,
                    decision_at: pos.decision_at,
                    entry_at: pos.entry_at,
                    target_exit_at: pos.target_exit_at,
                    exit_at: Some(t),
                    contracts: pos.contracts,
                    entry_ask_cents: pos.entry_ask_cents,
                    exit_bid_cents: intrinsic,
                    entry_debit_cents: pos.entry_debit_cents,
                    exit_proceeds_cents: intrinsic * pos.multiplier * pos.contracts,
                    fees_cents: pos.entry_fee_cents + ex_fee,
                    gross_pnl_cents: gross,
                    net_pnl_cents: net,
                    hold_sessions_target: cfg.hold_sessions,
                    early_close_adjusted: pos.early_close_adjusted,
                    dst_shift_secs: pos.dst_shift_secs,
                    status: if intrinsic > 0 {
                        "expired_itm"
                    } else {
                        "expired_worthless"
                    }
                    .into(),
                    exit_reason: "expiration".into(),
                });
                continue;
            }

            // Each holding can use its own first executable bid, even if an
            // unrelated quote arrived earlier in the same session.
            if t >= pos.target_exit_at {
                let quote = opt_by_sym.get(&pos.symbol).and_then(|qs| {
                    qs.iter()
                        .rev()
                        .find(|q| q.available() <= t && t - q.at <= cfg.quote_freshness_secs)
                });
                if let Some(q) = quote {
                    let (adj_bid, _) = adjusted_bid_ask(q.bid, q.ask, cfg.spread_multiplier);
                    if adj_bid > 0 && q.bid_size > 0 {
                        let sell_qty = if cfg.allow_partial_fills {
                            pos.contracts.min(q.bid_size)
                        } else if q.bid_size >= pos.contracts {
                            pos.contracts
                        } else {
                            0
                        };
                        if sell_qty > 0 {
                            let exit_fee = cfg.fee_cents_per_contract * sell_qty;
                            let gross = (adj_bid - pos.entry_ask_cents) * pos.multiplier * sell_qty;
                            let entry_share = pos.entry_debit_cents * sell_qty / pos.contracts;
                            let entry_fee_share = pos.entry_fee_cents * sell_qty / pos.contracts;
                            let proceeds = adj_bid * pos.multiplier * sell_qty - exit_fee;
                            let net = proceeds - entry_share - entry_fee_share;
                            cash += proceeds;
                            daily_pnl += net;
                            total_fees += exit_fee;
                            if net < 0 {
                                premium_loss += -net;
                            }
                            active_issuers_today.insert(pos.issuer_id.clone());
                            let partial = sell_qty < pos.contracts;
                            if partial {
                                funnel.partial_fills += 1;
                            }
                            trades.push(SimTrade {
                                seq: pos.seq,
                                ticker: pos.ticker.clone(),
                                issuer_id: pos.issuer_id.clone(),
                                option_symbol: pos.symbol.clone(),
                                right: pos.right.clone(),
                                strike_cents: pos.strike_cents,
                                expiry: pos.expiry.clone(),
                                feed: pos.feed.clone(),
                                sector: pos.sector.clone(),
                                matter_ids: pos.matter_ids.clone(),
                                decision_at: pos.decision_at,
                                entry_at: pos.entry_at,
                                target_exit_at: pos.target_exit_at,
                                exit_at: Some(t),
                                contracts: sell_qty,
                                entry_ask_cents: pos.entry_ask_cents,
                                exit_bid_cents: adj_bid,
                                entry_debit_cents: entry_share,
                                exit_proceeds_cents: adj_bid * pos.multiplier * sell_qty,
                                fees_cents: entry_fee_share + exit_fee,
                                gross_pnl_cents: gross,
                                net_pnl_cents: net,
                                hold_sessions_target: cfg.hold_sessions,
                                early_close_adjusted: pos.early_close_adjusted,
                                dst_shift_secs: pos.dst_shift_secs,
                                status: if partial { "partial_exit" } else { "closed" }.into(),
                                exit_reason: if t > pos.target_exit_at {
                                    "delayed_exit_quote"
                                } else {
                                    "target_session_exit"
                                }
                                .into(),
                            });
                            if partial {
                                pos.contracts -= sell_qty;
                                pos.entry_debit_cents -= entry_share;
                                pos.entry_fee_cents -= entry_fee_share;
                                remaining.push(pos);
                            }
                            continue;
                        }
                    }
                }
                if missed_exits_today.insert(pos.seq) {
                    funnel.unfilled_exits += 1;
                }
            }
            remaining.push(pos);
        }
        open_positions = remaining;

        // 2. Process new entries at decision timestamp `t`
        if let Some(obs_list) = by_ts.get(&t) {
            let mtm: i64 = open_positions
                .iter()
                .map(|p| p.last_bid_cents * p.multiplier * p.contracts)
                .sum();
            let cur_equity = cash + mtm;
            if open_positions.is_empty() {
                high_water = high_water.max(cur_equity);
            }
            let budget_cents = if capped {
                cfg.capped_entry_budget(cash, cur_equity)
            } else {
                cash
            };

            let mut eligible_candidates: Vec<(&ResolvedDecision, SelectedOption)> = vec![];
            for d in obs_list {
                funnel.total_observations += 1;
                if (cfg.require_verified && !d.verified)
                    || (cfg.require_event_feature && !d.has_event_feature())
                {
                    record_rej("Review evidence");
                    continue;
                }
                if d.event_at > t || t - d.event_at > 172_800 {
                    record_rej("Old observation");
                    continue;
                }
                funnel.verified_with_event += 1;

                let latest_spot = stock_by_issuer
                    .get(&d.issuer_id)
                    .and_then(|qs| qs.iter().rev().find(|q| q.available() <= t))
                    .and_then(|q| q.close.or(Some(0.5 * (q.bid + q.ask))).map(|p| (p, q.at)));
                let quotes_for_iss = opt_by_issuer
                    .get(&d.issuer_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);

                let selected = match select_contract_for_decision(
                    d,
                    quotes_for_iss,
                    &dataset.corporate_actions,
                    calendar,
                    cfg,
                    latest_spot,
                ) {
                    Ok(c) => c,
                    Err(reason) => {
                        if matches!(reason, "Liquidity" | "Direction") {
                            funnel.optionable += 1;
                        }
                        record_rej(reason);
                        continue;
                    }
                };
                funnel.optionable += 1;
                funnel.liquid += 1;

                if selected.base_net <= 0 || selected.stress_net <= 0 {
                    record_rej("Weak edge");
                    continue;
                }
                funnel.positive_edge += 1;

                let cost_needed = selected.ask * selected.multiplier + cfg.reserve_cents;
                if cost_needed > budget_cents || selected.ask * selected.multiplier + cfg.fee_cents_per_contract > cash {
                    record_rej("Cost limit");
                    continue;
                }
                funnel.affordable += 1;
                eligible_candidates.push((d, selected));
            }

            // Rank by stressed net per dollar of premium, tie-break alphabetically by ticker
            eligible_candidates.sort_by(|a, b| {
                let ea = a.1.stress_net as f64 / a.1.ask as f64;
                let eb = b.1.stress_net as f64 / b.1.ask as f64;
                eb.total_cmp(&ea).then_with(|| a.0.ticker.cmp(&b.0.ticker))
            });

            let mut occupied = open_positions.len() + pending.values().map(Vec::len).sum::<usize>();
            for (d, sel) in eligible_candidates {
                if occupied >= cfg.max_open_positions {
                    record_rej("Position limit");
                    continue;
                }
                if (capped && daily_pnl <= cfg.daily_loss_limit_cents)
                    || cur_equity * 100 <= high_water * cfg.cash_floor_pct
                {
                    record_rej("Risk pause");
                    continue;
                }
                if open_positions.iter().any(|p| p.symbol == sel.symbol)
                    || pending.values().flatten().any(|(_, p, _)| p.symbol == sel.symbol)
                {
                    record_rej("Already held or pending");
                    continue;
                }
                if !active_issuers_today.insert(d.issuer_id.clone()) {
                    record_rej("Same-day issuer attempt");
                    continue;
                }
                funnel.risk_eligible += 1;
                occupied += 1;
                funnel.attempted_entries += 1;

                let exec_at = t + cfg.approval_delay_secs;
                intents.push(SimIntent {
                    decision_at: t,
                    exec_at,
                    ticker: d.ticker.clone(),
                    issuer_id: d.issuer_id.clone(),
                    symbol: sel.symbol.clone(),
                    side: "buy".into(),
                    limit_cents: sel.ask,
                    contracts: 1,
                });

                // Reserve a slot now. A delayed order must not change cash or
                // equity, or inspect a refreshed quote, until its execution time.
                if exec_at > t && exec_at <= eval_cutoff {
                    all_events_ts.insert(exec_at);
                }
                pending.entry(exec_at).or_default().push((d, sel, budget_cents));
            }
        }

        if let Some(orders) = pending.remove(&t) {
            let exec_at = t;
            for (d, sel, budget_cents) in orders {
                // Check refreshed quote at execution time (handles approval delay & spread stress)
                let exec_quote = opt_by_sym.get(&sel.symbol).and_then(|qs| {
                    qs.iter().rev().find(|q| {
                        q.available() <= exec_at && exec_at - q.at <= cfg.quote_freshness_secs
                    })
                });
                let (exec_bid, exec_ask, exec_size) = if let Some(q) = exec_quote {
                    let (ab, aa) = adjusted_bid_ask(q.bid, q.ask, cfg.spread_multiplier);
                    (ab, aa, q.ask_size)
                } else if cfg.approval_delay_secs == 0 && d.attached_option.is_some() {
                    let (ab, aa) = adjusted_bid_ask(sel.bid, sel.ask, cfg.spread_multiplier);
                    (ab, aa, sel.ask_size)
                } else {
                    funnel.missing_quotes += 1;
                    record_rej("Missing quote");
                    continue;
                };

                if exec_ask > sel.ask {
                    funnel.unfilled_limits += 1;
                    record_rej("Unfilled limit");
                    continue;
                }
                if exec_size <= 0 {
                    funnel.missing_quotes += 1;
                    record_rej("No ask size");
                    continue;
                }
                let qty = 1i64;
                let entry_debit = exec_ask * sel.multiplier * qty;
                let entry_fee = cfg.fee_cents_per_contract * qty;
                if entry_debit + entry_fee.max(cfg.reserve_cents) > cash {
                    record_rej("Cost limit");
                    continue;
                }

                cash -= entry_debit + entry_fee;
                total_fees += entry_fee;
                total_premium += entry_debit;
                active_issuers_today.insert(d.issuer_id.clone());
                funnel.filled_entries += 1;
                seq += 1;

                let te = calendar.target_exit(exec_at, cfg.hold_sessions);
                let (target_exit_at, early_close_adjusted, dst_shift_secs) = te
                    .map(|x| (x.target_utc, x.early_close_adjusted, x.dst_shift_secs))
                    .unwrap_or((exec_at + (cfg.hold_sessions as i64) * 86400, false, 0));
                let expiry_date = parse_date(&sel.expiry).unwrap();

                entry_slots.push((
                    exec_at,
                    d.sector.clone(),
                    d.realized_vol,
                    if capped { budget_cents } else { i64::MAX },
                ));
                open_positions.push(OpenPosition {
                    seq,
                    ticker: d.ticker.clone(),
                    issuer_id: d.issuer_id.clone(),
                    symbol: sel.symbol,
                    right: sel.right,
                    strike_cents: sel.strike_cents,
                    expiry: sel.expiry,
                    expiry_date,
                    feed: sel.feed,
                    sector: d.sector.clone(),
                    matter_ids: d.matter_ids.clone(),
                    decision_at: d.at,
                    entry_at: exec_at,
                    target_exit_at,
                    early_close_adjusted,
                    dst_shift_secs,
                    contracts: qty,
                    multiplier: sel.multiplier,
                    entry_ask_cents: exec_ask,
                    entry_debit_cents: entry_debit,
                    entry_fee_cents: entry_fee,
                    last_bid_cents: exec_bid,
                });
            }
        }

        // Record mark-to-market equity point on decision timestamps or trade events
        if by_ts.contains_key(&t) || !open_positions.is_empty() || trades.len() != prior_trades {
            let mtm: i64 = open_positions
                .iter()
                .map(|p| p.last_bid_cents * p.multiplier * p.contracts)
                .sum();
            let eq = cash + mtm;
            if eq > high_water {
                high_water = eq;
            }
            let dd = (high_water - eq).max(0);
            if dd > max_dd_cents {
                max_dd_cents = dd;
            }
            if high_water > 0 {
                let dd_pct = (dd as f64 / high_water as f64) * 100.0;
                if dd_pct > max_dd_pct {
                    max_dd_pct = dd_pct;
                }
            }
            if eq > 0 {
                idle_cash_sum += (cash.max(0) as f64 / eq as f64) * 100.0;
                eq_samples += 1;
            }
            equity_curve.push(EquityPoint {
                at: t,
                cash_cents: cash,
                equity_cents: eq,
                open_positions: open_positions.len(),
            });
        }
    }

    // Mark any remaining open positions at end of window
    for pos in open_positions {
        let mark_bid = pos.last_bid_cents.max(0);
        let gross = (mark_bid - pos.entry_ask_cents) * pos.multiplier * pos.contracts;
        let net = gross - pos.entry_fee_cents;
        if net < 0 {
            premium_loss += -net;
        }
        trades.push(SimTrade {
            seq: pos.seq,
            ticker: pos.ticker,
            issuer_id: pos.issuer_id,
            option_symbol: pos.symbol,
            right: pos.right,
            strike_cents: pos.strike_cents,
            expiry: pos.expiry,
            feed: pos.feed,
            sector: pos.sector,
            matter_ids: pos.matter_ids,
            decision_at: pos.decision_at,
            entry_at: pos.entry_at,
            target_exit_at: pos.target_exit_at,
            exit_at: None,
            contracts: pos.contracts,
            entry_ask_cents: pos.entry_ask_cents,
            exit_bid_cents: mark_bid,
            entry_debit_cents: pos.entry_debit_cents,
            exit_proceeds_cents: mark_bid * pos.multiplier * pos.contracts,
            fees_cents: pos.entry_fee_cents,
            gross_pnl_cents: gross,
            net_pnl_cents: net,
            hold_sessions_target: cfg.hold_sessions,
            early_close_adjusted: pos.early_close_adjusted,
            dst_shift_secs: pos.dst_shift_secs,
            status: "open_mtm".into(),
            exit_reason: "end_of_window".into(),
        });
    }

    let ending_equity = equity_curve
        .last()
        .map_or(cash, |e| e.equity_cents);
    let net_pnl_cents = ending_equity - start_cash;
    let gross_pnl_cents = net_pnl_cents + total_fees;
    let total_return_pct = (net_pnl_cents as f64 / start_cash as f64) * 100.0;
    let wins = trades.iter().filter(|t| t.net_pnl_cents > 0).count();
    let losses = trades.iter().filter(|t| t.net_pnl_cents <= 0).count();
    let win_rate = if trades.is_empty() {
        0.0
    } else {
        (wins as f64 / trades.len() as f64) * 100.0
    };
    let gross_wins: i64 = trades.iter().filter(|t| t.net_pnl_cents > 0).map(|t| t.net_pnl_cents).sum();
    let gross_losses: i64 = trades.iter().filter(|t| t.net_pnl_cents < 0).map(|t| -t.net_pnl_cents).sum();
    let profit_factor = (gross_losses > 0).then(|| gross_wins as f64 / gross_losses as f64);
    let trade_rets: Vec<f64> = trades
        .iter()
        .filter(|t| t.entry_debit_cents > 0)
        .map(|t| t.net_pnl_cents as f64 / t.entry_debit_cents as f64)
        .collect();
    let sharpe_per_trade = if trade_rets.len() >= 3 {
        let m = mean_opt(&trade_rets).unwrap();
        let var = trade_rets.iter().map(|r| (r - m).powi(2)).sum::<f64>() / (trade_rets.len() - 1) as f64;
        (var > 0.0).then(|| m / var.sqrt())
    } else {
        None
    };

    LedgerSimOut {
        summary: PortfolioLedgerSummary {
            label: if capped {
                format!("Capped ${} Paper Simulation", cfg.cap_cents / 100)
            } else {
                "Uncapped Contract Research Ledger".into()
            },
            capped,
            starting_cash_cents: start_cash,
            ending_cash_cents: cash,
            ending_equity_cents: ending_equity,
            gross_pnl_cents,
            net_pnl_cents,
            total_return_pct,
            total_fees_cents: total_fees,
            total_premium_deployed_cents: total_premium,
            premium_loss_cents: premium_loss,
            max_drawdown_cents: max_dd_cents,
            max_drawdown_pct: max_dd_pct,
            idle_cash_pct: if eq_samples > 0 {
                idle_cash_sum / eq_samples as f64
            } else {
                100.0
            },
            trade_count: trades.len(),
            wins,
            losses,
            win_rate,
            profit_factor,
            sharpe_per_trade,
            funnel,
            trades,
            equity_curve,
        },
        intents,
        entry_slots,
    }
}

// ---------- Walk-Forward, Random Controls, Bootstrap, Concentration, Chronology ----------

fn run_walk_forward(
    decisions: &[ResolvedDecision],
    dataset: &BacktestDataset,
    outcomes: &BTreeMap<(String, i64), (i64, f64)>,
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    eval_cutoff: i64,
) -> WalkForwardSummary {
    let mut unique_days: Vec<NaiveDate> = decisions.iter().map(|d| day(d.at)).collect();
    unique_days.sort();
    unique_days.dedup();
    if unique_days.len() < 6 {
        return WalkForwardSummary {
            adaptive_windows: true,
            note: "Fewer than 6 distinct dates; walk-forward folds require longer history.".into(),
            folds: vec![],
            pooled_oos_ic: None,
            pooled_oos_spread_bps: None,
            pooled_oos_capped_net_cents: 0,
            pooled_oos_uncapped_net_cents: 0,
        };
    }

    let first_day = *unique_days.first().unwrap();
    let last_day = *unique_days.last().unwrap();
    let total_span = (last_day - first_day).num_days();
    let req_span = cfg.walk_forward_train_days + cfg.walk_forward_val_days + cfg.walk_forward_test_days;

    let (train_d, val_d, test_d, adaptive, note) = if total_span >= req_span {
        (
            cfg.walk_forward_train_days,
            cfg.walk_forward_val_days,
            cfg.walk_forward_test_days,
            false,
            format!(
                "Standard {}/{}/{} day rolling walk-forward folds with label purging and matter/embargo gaps.",
                cfg.walk_forward_train_days, cfg.walk_forward_val_days, cfg.walk_forward_test_days
            ),
        )
    } else {
        let tr = ((total_span as f64 * 0.50).floor() as i64).max(3);
        let va = ((total_span as f64 * 0.20).floor() as i64).max(1);
        let te = ((total_span as f64 * 0.20).floor() as i64).max(1);
        (
            tr,
            va,
            te,
            true,
            format!(
                "Dataset spans {total_span} days (< {req_span}d target); using adaptive {tr}/{va}/{te}-day purged folds for demonstration."
            ),
        )
    };

    let mut folds = vec![];
    let mut pooled_ics = vec![];
    let mut pooled_spreads = vec![];
    let mut pooled_cap = 0i64;
    let mut pooled_uncap = 0i64;

    let mut start = first_day;
    let mut fold_idx = 0usize;
    while start + Duration::days(train_d + val_d + test_d) <= last_day + Duration::days(1) {
        fold_idx += 1;
        let train_end = start + Duration::days(train_d);
        let val_start = train_end;
        let test_start = val_start + Duration::days(val_d);
        let test_end = test_start + Duration::days(test_d);
        let embargo_cutoff = val_start - Duration::days(cfg.embargo_days);

        let mut test_matters = BTreeSet::new();
        for d in decisions {
            let dd = day(d.at);
            if dd >= val_start && dd < test_end {
                for m in &d.matter_ids {
                    test_matters.insert(m.clone());
                }
            }
        }

        let mut train_obs = 0usize;
        let mut purged_obs = 0usize;
        let mut embargoed_obs = 0usize;
        let mut val_obs = 0usize;
        let mut test_decisions = vec![];

        for d in decisions {
            let dd = day(d.at);
            if dd >= start && dd < train_end {
                let hold_end_day = outcomes
                    .get(&(d.issuer_id.clone(), d.at))
                    .map(|(k, _)| day(*k))
                    .unwrap_or_else(|| {
                        calendar
                            .target_exit(d.at, cfg.hold_sessions)
                            .map_or(dd + Duration::days(cfg.hold_sessions as i64), |x| x.exit_date)
                    });
                let matter_spill = d.matter_ids.iter().any(|m| test_matters.contains(m));
                if hold_end_day >= val_start {
                    purged_obs += 1;
                } else if dd >= embargo_cutoff || matter_spill {
                    embargoed_obs += 1;
                } else {
                    train_obs += 1;
                }
            } else if dd >= val_start && dd < test_start {
                val_obs += 1;
            } else if dd >= test_start && dd < test_end {
                test_decisions.push(d.clone());
            }
        }

        let (_, _, ics, spreads) = eval_score_series(&test_decisions, outcomes, |d| {
            d.signals.iter().any(Option::is_some).then(|| d.score())
        });
        let ic_vals: Vec<f64> = ics.into_iter().map(|v| v.1).collect();
        let sp_vals: Vec<f64> = spreads.into_iter().map(|v| v.1).collect();
        pooled_ics.extend_from_slice(&ic_vals);
        pooled_spreads.extend_from_slice(&sp_vals);

        let cap_sim = simulate_ledger(&test_decisions, dataset, calendar, cfg, true, eval_cutoff);
        let uncap_sim = simulate_ledger(&test_decisions, dataset, calendar, cfg, false, eval_cutoff);
        pooled_cap += cap_sim.summary.net_pnl_cents;
        pooled_uncap += uncap_sim.summary.net_pnl_cents;

        folds.push(WalkForwardFold {
            fold: fold_idx,
            train_start: start.to_string(),
            train_end: train_end.to_string(),
            val_start: val_start.to_string(),
            test_start: test_start.to_string(),
            test_end: test_end.to_string(),
            train_obs,
            purged_obs,
            embargoed_obs,
            val_obs,
            test_obs: test_decisions.len(),
            test_mean_ic: mean_opt(&ic_vals),
            test_mean_spread_bps: mean_opt(&sp_vals),
            test_capped_net_cents: cap_sim.summary.net_pnl_cents,
            test_uncapped_net_cents: uncap_sim.summary.net_pnl_cents,
        });

        start += Duration::days(test_d.max(1));
        if fold_idx >= 24 {
            break;
        }
    }

    WalkForwardSummary {
        adaptive_windows: adaptive,
        note,
        folds,
        pooled_oos_ic: mean_opt(&pooled_ics),
        pooled_oos_spread_bps: mean_opt(&pooled_spreads),
        pooled_oos_capped_net_cents: pooled_cap,
        pooled_oos_uncapped_net_cents: pooled_uncap,
    }
}

fn evaluate_random_slot_pnl(
    slot_at: i64,
    sector: &str,
    cap_budget: i64,
    decisions_at_t: &[&ResolvedDecision],
    opt_by_issuer: &BTreeMap<String, Vec<&HistoricalOptionQuote>>,
    opt_by_sym: &BTreeMap<String, Vec<&HistoricalOptionQuote>>,
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    rng: &mut Rng,
) -> i64 {
    // Match sector first; fallback to entire date universe
    let sector_pool: Vec<&&ResolvedDecision> = decisions_at_t
        .iter()
        .filter(|d| d.sector == sector)
        .collect();
    let pool: Vec<&ResolvedDecision> = if !sector_pool.is_empty() {
        sector_pool.into_iter().copied().collect()
    } else {
        decisions_at_t.to_vec()
    };
    if pool.is_empty() {
        return 0;
    }
    let chosen = pool[rng.usize_below(pool.len())];
    let quote = opt_by_issuer.get(&chosen.issuer_id).and_then(|qs| {
        let valid: Vec<&&HistoricalOptionQuote> = qs
            .iter()
            .filter(|q| {
                q.available() <= slot_at
                    && slot_at - q.at <= cfg.quote_freshness_secs
                    && q.ask > 0
                    && q.ask_size > 0
                    && q.ask * q.multiplier.unwrap_or(100) + cfg.reserve_cents <= cap_budget
            })
            .collect();
        valid.first().copied().copied()
    });
    let Some(entry_q) = quote else {
        return 0;
    };
    let (_, entry_ask) = adjusted_bid_ask(entry_q.bid, entry_q.ask, cfg.spread_multiplier);
    let mult = entry_q.multiplier.unwrap_or(100);
    let exit_ts = calendar
        .target_exit(slot_at, cfg.hold_sessions)
        .map_or(slot_at + (cfg.hold_sessions as i64) * 86400, |te| te.target_utc);
    let exit_bid = opt_by_sym
        .get(&entry_q.symbol)
        .and_then(|qs| qs.iter().find(|q| q.at >= exit_ts))
        .map(|q| adjusted_bid_ask(q.bid, q.ask, cfg.spread_multiplier).0)
        .unwrap_or(0);
    (exit_bid - entry_ask) * mult - cfg.fee_cents_per_contract * 2
}

fn run_random_controls(
    decisions: &[ResolvedDecision],
    dataset: &BacktestDataset,
    outcomes: &BTreeMap<(String, i64), (i64, f64)>,
    calendar: &SessionCalendar,
    cfg: &BacktestConfig,
    capped_sim: &LedgerSimOut,
    uncapped_sim: &LedgerSimOut,
    eval_cutoff: i64,
) -> RandomControlSummary {
    let mut by_ts: BTreeMap<i64, Vec<&ResolvedDecision>> = BTreeMap::new();
    for d in decisions {
        by_ts.entry(d.at).or_default().push(d);
    }
    let mut opt_by_issuer: BTreeMap<String, Vec<&HistoricalOptionQuote>> = BTreeMap::new();
    let mut opt_by_sym: BTreeMap<String, Vec<&HistoricalOptionQuote>> = BTreeMap::new();
    for q in &dataset.option_quotes {
        if q.available() <= eval_cutoff {
            let raw = q.issuer_id.as_deref().unwrap_or(&q.underlying);
            let (iss, _, _) = resolve_issuer_at(raw, &dataset.issuer_map, q.at);
            opt_by_issuer.entry(iss).or_default().push(q);
            opt_by_sym.entry(q.symbol.clone()).or_default().push(q);
        }
    }
    for v in opt_by_issuer.values_mut() {
        v.sort_by_key(|x| x.at);
    }
    for v in opt_by_sym.values_mut() {
        v.sort_by_key(|x| x.at);
    }

    let mut rng = Rng::new(cfg.seed);
    let n = cfg.random_controls;
    let mut cap_dist = Vec::with_capacity(n);
    let mut uncap_dist = Vec::with_capacity(n);

    for _ in 0..n {
        let mut cap_pnl = 0i64;
        for &(slot_at, ref sec, _, budget) in &capped_sim.entry_slots {
            let dec_t = slot_at - cfg.approval_delay_secs;
            if let Some(pool) = by_ts.get(&dec_t) {
                cap_pnl += evaluate_random_slot_pnl(
                    slot_at,
                    sec,
                    budget,
                    pool,
                    &opt_by_issuer,
                    &opt_by_sym,
                    calendar,
                    cfg,
                    &mut rng,
                );
            }
        }
        let mut uncap_pnl = 0i64;
        for &(slot_at, ref sec, _, budget) in &uncapped_sim.entry_slots {
            let dec_t = slot_at - cfg.approval_delay_secs;
            if let Some(pool) = by_ts.get(&dec_t) {
                uncap_pnl += evaluate_random_slot_pnl(
                    slot_at,
                    sec,
                    budget,
                    pool,
                    &opt_by_issuer,
                    &opt_by_sym,
                    calendar,
                    cfg,
                    &mut rng,
                );
            }
        }
        cap_dist.push(cap_pnl as f64);
        uncap_dist.push(uncap_pnl as f64);
    }

    let summarize = |dist: &mut Vec<f64>, actual: i64| {
        if dist.is_empty() {
            return (None, None, None, None, None, None);
        }
        dist.sort_by(f64::total_cmp);
        let m = mean_opt(dist);
        let med = quantile_sorted(dist, 0.5);
        let p05 = quantile_sorted(dist, 0.05);
        let p95 = quantile_sorted(dist, 0.95);
        let ge = dist.iter().filter(|&&v| v >= actual as f64).count();
        let lt = dist.iter().filter(|&&v| v < actual as f64).count();
        let pval = (ge + 1) as f64 / (dist.len() + 1) as f64;
        let pct = (lt as f64 / dist.len() as f64) * 100.0;
        (m, med, p05, p95, Some(pct), Some(pval))
    };

    let (cm, cmed, cp05, cp95, cpct, cpval) =
        summarize(&mut cap_dist, capped_sim.summary.net_pnl_cents);
    let (um, umed, up05, up95, upct, upval) =
        summarize(&mut uncap_dist, uncapped_sim.summary.net_pnl_cents);
    let all_out: Vec<f64> = outcomes.values().map(|v| v.1).collect();

    RandomControlSummary {
        iterations: n,
        seed: cfg.seed,
        capped_actual_net_cents: capped_sim.summary.net_pnl_cents,
        capped_ctrl_mean_cents: cm,
        capped_ctrl_median_cents: cmed,
        capped_ctrl_p05_cents: cp05,
        capped_ctrl_p95_cents: cp95,
        capped_percentile: cpct,
        capped_p_value: cpval,
        uncapped_actual_net_cents: uncapped_sim.summary.net_pnl_cents,
        uncapped_ctrl_mean_cents: um,
        uncapped_ctrl_median_cents: umed,
        uncapped_ctrl_p05_cents: up05,
        uncapped_ctrl_p95_cents: up95,
        uncapped_percentile: upct,
        uncapped_p_value: upval,
        equal_weight_universe_bps: mean_opt(&all_out),
    }
}

fn block_bootstrap(
    metric: &str,
    daily_series: &[(NaiveDate, f64)],
    iters: usize,
    block_len: usize,
    seed: u64,
    sum_mode: bool,
) -> BootstrapInterval {
    if daily_series.is_empty() || iters == 0 {
        return BootstrapInterval {
            metric: metric.into(),
            mean: None,
            p02_5: None,
            p05: None,
            p50: None,
            p95: None,
            p97_5: None,
            ci95_includes_zero: true,
        };
    }
    let n = daily_series.len();
    let blk = block_len.max(1).min(n);
    let num_blocks = n.div_ceil(blk);
    let mut rng = Rng::new(seed);
    let mut dist = Vec::with_capacity(iters);
    for _ in 0..iters {
        let mut sample = Vec::with_capacity(n);
        for _ in 0..num_blocks {
            let start = rng.usize_below(n);
            for offset in 0..blk {
                if sample.len() == n {
                    break;
                }
                sample.push(daily_series[(start + offset) % n].1);
            }
        }
        let stat = if sum_mode {
            sample.iter().sum::<f64>()
        } else {
            sample.iter().sum::<f64>() / sample.len() as f64
        };
        dist.push(stat);
    }
    dist.sort_by(f64::total_cmp);
    let p02_5 = quantile_sorted(&dist, 0.025);
    let p97_5 = quantile_sorted(&dist, 0.975);
    let includes_zero = match (p02_5, p97_5) {
        (Some(lo), Some(hi)) => lo <= 0.0 && hi >= 0.0,
        _ => true,
    };
    BootstrapInterval {
        metric: metric.into(),
        mean: mean_opt(&dist),
        p02_5,
        p05: quantile_sorted(&dist, 0.05),
        p50: quantile_sorted(&dist, 0.50),
        p95: quantile_sorted(&dist, 0.95),
        p97_5,
        ci95_includes_zero: includes_zero,
    }
}

fn daily_pnl_series(trades: &[SimTrade]) -> Vec<(NaiveDate, f64)> {
    let mut by_day: BTreeMap<NaiveDate, f64> = BTreeMap::new();
    for tr in trades {
        let d = day(tr.exit_at.unwrap_or(tr.entry_at));
        *by_day.entry(d).or_insert(0.0) += tr.net_pnl_cents as f64;
    }
    by_day.into_iter().collect()
}

fn compute_concentration(
    capped: &PortfolioLedgerSummary,
    uncapped: &PortfolioLedgerSummary,
    use_capped: bool,
) -> ConcentrationSummary {
    let ledger = if use_capped { capped } else { uncapped };
    let mut by_issuer: BTreeMap<String, i64> = BTreeMap::new();
    let mut by_matter: BTreeMap<String, i64> = BTreeMap::new();
    let mut trade_pnls: Vec<i64> = ledger.trades.iter().map(|t| t.net_pnl_cents).collect();
    for tr in &ledger.trades {
        *by_issuer.entry(tr.issuer_id.clone()).or_insert(0) += tr.net_pnl_cents;
        for m in &tr.matter_ids {
            *by_matter.entry(m.clone()).or_insert(0) += tr.net_pnl_cents;
        }
    }
    let abs_total: f64 = ledger.trades.iter().map(|t| (t.net_pnl_cents as f64).abs()).sum();
    let mut iss_abs: Vec<f64> = by_issuer.values().map(|&v| (v as f64).abs()).collect();
    iss_abs.sort_by(|a, b| b.total_cmp(a));
    let top1 = if abs_total > 0.0 {
        (iss_abs.first().copied().unwrap_or(0.0) / abs_total) * 100.0
    } else {
        0.0
    };
    let top5 = if abs_total > 0.0 {
        (iss_abs.iter().take(5).sum::<f64>() / abs_total) * 100.0
    } else {
        0.0
    };
    let max_mat = by_matter.values().map(|&v| (v as f64).abs()).fold(0.0_f64, f64::max);
    let top_matter = if abs_total > 0.0 {
        (max_mat / abs_total) * 100.0
    } else {
        0.0
    };
    let hhi = if abs_total > 0.0 {
        iss_abs.iter().map(|&v| (v / abs_total).powi(2)).sum()
    } else {
        0.0
    };
    trade_pnls.sort_by(|a, b| b.cmp(a));
    let ex_top5_cap: i64 = {
        let mut p: Vec<i64> = capped.trades.iter().map(|t| t.net_pnl_cents).collect();
        p.sort_by(|a, b| b.cmp(a));
        p.into_iter().skip(5).sum()
    };
    let ex_top5_uncap: i64 = {
        let mut p: Vec<i64> = uncapped.trades.iter().map(|t| t.net_pnl_cents).collect();
        p.sort_by(|a, b| b.cmp(a));
        p.into_iter().skip(5).sum()
    };
    ConcentrationSummary {
        top1_issuer_share_pct: top1,
        top5_issuer_share_pct: top5,
        top_matter_share_pct: top_matter,
        issuer_hhi: hhi,
        ex_top5_capped_net_cents: ex_top5_cap,
        ex_top5_uncapped_net_cents: ex_top5_uncap,
    }
}

pub fn verify_chronology(
    dataset: &BacktestDataset,
    cfg: &BacktestConfig,
    cutoff_override: Option<i64>,
) -> R<ChronologyCheck> {
    dataset.validate()?;
    cfg.validate()?;
    let calendar = SessionCalendar::from_sessions(&dataset.calendar, false)?;
    let (all_decisions, _) = build_resolved_timeline(dataset, i64::MAX);
    if all_decisions.is_empty() {
        return Err("No resolved decisions for chronology check".into());
    }
    let cutoff = cutoff_override.unwrap_or_else(|| {
        let mut ts: Vec<i64> = all_decisions.iter().map(|d| d.at).collect();
        ts.sort_unstable();
        ts.dedup();
        ts[ts.len() / 2]
    });

    // Build prefix-only dataset (strictly stripping all future records after cutoff)
    let prefix_ds = BacktestDataset {
        name: dataset.name.clone(),
        notes: dataset.notes.clone(),
        calendar: dataset.calendar.clone(),
        issuer_map: dataset
            .issuer_map
            .iter()
            .filter(|m| m.known_at <= cutoff)
            .cloned()
            .collect(),
        corporate_actions: dataset
            .corporate_actions
            .iter()
            .filter(|a| a.known_at.unwrap_or(a.effective_at) <= cutoff)
            .cloned()
            .collect(),
        event_versions: dataset
            .event_versions
            .iter()
            .filter(|e| event_usable_at(e).is_some_and(|u| u <= cutoff))
            .cloned()
            .collect(),
        decisions: dataset
            .decisions
            .iter()
            .filter(|d| d.at <= cutoff)
            .cloned()
            .collect(),
        stock_quotes: dataset
            .stock_quotes
            .iter()
            .filter(|q| q.available() <= cutoff)
            .cloned()
            .collect(),
        option_quotes: dataset
            .option_quotes
            .iter()
            .filter(|q| q.available() <= cutoff)
            .cloned()
            .collect(),
        outcomes: dataset
            .outcomes
            .iter()
            .filter(|o| o.at <= cutoff && o.known <= cutoff)
            .cloned()
            .collect(),
    };

    let (pref_dec, _) = build_resolved_timeline(&prefix_ds, cutoff);
    let full_dec_pref = &all_decisions[..all_decisions.partition_point(|d| d.at <= cutoff)];
    let mut pref_blob = json!({"decisions": pref_dec});
    let mut full_blob = json!({"decisions": full_dec_pref});
    let mut mismatches = vec![];
    let mut checked_intents = 0;
    // Check both ledgers. A cash or fill timing leak can change the equity
    // curve even if the same orders qualify on both sides of the cutoff.
    for (label, capped) in [("capped", true), ("uncapped", false)] {
        let prefix = simulate_ledger(&pref_dec, &prefix_ds, &calendar, cfg, capped, cutoff);
        let full = simulate_ledger(&all_decisions, dataset, &calendar, cfg, capped, i64::MAX);
        let snapshot = |sim: &LedgerSimOut| {
            let intents = &sim.intents;
            let equity = &sim.summary.equity_curve;
            json!({
                "intents": &intents[..intents.partition_point(|i| i.decision_at <= cutoff)],
                "equity": &equity[..equity.partition_point(|p| p.at <= cutoff)],
            })
        };
        checked_intents += prefix.intents.len();
        pref_blob[label] = snapshot(&prefix);
        full_blob[label] = snapshot(&full);
        for field in ["intents", "equity"] {
            if pref_blob[label][field] != full_blob[label][field] {
                mismatches.push(format!("{label} {field} differed through cutoff"));
            }
        }
    }
    let prefix_hash = digest(pref_blob.to_string().as_bytes());
    let full_prefix_hash = digest(full_blob.to_string().as_bytes());

    if pref_dec.len() != full_dec_pref.len() {
        mismatches.push(format!(
            "Decision count mismatch: prefix={} vs full_prefix={}",
            pref_dec.len(),
            full_dec_pref.len()
        ));
    }
    if prefix_hash != full_prefix_hash {
        for (idx, (a, b)) in pref_dec.iter().zip(full_dec_pref.iter()).enumerate() {
            let sa = serde_json::to_string(a).unwrap_or_default();
            let sb = serde_json::to_string(b).unwrap_or_default();
            if sa != sb {
                mismatches.push(format!("Decision {idx} ({}/{}) differed", a.ticker, a.at));
                if mismatches.len() >= 5 {
                    break;
                }
            }
        }
        if mismatches.is_empty() {
            mismatches.push("Prefix serialization differed between runs".into());
        }
    }

    Ok(ChronologyCheck {
        passed: prefix_hash == full_prefix_hash && mismatches.is_empty(),
        cutoff,
        prefix_hash,
        full_prefix_hash,
        checked_decisions: pref_dec.len(),
        checked_intents,
        mismatches,
    })
}

pub fn run_backtest(dataset: &BacktestDataset, cfg: &BacktestConfig) -> R<BacktestReport> {
    dataset.validate()?;
    cfg.validate()?;
    let calendar = SessionCalendar::from_sessions(&dataset.calendar, false)?;
    let max_ts = dataset
        .decisions
        .iter()
        .map(|d| d.at)
        .chain(dataset.option_quotes.iter().map(|q| q.available()))
        .chain(dataset.outcomes.iter().map(|o| o.known))
        .chain(dataset.event_versions.iter().filter_map(event_usable_at))
        .max()
        .unwrap_or_else(crate::now);
    let eval_cutoff = cfg.eval_cutoff.unwrap_or(max_ts);

    let (decisions, quarantined_events) = build_resolved_timeline(dataset, eval_cutoff);
    if decisions.is_empty() {
        return Err("No decisions resolved up to evaluation cutoff".into());
    }
    let outcomes = compute_outcomes_map(dataset, &decisions, &calendar, cfg, eval_cutoff);
    let (underlying_research, model_comparison, comp_ics, comp_spreads) =
        build_underlying_and_models(&decisions, &outcomes);
    let outcomes_10 =
        compute_outcomes_map_for_horizon(dataset, &decisions, &calendar, 10, eval_cutoff);
    let horizon_10_comparison = if outcomes_10.is_empty() {
        Vec::new()
    } else {
        build_underlying_and_models(&decisions, &outcomes_10).1
    };

    let capped_out = simulate_ledger(&decisions, dataset, &calendar, cfg, true, eval_cutoff);
    let uncapped_out = simulate_ledger(&decisions, dataset, &calendar, cfg, false, eval_cutoff);

    let walk_forward =
        run_walk_forward(&decisions, dataset, &outcomes, &calendar, cfg, eval_cutoff);
    let random_controls = run_random_controls(
        &decisions,
        dataset,
        &outcomes,
        &calendar,
        cfg,
        &capped_out,
        &uncapped_out,
        eval_cutoff,
    );

    let block_len = cfg.bootstrap_block_days.max(cfg.hold_sessions).max(3);
    let cap_daily = daily_pnl_series(&capped_out.summary.trades);
    let uncap_daily = daily_pnl_series(&uncapped_out.summary.trades);
    let bootstrap = vec![
        block_bootstrap("Mean Daily IC", &comp_ics, cfg.bootstrap_iters, block_len, cfg.seed + 1, false),
        block_bootstrap("Mean Spread (bps)", &comp_spreads, cfg.bootstrap_iters, block_len, cfg.seed + 2, false),
        block_bootstrap("Capped Net P&L (cents)", &cap_daily, cfg.bootstrap_iters, block_len, cfg.seed + 3, true),
        block_bootstrap("Uncapped Net P&L (cents)", &uncap_daily, cfg.bootstrap_iters, block_len, cfg.seed + 4, true),
    ];

    let concentration_capped =
        compute_concentration(&capped_out.summary, &uncapped_out.summary, true);
    let concentration_uncapped =
        compute_concentration(&capped_out.summary, &uncapped_out.summary, false);

    // Sensitivity grid (approval delay & spread stress)
    let mut sensitivity = vec![];
    for (label, d_add, s_mult) in [
        ("Baseline", 0, cfg.spread_multiplier),
        ("Delay +60s", 60, cfg.spread_multiplier),
        ("Spread 1.5x", 0, (cfg.spread_multiplier * 1.5).min(10.0)),
        ("Spread 2.0x", 0, (cfg.spread_multiplier * 2.0).min(10.0)),
    ] {
        if label == "Baseline" {
            sensitivity.push(SensitivityRow {
                label: label.into(),
                delay_secs: cfg.approval_delay_secs,
                spread_multiplier: cfg.spread_multiplier,
                capped_net_cents: capped_out.summary.net_pnl_cents,
                uncapped_net_cents: uncapped_out.summary.net_pnl_cents,
                capped_fills: capped_out.summary.trade_count,
                uncapped_fills: uncapped_out.summary.trade_count,
            });
            continue;
        }
        let mut scfg = cfg.clone();
        scfg.approval_delay_secs = (cfg.approval_delay_secs + d_add).min(86_400);
        scfg.spread_multiplier = s_mult;
        let sc = simulate_ledger(&decisions, dataset, &calendar, &scfg, true, eval_cutoff);
        let su = simulate_ledger(&decisions, dataset, &calendar, &scfg, false, eval_cutoff);
        sensitivity.push(SensitivityRow {
            label: label.into(),
            delay_secs: scfg.approval_delay_secs,
            spread_multiplier: scfg.spread_multiplier,
            capped_net_cents: sc.summary.net_pnl_cents,
            uncapped_net_cents: su.summary.net_pnl_cents,
            capped_fills: sc.summary.trade_count,
            uncapped_fills: su.summary.trade_count,
        });
    }

    let chronology = verify_chronology(dataset, cfg, None)?;
    let combined_capped = capped_out.summary.net_pnl_cents - cfg.research_expense_cents;
    let combined_uncapped = uncapped_out.summary.net_pnl_cents - cfg.research_expense_cents;

    let mut warnings = vec![];
    if !chronology.passed {
        warnings.push("Chronology prefix-invariance check FAILED. Inspect look-ahead leaks.".into());
    }
    if quarantined_events > 0 {
        warnings.push(format!(
            "{quarantined_events} event versions were quarantined due to missing or invalid availability clocks."
        ));
    }
    if walk_forward.adaptive_windows {
        warnings.push(walk_forward.note.clone());
    }
    if capped_out.summary.trade_count < 20 {
        warnings.push(format!(
            "Small capped trade sample ({} trades). Statistical uncertainty is wide; do not promote on sparse trades.",
            capped_out.summary.trade_count
        ));
    }
    if bootstrap.iter().any(|b| b.ci95_includes_zero) {
        warnings.push("At least one 95% block-bootstrap confidence interval includes zero.".into());
    }
    if random_controls
        .capped_p_value
        .is_some_and(|p| p > 0.05)
    {
        warnings.push("Capped strategy did not beat matched random controls at p <= 0.05.".into());
    }
    if cfg.variants_tried > 1 {
        warnings.push(format!(
            "{} configuration variants tried in this workspace (Bailey et al. overfitting risk increases with multiple testing).",
            cfg.variants_tried
        ));
    }

    // Saved runs are keyed by ID. A fast sweep can finish several
    // configurations for the same dataset in a single second.
    let created = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(err)?;
    let created_at = created.as_secs() as i64;
    let id_seed = serde_json::to_vec(&(
        &dataset.name,
        created.as_nanos(),
        eval_cutoff,
        cfg,
        decisions.len(),
    ))
    .map_err(err)?;
    let id = format!("bt-{}", &digest(&id_seed)[..16]);

    Ok(BacktestReport {
        id,
        dataset_name: if dataset.name.is_empty() {
            "Unnamed historical dataset".into()
        } else {
            dataset.name.clone()
        },
        created_at,
        eval_cutoff,
        config: cfg.clone(),
        quarantined_events,
        resolved_decisions: decisions.len(),
        underlying_research,
        model_comparison,
        horizon_10_comparison,
        uncapped_ledger: uncapped_out.summary,
        capped_ledger: capped_out.summary,
        walk_forward,
        random_controls,
        bootstrap,
        concentration_capped,
        concentration_uncapped,
        sensitivity,
        chronology,
        research_expense_cents: cfg.research_expense_cents,
        combined_capped_net_cents: combined_capped,
        combined_uncapped_net_cents: combined_uncapped,
        warnings,
    })
}

pub fn load_dataset_or_batch(bytes: &[u8], fallback_name: &str) -> R<BacktestDataset> {
    if let Ok(ds) = serde_json::from_slice::<BacktestDataset>(bytes) {
        if !ds.decisions.is_empty() || !ds.event_versions.is_empty() {
            ds.validate()?;
            return Ok(ds);
        }
    }
    let batch: Batch = serde_json::from_slice(bytes).map_err(err)?;
    let ds = BacktestDataset::from_batch(fallback_name, &batch);
    ds.validate()?;
    Ok(ds)
}

pub fn run_cli(args: &[String]) -> R<()> {
    match args.first().map(String::as_str) {
        Some("--backtest-example") => {
            if args.len() != 2 {
                return Err("Use --backtest-example OUTPUT.json".into());
            }
            let ds = BacktestDataset::example();
            let bytes = serde_json::to_vec_pretty(&ds).map_err(err)?;
            let mut f = fs::File::create_new(&args[1]).map_err(err)?;
            f.write_all(&bytes).map_err(err)?;
            println!(
                "Wrote sample historical backtest dataset ({} decisions, {} event versions, {} option quotes) to {}.",
                ds.decisions.len(),
                ds.event_versions.len(),
                ds.option_quotes.len(),
                args[1]
            );
            Ok(())
        }
        Some("--backtest-verify") => {
            let Some(input) = args.get(1) else {
                return Err("Use --backtest-verify INPUT.json [--cutoff UNIX_SECS] [--max-open-positions N]".into());
            };
            let mut cutoff = None;
            let mut cfg = BacktestConfig::default();
            let mut rest = &args[2..];
            while let Some((flag, tail)) = rest.split_first() {
                match flag.as_str() {
                    "--max-open-positions" => {
                        let v = tail.first().ok_or("--max-open-positions requires a count")?;
                        cfg.max_open_positions = v.parse().map_err(err)?;
                        rest = &tail[1..];
                    }
                    "--cutoff" => {
                        let v = tail.first().ok_or("--cutoff requires Unix seconds")?;
                        cutoff = Some(v.parse::<i64>().map_err(err)?);
                        rest = &tail[1..];
                    }
                    _ => return Err(format!("Unknown flag {flag}").into()),
                }
            }
            if fs::metadata(input).map_err(err)?.len() > 64_000_000 {
                return Err("Dataset over 64 MB".into());
            }
            let bytes = fs::read(input).map_err(err)?;
            let ds = load_dataset_or_batch(&bytes, input)?;
            let chk = verify_chronology(&ds, &cfg, cutoff)?;
            println!("{}", serde_json::to_string_pretty(&chk).map_err(err)?);
            if !chk.passed {
                return Err("Chronology prefix-invariance failed".into());
            }
            Ok(())
        }
        Some("--backtest") => {
            if args.len() < 3 {
                return Err("Use --backtest INPUT.json OUTPUT.json [--cap-cents N] [--starting-cash-cents N] [--controls N] [--delay-secs N] [--spread-mult F] [--research-cost-cents N] [--hold-sessions N] [--max-open-positions N]".into());
            }
            let input = &args[1];
            let output = &args[2];
            let mut cfg = BacktestConfig::default();
            let mut rest = &args[3..];
            while let Some((flag, tail)) = rest.split_first() {
                let val = tail.first().ok_or_else(|| format!("{flag} needs a value"))?;
                match flag.as_str() {
                    "--cap-cents" => cfg.cap_cents = val.parse().map_err(err)?,
                    "--starting-cash-cents" => cfg.starting_cash_cents = val.parse().map_err(err)?,
                    "--controls" => cfg.random_controls = val.parse().map_err(err)?,
                    "--delay-secs" => cfg.approval_delay_secs = val.parse().map_err(err)?,
                    "--spread-mult" => cfg.spread_multiplier = val.parse().map_err(err)?,
                    "--research-cost-cents" => cfg.research_expense_cents = val.parse().map_err(err)?,
                    "--max-open-positions" => cfg.max_open_positions = val.parse().map_err(err)?,
                    "--hold-sessions" => cfg.hold_sessions = val.parse().map_err(err)?,
                    _ => return Err(format!("Unknown backtest option {flag}").into()),
                }
                rest = &tail[1..];
            }
            if fs::metadata(input).map_err(err)?.len() > 64_000_000 {
                return Err("Dataset over 64 MB".into());
            }
            let bytes = fs::read(input).map_err(err)?;
            let ds = load_dataset_or_batch(&bytes, input)?;
            let report = run_backtest(&ds, &cfg)?;
            let out_bytes = serde_json::to_vec_pretty(&report).map_err(err)?;
            let mut f = fs::File::create_new(output).map_err(err)?;
            f.write_all(&out_bytes).map_err(err)?;
            println!(
                "Backtest {} | decisions={} | capped net={}c ({} fills, dd={}c) | uncapped net={}c ({} fills) | chronology={}",
                report.id,
                report.resolved_decisions,
                report.capped_ledger.net_pnl_cents,
                report.capped_ledger.trade_count,
                report.capped_ledger.max_drawdown_cents,
                report.uncapped_ledger.net_pnl_cents,
                report.uncapped_ledger.trade_count,
                if report.chronology.passed { "PASS" } else { "FAIL" }
            );
            Ok(())
        }
        _ => Err("Unknown backtest command".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_version_selection_respects_usable_at_withdrawals_and_quarantine() {
        let mut ds = BacktestDataset::example();
        // Inject an event missing validated_at -> must quarantine
        ds.event_versions.push(EventVersion {
            event_id: "BAD-1".into(),
            matter_id: None,
            revision: 1,
            issuer_id: "ISS-ALDR".into(),
            ticker: "ALDR".into(),
            family: "legal".into(),
            sector: Some("Financial".into()),
            event_at: 1791814500,
            public_at: 1791814500,
            first_seen_at: 1791814500,
            parsed_at: 1791814500,
            validated_at: 0,
            usable_at: None,
            status: "verified".into(),
            signal: Some(-0.9),
            evidence: "Missing validation timestamp".into(),
            ..Default::default()
        });
        let (dec, q_count) = build_resolved_timeline(&ds, i64::MAX);
        assert_eq!(q_count, 1);
        // On session 2, ISS-CRST rev 2 withdrew EV-ISS-CRST-2 before decision time, so legal/footnotes signal is None
        let s2_crst = dec
            .iter()
            .find(|d| d.issuer_id == "ISS-CRST" && d.at == ds.decisions[2 * 12 + 2].at)
            .unwrap();
        assert_eq!(s2_crst.signals[2], None);
        // On session 4, ISS-ALDR had a withdrawal revision usable 2 hours AFTER decision -> rev 1 still active at decision!
        let s4_aldr = dec
            .iter()
            .find(|d| d.issuer_id == "ISS-ALDR" && d.at == ds.decisions[4 * 12].at)
            .unwrap();
        assert!(s4_aldr.signals[0].is_some());
    }

    #[test]
    fn sample_backtest_runs_chronology_dual_ledgers_and_validation() {
        let ds = BacktestDataset::example();
        let cfg = BacktestConfig {
            random_controls: 50,
            bootstrap_iters: 50,
            ..Default::default()
        };
        let report = run_backtest(&ds, &cfg).unwrap();
        assert!(report.chronology.passed, "{:?}", report.chronology.mismatches);
        assert!(report.capped_ledger.funnel.total_observations > 0);
        // Capped ledger rejects $0.49 contracts under $10 budget while uncapped executes more trades
        assert!(
            report.capped_ledger.funnel.rejections_by_reason.get("Cost limit").copied().unwrap_or(0) > 0
        );
        assert!(
            report.uncapped_ledger.trade_count > report.capped_ledger.trade_count,
            "uncapped={} capped={} | uncap_trades={:?} | cap_trades={:?}",
            report.uncapped_ledger.trade_count,
            report.capped_ledger.trade_count,
            report.uncapped_ledger.trades,
            report.capped_ledger.trades
        );
        // Corporate action excluded ISS-KEST
        assert!(
            report.uncapped_ledger.funnel.rejections_by_reason.get("Corporate action").copied().unwrap_or(0) > 0
        );
        assert!(!report.walk_forward.folds.is_empty());
        assert_eq!(report.random_controls.iterations, 50);
        assert_eq!(report.bootstrap.len(), 4);
        assert_eq!(report.sensitivity.len(), 4);
    }

    #[test]
    fn simultaneous_entries_and_exits_respect_capacity_and_reconcile_cash() {
        let mut ds = BacktestDataset::example();
        let start = ds.decisions[0].at;
        ds.decisions.retain(|d| d.at == start);
        let cfg = BacktestConfig {
            starting_cash_cents: 500_000,
            cap_cents: 500_000,
            max_open_positions: 3,
            random_controls: 0,
            bootstrap_iters: 0,
            ..Default::default()
        };
        let target = SessionCalendar::default()
            .target_exit(start, 3)
            .unwrap()
            .target_utc;
        // One contract gets its first executable bid after its peers already sold.
        for q in &mut ds.option_quotes {
            if q.underlying == "CRST" && q.at == target {
                q.at += 30;
            }
        }
        let report = run_backtest(&ds, &cfg).unwrap();
        assert!(report.chronology.passed);
        for ledger in [&report.capped_ledger, &report.uncapped_ledger] {
            assert_eq!(ledger.funnel.filled_entries, 3);
            assert_eq!(ledger.equity_curve[0].open_positions, 3);
            assert!(ledger.funnel.rejections_by_reason["Position limit"] > 0);
            assert_eq!(
                ledger
                    .trades
                    .iter()
                    .filter(|t| t.exit_at == Some(target))
                    .count(),
                2
            );
            let last = ledger.equity_curve.last().unwrap();
            assert_eq!(last.at, target + 30);
            assert_eq!(last.open_positions, 0);
            assert_eq!(ledger.ending_equity_cents, ledger.ending_cash_cents);
            assert_eq!(
                ledger.net_pnl_cents,
                ledger.trades.iter().map(|t| t.net_pnl_cents).sum::<i64>()
            );
        }
    }

    #[test]
    fn delayed_entries_change_equity_only_when_filled() {
        let ds = BacktestDataset::example();
        let start = ds.decisions[0].at;
        let cfg = BacktestConfig {
            approval_delay_secs: 60,
            max_open_positions: 3,
            ..Default::default()
        };
        let (decisions, _) = build_resolved_timeline(&ds, start);
        let replay = |cutoff| {
            simulate_ledger(
                &decisions,
                &ds,
                &SessionCalendar::default(),
                &cfg,
                true,
                cutoff,
            )
            .summary
        };
        let before = replay(start + 59);
        assert_eq!(before.trade_count, 0);
        assert_eq!(before.ending_cash_cents, cfg.starting_cash_cents);
        let filled = replay(start + 60);
        assert_eq!(filled.equity_curve[0].open_positions, 0);
        assert_eq!(filled.equity_curve[0].cash_cents, cfg.starting_cash_cents);
        assert_eq!(filled.equity_curve[1].open_positions, 1);
        assert_eq!(filled.trades[0].decision_at, start);
        assert_eq!(filled.trades[0].entry_at, start + 60);
        assert!(
            verify_chronology(&ds, &cfg, Some(start + 59))
                .unwrap()
                .passed
        );
    }

    #[test]
    fn later_archive_quotes_do_not_suppress_attached_entries() {
        let mut ds = BacktestDataset::example();
        let start = ds.decisions[0].at;
        let q = ds.option_quotes.remove(0);
        ds.decisions[0].option = Some(HistoricalContractCandidate {
            symbol: Some(q.symbol),
            expiry: q.expiry,
            strike: q.strike,
            right: q.right,
            bid: q.bid,
            ask: q.ask,
            delta: q.delta.unwrap(),
            size: q.ask_size,
            oi: q.oi,
            oi_date: q.oi_date,
            standard: q.standard,
            feed: q.feed,
            quote_at: start,
            spot_at: start,
            base_net: q.base_net.unwrap(),
            stress_net: q.stress_net.unwrap(),
            iv: q.iv,
            multiplier: q.multiplier,
        });
        let check = verify_chronology(&ds, &BacktestConfig::default(), Some(start)).unwrap();
        assert!(check.passed);
        assert_eq!(check.checked_intents, 2);
    }

    #[test]
    fn parity_cross_sectional_residualization_removes_factor_mean() {
        // 6 assets with exposures [beta, size]; residuals must have zero mean & zero correlation with factors
        let exposures = vec![
            vec![1.2, -0.5],
            vec![0.8, 0.3],
            vec![1.0, 0.0],
            vec![1.4, -0.8],
            vec![0.6, 0.9],
            vec![1.1, 0.1],
        ];
        let y: Vec<f64> = exposures
            .iter()
            .enumerate()
            .map(|(i, e)| 0.01 + 0.02 * e[0] - 0.01 * e[1] + (i as f64 - 2.5) * 0.001)
            .collect();
        let res = residualize_cross_section(&y, &exposures, 1e-8).unwrap();
        let mean = res.iter().sum::<f64>() / res.len() as f64;
        assert!(mean.abs() < 1e-6);
        let beta_dot: f64 = res.iter().zip(&exposures).map(|(r, e)| r * e[0]).sum();
        assert!(beta_dot.abs() < 1e-5);
    }

    #[test]
    fn february_baselines_and_multi_horizon_pass_chronology_and_skew_checks() {
        let mut ds = BacktestDataset::example();
        let cfg = BacktestConfig {
            random_controls: 0,
            bootstrap_iters: 0,
            ..Default::default()
        };
        let rep = run_backtest(&ds, &cfg).unwrap();
        assert!(rep.chronology.passed);
        for expected in ["Zero baseline", "Gap-only baseline", "Sector momentum baseline"] {
            assert!(
                rep.model_comparison.iter().any(|m| m.name == expected),
                "missing baseline {expected}"
            );
        }
        assert!(
            !rep.horizon_10_comparison.is_empty(),
            "10-session comparison should populate from causal stock quotes"
        );

        // Strict feed isolation: filtering on confirmed excludes indicative quotes
        let mut confirmed_cfg = cfg.clone();
        confirmed_cfg.feed_filter = "confirmed".into();
        let confirmed_rep = run_backtest(&ds, &confirmed_cfg).unwrap();
        assert_eq!(confirmed_rep.uncapped_ledger.trade_count, 0);

        // Strict 2-second quote skew rejection on attached option at default 5s freshness
        let start = ds.decisions[0].at;
        let q = ds.option_quotes[0].clone();
        ds.option_quotes.clear();
        ds.decisions[0].option = Some(HistoricalContractCandidate {
            symbol: Some(q.symbol),
            expiry: q.expiry,
            strike: q.strike,
            right: q.right,
            bid: q.bid,
            ask: q.ask,
            delta: q.delta.unwrap(),
            size: q.ask_size,
            oi: q.oi,
            oi_date: q.oi_date,
            standard: q.standard,
            feed: q.feed,
            quote_at: start,
            spot_at: start - 3, // > 2s skew!
            base_net: q.base_net.unwrap(),
            stress_net: q.stress_net.unwrap(),
            iv: q.iv,
            multiplier: q.multiplier,
        });
        let skew_rep = run_backtest(&ds, &cfg).unwrap();
        assert!(
            skew_rep
                .uncapped_ledger
                .funnel
                .rejections_by_reason
                .get("Check quote")
                .copied()
                .unwrap_or(0)
                > 0
        );

        // Delayed-receipt stock quotes (`at <= t < received_at`) must not alter prior gap_only/sector_momentum
        let mut ds_delayed = BacktestDataset::example();
        let cut = ds_delayed.decisions[ds_delayed.decisions.len() / 2].at;
        let first_tkr = ds_delayed.decisions[0].ticker.clone();
        let first_iss = ds_delayed.decisions[0].issuer_id.clone();
        ds_delayed.stock_quotes.push(HistoricalStockQuote {
            received_at: Some(cut + 120),
            ticker: first_tkr,
            issuer_id: first_iss,
            at: cut - 5,
            bid: 999.0,
            ask: 1001.0,
            close: Some(1000.0),
            total_return_factor: Some(1.0),
        });
        let delayed_chk = verify_chronology(&ds_delayed, &cfg, Some(cut)).unwrap();
        assert!(delayed_chk.passed, "{:?}", delayed_chk.mismatches);
    }
}
