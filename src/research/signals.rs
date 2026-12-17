//! Built-in end-to-end signal generator combining Tempus TFT (ONNX),
//! NeoQuasar/Kronos-small, and amazon/chronos-bolt-small, followed by causal
//! beta/sector/SMB neutralization, Black-Litterman + constrained MVO optimization,
//! Section 6 American option selection/pricing, and DeepGreen ledger batch emission.

mod tempus_v31;
mod tempus_v32;
pub(crate) use tempus_v32::{Positioning, NAME as NEXTGEN};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tempus {
    #[default]
    NextGen,
    T217,
    Legacy,
}

use crate::{
    alpaca::{Api, Paper},
    alpha::{
        run_alpha_and_optimize, zscore_ddof0, AlphaConfig, AlphaPortfolioInput,
        AlphaRunOutput, AssetAlphaInput,
    },
    backtest::BacktestDataset,
    calendar::{et_offset_secs, SessionCalendar},
    chronos::ChronosBoltModel,
    engine::{symbol, Batch, Quote, Row, R},
    environment as env,
    kronos::{KronosModel, OhlcvBar},
    now, pricing, sources,
    screen::Screen,
    store::err,
    tft,
};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicI64, Ordering},
        Mutex, OnceLock,
    },
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventEvidenceInput {
    #[serde(default)]
    pub legal: Option<f64>,
    #[serde(default)]
    pub earnings: Option<f64>,
    #[serde(default)]
    pub footnotes: Option<f64>,
    #[serde(default)]
    pub insiders: Option<f64>,
    #[serde(default)]
    pub bdc: Option<f64>,
    #[serde(default)]
    pub sentiment: Option<f64>,
    pub event_at: i64,
    pub evidence: String,
    #[serde(default)]
    pub verified: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptionCandidateInput {
    pub expiry: String,
    pub strike: i64,
    pub right: String,
    pub bid: i64,
    pub ask: i64,
    pub delta: f64,
    pub size: i64,
    pub oi: i64,
    pub standard: bool,
    pub feed: String,
    pub quote_at: i64,
    pub spot_at: i64,
    #[serde(default)]
    pub spot_mid: Option<f64>,
    #[serde(default)]
    pub iv: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TickerHistoryInput {
    pub ticker: String,
    #[serde(default = "default_sector")]
    pub sector: String,
    #[serde(default)]
    pub market_cap: Option<f64>,
    #[serde(default)]
    pub shares_outstanding: Option<f64>,
    pub bars: Vec<OhlcvBar>,
    #[serde(default)]
    pub event: Option<EventEvidenceInput>,
    #[serde(default)]
    pub options: Vec<OptionCandidateInput>,
}

fn default_sector() -> String {
    "Other".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalStudyInput {
    pub as_of: i64,
    #[serde(default)]
    pub risk_free_rate: Option<f64>,
    #[serde(default)]
    pub vix_close: Option<f64>,
    #[serde(default)]
    pub benchmark_bars: Vec<OhlcvBar>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cftc_043602: Vec<Positioning>,
    pub tickers: Vec<TickerHistoryInput>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalGenConfig {
    #[serde(skip)]
    pub tempus: Tempus,
    pub local_reviews: BTreeSet<String>,
    pub horizon: usize,
    pub kronos_samples: usize,
    pub kronos_seed: u64,
    pub weight_tft: f64,
    pub weight_kronos: f64,
    pub weight_chronos: f64,
    pub allow_indicative: bool,
    pub budget_cents: i64,
    pub iv_shock: f64,
    pub spread_multiplier: f64,
    pub fee_cents_per_contract: i64,
    pub alpha: AlphaConfig,
}

impl Default for SignalGenConfig {
    fn default() -> Self {
        Self {
            tempus: Tempus::NextGen,
            local_reviews: BTreeSet::new(),
            horizon: 3,
            kronos_samples: 2,
            kronos_seed: 42,
            weight_tft: 0.40,
            weight_kronos: 0.30,
            weight_chronos: 0.30,
            allow_indicative: true,
            budget_cents: crate::engine::MAX_BUDGET - crate::engine::RESERVE,
            iv_shock: 0.10,
            spread_multiplier: 2.0,
            fee_cents_per_contract: 65,
            alpha: AlphaConfig::default(),
        }
    }
}

struct CachedNativeModels {
    root: PathBuf,
    chronos: Option<ChronosBoltModel>,
    kronos: Option<KronosModel>,
}

fn native_model_cache() -> &'static Mutex<Option<CachedNativeModels>> {
    static CACHE: OnceLock<Mutex<Option<CachedNativeModels>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn with_native_models<F, ROut>(models_root: &Path, f: F) -> R<ROut>
where
    F: FnOnce(Option<&ChronosBoltModel>, Option<&KronosModel>) -> R<ROut>,
{
    let mut guard = native_model_cache()
        .lock()
        .map_err(|_| "Model cache lock poisoned")?;
    let needs_reload = guard.as_ref().is_none_or(|c| c.root != models_root);
    if needs_reload {
        let chronos_cfg_p = models_root.join("chronos-bolt-small.config.json");
        let chronos_w_p = models_root.join("chronos-bolt-small.safetensors");
        let chronos = if chronos_cfg_p.is_file() && chronos_w_p.is_file() {
            ChronosBoltModel::load(&chronos_cfg_p, &chronos_w_p).ok()
        } else {
            None
        };
        let tok_cfg_p = models_root.join("Kronos-Tokenizer-base/config.json");
        let tok_w_p = models_root.join("Kronos-Tokenizer-base/model.safetensors");
        let kro_cfg_p = models_root.join("Kronos-small.config.json");
        let kro_w_p = models_root.join("Kronos-small.safetensors");
        let kronos = if tok_cfg_p.is_file()
            && tok_w_p.is_file()
            && kro_cfg_p.is_file()
            && kro_w_p.is_file()
        {
            KronosModel::load(&tok_cfg_p, &tok_w_p, &kro_cfg_p, &kro_w_p).ok()
        } else {
            None
        };
        *guard = Some(CachedNativeModels {
            root: models_root.to_path_buf(),
            chronos,
            kronos,
        });
    }
    let cached = guard.as_ref().unwrap();
    f(cached.chronos.as_ref(), cached.kronos.as_ref())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelDetailRow {
    pub ticker: String,
    pub close: f64,
    pub tft_r_hat_h: Option<f64>,
    pub tft_sigma_h: Option<f64>,
    pub kronos_r_hat_h: Option<f64>,
    pub kronos_sigma_h: Option<f64>,
    pub chronos_r_hat_h: Option<f64>,
    pub chronos_sigma_h: Option<f64>,
    pub ensemble_r_hat_h: f64,
    pub ensemble_sigma_h: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalGenerationOutput {
    pub as_of: i64,
    pub models_used: Vec<String>,
    pub model_warnings: Vec<String>,
    pub details: Vec<ModelDetailRow>,
    pub alpha: AlphaRunOutput,
    pub batch: Batch,
    #[serde(default)]
    pub screens: Vec<Screen>,
}

#[derive(Clone, Deserialize, Default)]
struct FeatureScaleEntry {
    mean: f64,
    scale: f64,
}

const LIVE_UNIVERSE_CAP: usize = 150;

/// Multi-sector US liquid equity seed list matching the `main`-branch universe criteria.
const MAIN_UNIVERSE_ENTRIES: &[(&str, &str)] = &[
    // Technology
    ("AAPL", "Technology"), ("MSFT", "Technology"), ("NVDA", "Technology"), ("AVGO", "Technology"),
    ("ORCL", "Technology"), ("CRM", "Technology"), ("ADBE", "Technology"), ("AMD", "Technology"),
    ("QCOM", "Technology"), ("TXN", "Technology"), ("INTC", "Technology"), ("CSCO", "Technology"),
    ("IBM", "Technology"), ("AMAT", "Technology"), ("MU", "Technology"), ("LRCX", "Technology"),
    ("KLAC", "Technology"), ("SNPS", "Technology"), ("CDNS", "Technology"), ("PANW", "Technology"),
    ("CRWD", "Technology"), ("NOW", "Technology"), ("PLTR", "Technology"), ("ANET", "Technology"),
    ("ACN", "Technology"), ("MRVL", "Technology"), ("ADI", "Technology"), ("FTNT", "Technology"),
    // Communication
    ("GOOGL", "Communication"), ("META", "Communication"), ("NFLX", "Communication"), ("DIS", "Communication"),
    ("TMUS", "Communication"), ("VZ", "Communication"), ("T", "Communication"), ("CMCSA", "Communication"),
    ("CHTR", "Communication"), ("EA", "Communication"), ("TTWO", "Communication"), ("SPOT", "Communication"),
    // Consumer_Discretionary
    ("AMZN", "Consumer_Discretionary"), ("TSLA", "Consumer_Discretionary"), ("HD", "Consumer_Discretionary"),
    ("MCD", "Consumer_Discretionary"), ("LOW", "Consumer_Discretionary"), ("NKE", "Consumer_Discretionary"),
    ("SBUX", "Consumer_Discretionary"), ("BKNG", "Consumer_Discretionary"), ("TJX", "Consumer_Discretionary"),
    ("CMG", "Consumer_Discretionary"), ("MAR", "Consumer_Discretionary"), ("HLT", "Consumer_Discretionary"),
    ("GM", "Consumer_Discretionary"), ("F", "Consumer_Discretionary"), ("ABNB", "Consumer_Discretionary"),
    ("ORLY", "Consumer_Discretionary"), ("AZO", "Consumer_Discretionary"), ("RCL", "Consumer_Discretionary"),
    // Consumer_Staples
    ("WMT", "Consumer_Staples"), ("COST", "Consumer_Staples"), ("PG", "Consumer_Staples"), ("KO", "Consumer_Staples"),
    ("PEP", "Consumer_Staples"), ("PM", "Consumer_Staples"), ("MO", "Consumer_Staples"), ("MDLZ", "Consumer_Staples"),
    ("CL", "Consumer_Staples"), ("TGT", "Consumer_Staples"), ("KR", "Consumer_Staples"), ("SYY", "Consumer_Staples"),
    // Financial
    ("BRK.B", "Financial"), ("JPM", "Financial"), ("V", "Financial"), ("MA", "Financial"),
    ("BAC", "Financial"), ("WFC", "Financial"), ("GS", "Financial"), ("MS", "Financial"),
    ("C", "Financial"), ("BLK", "Financial"), ("SCHW", "Financial"), ("AXP", "Financial"),
    ("SPGI", "Financial"), ("PGR", "Financial"), ("CB", "Financial"), ("COF", "Financial"),
    ("USB", "Financial"), ("PYPL", "Financial"), ("COIN", "Financial"), ("HOOD", "Financial"),
    // Healthcare
    ("LLY", "Healthcare"), ("UNH", "Healthcare"), ("JNJ", "Healthcare"), ("ABBV", "Healthcare"),
    ("MRK", "Healthcare"), ("TMO", "Healthcare"), ("ABT", "Healthcare"), ("DHR", "Healthcare"),
    ("PFE", "Healthcare"), ("AMGN", "Healthcare"), ("ISRG", "Healthcare"), ("GILD", "Healthcare"),
    ("VRTX", "Healthcare"), ("REGN", "Healthcare"), ("BMY", "Healthcare"), ("BSX", "Healthcare"),
    ("SYK", "Healthcare"), ("ELV", "Healthcare"), ("CVS", "Healthcare"), ("CI", "Healthcare"),
    // Industrials
    ("GE", "Industrials"), ("CAT", "Industrials"), ("RTX", "Industrials"), ("HON", "Industrials"),
    ("UNP", "Industrials"), ("BA", "Industrials"), ("LMT", "Industrials"), ("DE", "Industrials"),
    ("UPS", "Industrials"), ("FDX", "Industrials"), ("ETN", "Industrials"), ("GEV", "Industrials"),
    ("NOC", "Industrials"), ("GD", "Industrials"), ("CSX", "Industrials"), ("DAL", "Industrials"),
    ("UAL", "Industrials"), ("URI", "Industrials"),
    // Energy
    ("XOM", "Energy"), ("CVX", "Energy"), ("COP", "Energy"), ("SLB", "Energy"),
    ("EOG", "Energy"), ("MPC", "Energy"), ("PSX", "Energy"), ("VLO", "Energy"),
    ("OXY", "Energy"), ("HAL", "Energy"), ("KMI", "Energy"), ("WMB", "Energy"),
    // Materials
    ("LIN", "Materials"), ("APD", "Materials"), ("SHW", "Materials"), ("FCX", "Materials"),
    ("NEM", "Materials"), ("NUE", "Materials"), ("DOW", "Materials"), ("DD", "Materials"),
    // Real_Estate
    ("PLD", "Real_Estate"), ("AMT", "Real_Estate"), ("EQIX", "Real_Estate"), ("SPG", "Real_Estate"),
    ("O", "Real_Estate"), ("PSA", "Real_Estate"), ("WELL", "Real_Estate"), ("DLR", "Real_Estate"),
    // Utilities
    ("NEE", "Utilities"), ("SO", "Utilities"), ("DUK", "Utilities"), ("CEG", "Utilities"),
    ("VST", "Utilities"), ("AEP", "Utilities"), ("SRE", "Utilities"), ("EXC", "Utilities"),
];

fn infer_sector_from_name(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if low.contains("reit") || low.contains("real estate") || low.contains("realty") || low.contains("prologis") {
        "Real_Estate"
    } else if low.contains("bank") || low.contains("financ") || low.contains("bancorp") || low.contains("insur") || low.contains("capital") {
        "Financial"
    } else if low.contains("pharma") || low.contains("biotech") || low.contains("therap") || low.contains("health") || low.contains("medical") {
        "Healthcare"
    } else if low.contains("semicon") || low.contains("softw") || low.contains("tech") || low.contains("micro") || low.contains("cyber") {
        "Technology"
    } else if low.contains("oil") || low.contains("petrol") || low.contains("energy") || low.contains("drilling") || low.contains("pipeline") {
        "Energy"
    } else if low.contains("utilit") || low.contains("electric") || low.contains("power") || low.contains("water") {
        "Utilities"
    } else if low.contains("media") || low.contains("telecom") || low.contains("communic") || low.contains("broadcast") {
        "Communication"
    } else if low.contains("aerospace") || low.contains("defense") || low.contains("airline") || low.contains("rail") || low.contains("industr") || low.contains("machin") {
        "Industrials"
    } else if low.contains("mining") || low.contains("gold") || low.contains("steel") || low.contains("chem") || low.contains("copper") || low.contains("metal") {
        "Materials"
    } else if low.contains("food") || low.contains("beverage") || low.contains("grocery") || low.contains("tobacco") {
        "Consumer_Staples"
    } else if low.contains("retail") || low.contains("motor") || low.contains("hotel") || low.contains("apparel") || low.contains("cruise") || low.contains("restaurant") {
        "Consumer_Discretionary"
    } else {
        "Other"
    }
}

pub(crate) fn sector_for_symbol(sym: &str, asset_name: Option<&str>) -> String {
    if let Some(&(_, sec)) = MAIN_UNIVERSE_ENTRIES.iter().find(|&&(s, _)| s == sym) {
        return sec.to_string();
    }
    if let Some(name) = asset_name {
        return infer_sector_from_name(name).to_string();
    }
    "Other".to_string()
}

/// Normalize arbitrary SIC/GICS sector labels strictly onto valid Tempus TFT `sic_sector` categories.
fn normalize_sector(raw: &str, schema: &tft::Schema) -> String {
    if schema.sectors().contains_key(raw) {
        return raw.to_string();
    }
    let trimmed_underscore = raw.trim().replace(' ', "_");
    if schema.sectors().contains_key(&trimmed_underscore) {
        return trimmed_underscore;
    }
    let low = raw.to_ascii_lowercase();
    let candidate = if low.contains("real estate") || low.contains("real_estate") || low.contains("reit") || low.contains("property") {
        "Real_Estate"
    } else if low.contains("comm") || low.contains("media") || low.contains("telecom") || low.contains("entertain") || low.contains("broadcast") || low.contains("publish") {
        "Communication"
    } else if low.contains("staple") || low.contains("non-durable") || low.contains("food") || low.contains("beverage") || low.contains("grocery") || low.contains("tobacco") || low.contains("household") {
        "Consumer_Staples"
    } else if low.contains("discretionary") || low.contains("durable") || low.contains("retail") || low.contains("auto") || low.contains("apparel") || low.contains("hotel") || low.contains("restaurant") || low.contains("leisure") || low.contains("service") {
        "Consumer_Discretionary"
    } else if low.contains("tech") || low.contains("software") || low.contains("semicon") || low.contains("computer") || low.contains("electronic") || low.contains("cloud") || low.contains("cyber") {
        "Technology"
    } else if low.contains("financ") || low.contains("bank") || low.contains("insur") || low.contains("invest") || low.contains("capital") || low.contains("credit") || low.contains("broker") {
        "Financial"
    } else if low.contains("health") || low.contains("pharma") || low.contains("biotech") || low.contains("medical") || low.contains("hospital") {
        "Healthcare"
    } else if low.contains("energy") || low.contains("oil") || low.contains("gas") || low.contains("petrol") || low.contains("drilling") || low.contains("pipeline") {
        "Energy"
    } else if low.contains("utilit") || low.contains("electric") || low.contains("water") || low.contains("power") {
        "Utilities"
    } else if low.contains("material") || low.contains("basic") || low.contains("chem") || low.contains("metal") || low.contains("mining") || low.contains("steel") || low.contains("paper") {
        "Materials"
    } else if low.contains("industr") || low.contains("transport") || low.contains("airline") || low.contains("freight") || low.contains("rail") || low.contains("aerospace") || low.contains("machin") || low.contains("defense") || low.contains("construct") {
        "Industrials"
    } else {
        "Other"
    };
    if schema.sectors().contains_key(candidate) {
        candidate.to_string()
    } else if schema.sectors().contains_key("Other") {
        "Other".to_string()
    } else {
        schema.sectors().keys().next().cloned().unwrap_or_else(|| "Other".to_string())
    }
}

fn load_scaler(models_root: &Path) -> BTreeMap<String, FeatureScaleEntry> {
    let candidates = [
        tft::resolve_tft_dir(models_root).join("scaler.json"),
        models_root.join("scaler.json"),
    ];
    for p in candidates {
        if p.is_file() {
            if let Ok(bytes) = fs::read(p) {
                if let Ok(m) = serde_json::from_slice::<BTreeMap<String, FeatureScaleEntry>>(&bytes) {
                    return m;
                }
            }
        }
    }
    BTreeMap::new()
}

/// Computes strictly causal per-bar technical + sentiment feature maps over `bars` (`<= as_of`).
fn build_causal_tft_row(
    item: &TickerHistoryInput,
    bars: &[&OhlcvBar],
    as_of: i64,
    schema: &tft::Schema,
    scaler: &BTreeMap<String, FeatureScaleEntry>,
) -> R<tft::Prepared> {
    let event = item.event.as_ref().filter(|e| e.event_at <= as_of);
    build_tft_features(item, bars, schema, scaler, event, &SessionCalendar::default())
}

struct RawEncoder {
    rows: Vec<Vec<f64>>,
    target_scale: [f32; 2],
}

fn raw_encoder(
    item: &TickerHistoryInput,
    bars: &[&OhlcvBar],
    schema: &tft::Schema,
    event: Option<&EventEvidenceInput>,
) -> R<RawEncoder> {
    let n = bars.len();
    if n < tft::ENCODER {
        return Err(format!(
            "Ticker {} needs at least {} causal bars for TFT (got {n})",
            item.ticker,
            tft::ENCODER
        ));
    }
    let start = n - tft::ENCODER;
    let enc_bars = &bars[start..n];

    let closes: Vec<f64> = bars.iter().map(|b| b.close.max(1e-4)).collect();
    let highs: Vec<f64> = bars.iter().map(|b| b.high.max(b.close).max(1e-4)).collect();
    let lows: Vec<f64> = bars.iter().map(|b| b.low.min(b.close).max(1e-4)).collect();
    let vols: Vec<f64> = bars.iter().map(|b| b.volume.max(0.0)).collect();

    // Target scale over the 30-step encoder window: EncoderNormalizer(transformation='log')
    let enc_logs: Vec<f64> = enc_bars.iter().map(|b| b.close.max(1e-4).ln()).collect();
    let log_mean = enc_logs.iter().sum::<f64>() / enc_logs.len() as f64;
    let log_var = enc_logs
        .iter()
        .map(|v| (v - log_mean).powi(2))
        .sum::<f64>()
        / enc_logs.len() as f64;
    let log_std = log_var.sqrt().max(1e-4);

    // Causal EMAs over full available causal history up to `as_of`
    let mut ema5 = vec![closes[0]; n];
    let mut ema10 = vec![closes[0]; n];
    let mut ema13 = vec![closes[0]; n];
    let mut obv_s = vec![0.0_f64; n];
    for t in 1..n {
        ema5[t] = (2.0 / 6.0) * closes[t] + (1.0 - 2.0 / 6.0) * ema5[t - 1];
        ema10[t] = (2.0 / 11.0) * closes[t] + (1.0 - 2.0 / 11.0) * ema10[t - 1];
        ema13[t] = (2.0 / 14.0) * closes[t] + (1.0 - 2.0 / 14.0) * ema13[t - 1];
        obv_s[t] = obv_s[t - 1]
            + if closes[t] > closes[t - 1] {
                vols[t]
            } else if closes[t] < closes[t - 1] {
                -vols[t]
            } else {
                0.0
            };
    }

    let rsi_at = |t: usize, period: usize| -> f64 {
        let s = t.saturating_sub(period);
        let mut gain = 0.0;
        let mut loss = 0.0;
        for j in (s + 1)..=t {
            let d = closes[j] - closes[j - 1];
            if d > 0.0 {
                gain += d;
            } else {
                loss -= d;
            }
        }
        let tot = gain + loss;
        if tot <= 1e-12 {
            50.0
        } else {
            100.0 * gain / tot
        }
    };

    let stoch_k_at = |t: usize, period: usize| -> f64 {
        let s = t.saturating_sub(period - 1);
        let hi = highs[s..=t].iter().copied().fold(f64::MIN, f64::max);
        let lo = lows[s..=t].iter().copied().fold(f64::MAX, f64::min);
        let span = hi - lo;
        if span <= 1e-12 {
            50.0
        } else {
            100.0 * (closes[t] - lo) / span
        }
    };

    // Precompute raw encoder feature matrix [ENCODER][WIDTH]
    let width = tft::WIDTH;
    let mut raw_enc = vec![vec![0.0_f64; width]; tft::ENCODER];
    let names = schema.names();

    for (enc_i, abs_t) in (start..n).enumerate() {
        let bar_at = bars[abs_t].at;
        let c = closes[abs_t];
        let lr1 = if abs_t >= 1 { (c / closes[abs_t - 1]).ln() } else { 0.0 };
        let lr2 = if abs_t >= 2 { (c / closes[abs_t - 2]).ln() } else { lr1 };
        let lr3 = if abs_t >= 3 { (c / closes[abs_t - 3]).ln() } else { lr2 };

        let s5 = abs_t.saturating_sub(4);
        let sma5 = closes[s5..=abs_t].iter().sum::<f64>() / (abs_t - s5 + 1) as f64;
        let s10 = abs_t.saturating_sub(9);
        let mean10 = closes[s10..=abs_t].iter().sum::<f64>() / (abs_t - s10 + 1) as f64;
        let std10 = (closes[s10..=abs_t]
            .iter()
            .map(|x| (x - mean10).powi(2))
            .sum::<f64>()
            / (abs_t - s10 + 1) as f64)
            .sqrt();
        let bb_w = (4.0 * std10) / mean10.max(1e-4);

        let mut tr_sum = 0.0;
        for j in s5..=abs_t {
            let pc = if j > 0 { closes[j - 1] } else { closes[j] };
            let tr = (highs[j] - lows[j])
                .max((highs[j] - pc).abs())
                .max((lows[j] - pc).abs());
            tr_sum += tr;
        }
        let atr5 = tr_sum / (abs_t - s5 + 1) as f64 / c.max(1e-4);

        let mut lr_sq = 0.0;
        let mut lr_cnt = 0;
        for j in (s5.max(1))..=abs_t {
            let r = (closes[j] / closes[j - 1]).ln();
            lr_sq += r * r;
            lr_cnt += 1;
        }
        let real_vol5 = if lr_cnt > 0 {
            (lr_sq / lr_cnt as f64).sqrt()
        } else {
            0.01
        };

        let s20 = abs_t.saturating_sub(19);
        let avg_vol20 = vols[s20..=abs_t].iter().sum::<f64>() / (abs_t - s20 + 1) as f64;
        let dvols: Vec<f64> = (s20..=abs_t).map(|j| closes[j] * vols[j]).collect();
        let dv_mean = dvols.iter().sum::<f64>() / dvols.len() as f64;
        let dv_std = (dvols.iter().map(|d| (d - dv_mean).powi(2)).sum::<f64>()
            / dvols.len() as f64)
            .sqrt();
        let dv_z = if dv_std > 1e-6 {
            (*dvols.last().unwrap() - dv_mean) / dv_std
        } else {
            0.0
        };

        let sk = stoch_k_at(abs_t, 5);
        let sd = (0..=abs_t.min(2))
            .map(|back| stoch_k_at(abs_t - back, 5))
            .sum::<f64>()
            / (abs_t.min(2) + 1) as f64;
        let s7 = abs_t.saturating_sub(6);
        let hi7 = highs[s7..=abs_t].iter().copied().fold(f64::MIN, f64::max);
        let lo7 = lows[s7..=abs_t].iter().copied().fold(f64::MAX, f64::min);
        let will_r = if hi7 > lo7 {
            -100.0 * (hi7 - c) / (hi7 - lo7)
        } else {
            -50.0
        };

        // MFI-5
        let mut pos_mf = 0.0;
        let mut neg_mf = 0.0;
        for j in (s5.max(1))..=abs_t {
            let tp = (highs[j] + lows[j] + closes[j]) / 3.0;
            let tp_prev = (highs[j - 1] + lows[j - 1] + closes[j - 1]) / 3.0;
            let mf = tp * vols[j];
            if tp >= tp_prev {
                pos_mf += mf;
            } else {
                neg_mf += mf;
            }
        }
        let mfi5 = if pos_mf + neg_mf > 1e-6 {
            100.0 * pos_mf / (pos_mf + neg_mf)
        } else {
            50.0
        };

        let dt_et = DateTime::from_timestamp(bar_at + et_offset_secs(bar_at), 0)
            .unwrap_or(DateTime::UNIX_EPOCH);
        let dow = dt_et.weekday().num_days_from_monday() as f64;

        let active_event = event.filter(|e| e.event_at <= bar_at);
        let sent_mean = active_event.and_then(|e| e.sentiment).unwrap_or(0.0);
        let evt_flag = if active_event.is_some() { 1.0 } else { 0.0 };
        let days_since = active_event
            .map(|e| ((bar_at - e.event_at).max(0) as f64 / 86400.0).min(30.0))
            .unwrap_or(30.0);
        let ins_val = active_event.and_then(|e| e.insiders).unwrap_or(0.0);

        for (col, fname) in names.iter().enumerate() {
            raw_enc[enc_i][col] = match fname.as_str() {
                "encoder_length" => tft::ENCODER as f64,
                "log_ret_1" => lr1,
                "log_ret_2" => lr2,
                "log_ret_3" => lr3,
                "atr_5" => atr5,
                "adx_7" => (ema5[abs_t] - ema10[abs_t]).abs() / c.max(1e-4) * 100.0,
                "avg_vol_20" => avg_vol20.ln_1p(),
                "bb_width_10" => bb_w,
                "day_of_week" => dow,
                "dollar_vol_z" => dv_z,
                "ema_fast5_slow10" => (ema5[abs_t] - ema10[abs_t]) / c.max(1e-4),
                "macd_fast5_slow13" => (ema5[abs_t] - ema13[abs_t]) / c.max(1e-4),
                "mfi_5" => mfi5,
                "obv" => obv_s[abs_t] / (avg_vol20.max(1.0)),
                "real_vol_5" => real_vol5,
                "rsi_3" => rsi_at(abs_t, 3),
                "rsi_7" => rsi_at(abs_t, 7),
                "sma_5_close" => sma5 / c.max(1e-4) - 1.0,
                "stoch_d_5" => sd,
                "stoch_k_5" => sk,
                "williams_r_7" => will_r,
                "sent_count_T0" => evt_flag,
                "sent_mean_T0" => sent_mean,
                "sent_sum_3d" => sent_mean,
                "pos_ratio_T0" => sent_mean.max(0.0),
                "neg_ratio_T0" => (-sent_mean).max(0.0),
                "buzz_score_T0" => evt_flag,
                "event_flag" => evt_flag,
                "days_since_event" => days_since,
                "inside_buyers_ct" | "inside_buyers_1d" | "inside_buyers_5d" | "inside_buyers_20d" => {
                    if ins_val > 0.0 { ins_val } else { 0.0 }
                }
                "inside_sellers_ct" | "inside_sellers_1d" | "inside_sellers_5d" | "inside_sellers_20d" => {
                    if ins_val < 0.0 { -ins_val } else { 0.0 }
                }
                "net_inside_shares" | "net_inside_shares_1d" | "net_inside_shares_5d" | "net_inside_shares_20d"
                | "net_inside_value" | "net_inside_value_1d" | "net_inside_value_5d" | "net_inside_value_20d" => {
                    ins_val
                }
                _ => 0.0,
            };
        }
    }

    Ok(RawEncoder { rows: raw_enc, target_scale: [log_mean as f32, log_std as f32] })
}

fn build_tft_features(
    item: &TickerHistoryInput,
    bars: &[&OhlcvBar],
    schema: &tft::Schema,
    scaler: &BTreeMap<String, FeatureScaleEntry>,
    event: Option<&EventEvidenceInput>,
    cal: &SessionCalendar,
) -> R<tft::Prepared> {
    let RawEncoder { rows: raw_enc, target_scale } = raw_encoder(item, bars, schema, event)?;
    let n = bars.len();
    let names = schema.names();
    let width = tft::WIDTH;
    // Standardize per column using explicit scaler.json if supplied, else strictly causal window moments.
    let mut enc_cont = vec![vec![0.0_f32; width]; tft::ENCODER];
    let mut col_stats = vec![(0.0_f64, 1.0_f64); width];
    for (col, fname) in names.iter().enumerate() {
        if let Some(sc) = scaler.get(fname) {
            let scale = if sc.scale.is_finite() && sc.scale.abs() > 1e-8 {
                sc.scale
            } else {
                1.0
            };
            col_stats[col] = (sc.mean, scale);
        } else {
            let m = raw_enc.iter().map(|r| r[col]).sum::<f64>() / tft::ENCODER as f64;
            let var = raw_enc.iter().map(|r| (r[col] - m).powi(2)).sum::<f64>() / tft::ENCODER as f64;
            let s = var.sqrt();
            col_stats[col] = if s > 1e-8 && fname != "encoder_length" {
                (m, s)
            } else if fname == "encoder_length" {
                (0.0, 1.0)
            } else {
                (m, 1.0)
            };
        }
        for i in 0..tft::ENCODER {
            let (m, s) = col_stats[col];
            let z = if fname == "encoder_length" {
                raw_enc[i][col]
            } else if s > 1e-8 {
                ((raw_enc[i][col] - m) / s).clamp(-5.0, 5.0)
            } else {
                0.0
            };
            enc_cont[i][col] = if z.is_finite() { z as f32 } else { 0.0 };
        }
    }

    // Strictly causal decoder tensor (known calendar day_of_week for target horizon; zero future returns/unknowns)
    let last_bar = bars[n - 1];
    let last_enc_norm = enc_cont[tft::ENCODER - 1].clone();
    let mut dec_cont = vec![vec![0.0_f32; width]; tft::DECODER];
    for h in 0..tft::DECODER {
        let mut row = vec![0.0_f32; width];
        let fut_at = cal
            .target_exit(last_bar.at, h + 1)
            .map_or(last_bar.at + ((h + 1) as i64) * 86400, |te| te.target_utc);
        let fut_et = DateTime::from_timestamp(fut_at + et_offset_secs(fut_at), 0)
            .unwrap_or(DateTime::UNIX_EPOCH);
        let fut_dow = fut_et.weekday().num_days_from_monday() as f64;

        for (col, fname) in names.iter().enumerate() {
            row[col] = match fname.as_str() {
                "encoder_length" => tft::ENCODER as f32,
                "day_of_week" => {
                    let (m, s) = col_stats[col];
                    (((fut_dow - m) / s).clamp(-5.0, 5.0)) as f32
                }
                // Carry forward strictly known event/sentiment flags at t (no future unknown returns)
                "sent_count_T0" | "sent_mean_T0" | "sent_sum_3d" | "buzz_score_T0"
                | "pos_ratio_T0" | "neg_ratio_T0" | "event_flag" => last_enc_norm[col],
                _ => 0.0,
            };
        }
        dec_cont[h] = row;
    }

    Ok(tft::Prepared {
        ticker: item.ticker.clone(),
        last_input_at: last_bar.at,
        sector: normalize_sector(&item.sector, schema),
        target_scale,
        enc_cont,
        dec_cont,
    })
}

fn remaining_days(at:i64, dte:i64, sessions:usize) -> Option<u32> {
    let target=crate::calendar::SessionCalendar::default().target_exit(at,sessions)?;
    let remaining=dte-(target.exit_date-crate::engine::day(at)).num_days();
    (remaining>=14).then_some(remaining as u32)
}

fn live_screen_count(total:usize, reviewed:usize) -> usize {
    if total<=20 { total } else { reviewed.max(10).min(total) }
}

fn select_best_option(
    options: &[OptionCandidateInput],
    scan: &mut Screen,
    alpha_daily: f64,
    option_signal: f64,
    spot: f64,
    rate: f64,
    cfg: &SignalGenConfig,
) -> Option<Quote> {
    if scan.error.is_some() || !scan.outcome.is_empty() {
        return None;
    }
    if scan.listed == 0 {
        scan.outcome = "No contracts in window".into();
        return None;
    }
    if option_signal.abs() < 1e-6 || !alpha_daily.is_finite() || alpha_daily * option_signal <= 0.0 {
        if !options.is_empty() {
            scan.rejected.insert("No aligned forecast".into(),options.len());
        }
        scan.outcome = "No aligned forecast".into();
        return None;
    }
    let target_right = if option_signal > 0.0 { "call" } else { "put" };
    let horizon = cfg.horizon;
    let expected_log_move = (alpha_daily * horizon as f64).clamp(-0.35, 0.35);
    scan.outcome = "No qualifying contract".into();
    let (opt, dte) = scan.qualify(options, Some(target_right), cfg.allow_indicative)?;
    scan.selected_ask_cents = Some(opt.ask);
    scan.outcome = "Invalid spot".into();
    let spot = opt.spot_mid.unwrap_or(spot);
    if !spot.is_finite() || spot <= 0. {
        return None;
    }
    let exit_spot = spot * expected_log_move.exp();
    scan.outcome = "Insufficient time to expiry at planned exit".into();
    let remaining = remaining_days(scan.at, dte, horizon)?;
    let scenario = pricing::ScenarioInput {
        right: opt.right.clone(),
        entry_spot: spot,
        exit_spot: exit_spot.max(0.01),
        strike: (opt.strike as f64) / 100.0,
        entry_days: dte as u32,
        exit_days: remaining,
        rate,
        entry_bid: (opt.bid as f64) / 100.0,
        entry_ask: (opt.ask as f64) / 100.0,
        // Indicative quotes can differ materially from the provider IV.
        // Fit the midpoint used for the decision, retaining supplied IV for prepared studies.
        entry_iv: if scan.feed == "prepared" { opt.iv } else { None },
        iv_shock: cfg.iv_shock,
        spread_multiplier: cfg.spread_multiplier,
        contracts: 1,
        multiplier: 100,
        fees_cents: cfg.fee_cents_per_contract,
        steps: 400,
    };
    let out = match pricing::evaluate_scenario(&scenario) {
        Ok(v) => v,
        Err(e) => {
            scan.outcome = format!("Scenario rejected · {e}");
            return None;
        }
    };
    scan.outcome = if opt.ask > scan.spendable_cents / 100 {
        "Cost limit"
    } else if out.base_net_cents <= 0 || out.stress_net_cents <= 0 {
        "Weak edge"
    } else if !scan.reviewed {
        "Review evidence"
    } else {
        "Priced"
    }.into();
    let q = Quote {
        expiry: opt.expiry.clone(),
        strike: opt.strike,
        right: opt.right.clone(),
        bid: opt.bid,
        ask: opt.ask,
        delta: opt.delta,
        size: opt.size,
        oi: opt.oi,
        standard: opt.standard,
        feed: opt.feed.clone(),
        quote_at: opt.quote_at,
        spot_at: opt.spot_at,
        base_net: out.base_net_cents,
        stress_net: out.stress_net_cents,
    };
    Some(q)
}

/// Core end-to-end generator: runs Tempus TFT + Kronos-small + Chronos-Bolt-small,
/// beta/sector/SMB neutralizes & optimizes portfolio via MVO, selects/prices Section 6
/// options, and produces both AlphaRunOutput and an engine::Batch.
pub fn generate_signals(
    input: &SignalStudyInput,
    models_dir: Option<&Path>,
    cfg: &SignalGenConfig,
) -> R<SignalGenerationOutput> {
    generate_signals_with_progress(input, models_dir, cfg, None, &mut |_, _, _, _| {})
}

/// Same end-to-end pipeline as [`generate_signals`], with structured progress callbacks
/// (`(phase, step_index, step_total, symbol_or_detail)`) and optional deferred live option
/// fetching (indicative feed, optional reviewed ticker) for the priority candidates.
pub fn generate_signals_with_progress(
    input: &SignalStudyInput,
    models_dir: Option<&Path>,
    cfg: &SignalGenConfig,
    live_options: Option<(bool, Option<&str>)>,
    on_progress: &mut dyn FnMut(&str, usize, usize, &str),
) -> R<SignalGenerationOutput> {
    if input.tickers.is_empty() {
        return Err("No tickers provided for signal generation".into());
    }
    if !(946684800..=253402214399).contains(&input.as_of) || !(1..=60).contains(&cfg.horizon) {
        return Err("Invalid signal cutoff or horizon".into());
    }
    let models_root = tft::resolve_models_dir(models_dir)?;
    let tft_schema = tft::config()?;
    let scaler = load_scaler(&models_root);

    let mut warnings = Vec::new();
    let mut models_used = Vec::new();
    let n_tickers = input.tickers.len();
    on_progress("prepare", 0, n_tickers, "Validating causal OHLCV history");

    // Filter bars & sort strictly causally <= as_of per ticker
    let mut causal_bars: Vec<Vec<OhlcvBar>> = Vec::with_capacity(n_tickers);
    for t in &input.tickers {
        if !symbol(&t.ticker) || t.ticker.contains("..") {
            return Err(format!("Invalid ticker {}", t.ticker));
        }
        let mut bars: Vec<OhlcvBar> = t
            .bars
            .iter()
            .filter(|b| b.at <= input.as_of && b.close.is_finite() && b.close > 0.0)
            .cloned()
            .collect();
        bars.sort_by_key(|b| b.at);
        bars.dedup_by_key(|b| b.at);
        if bars.len() < 8 {
            return Err(format!(
                "Ticker {} has only {} causal bars <= {}; need at least 8",
                t.ticker,
                bars.len(),
                input.as_of
            ));
        }
        causal_bars.push(bars);
    }

    // Market returns aligned up to `as_of`: prefer benchmark_bars (e.g. SPY), else causal equal-weight proxy
    let mut bench_bars: Vec<OhlcvBar> = input
        .benchmark_bars
        .iter()
        .filter(|b| b.at <= input.as_of && b.close.is_finite() && b.close > 0.0)
        .cloned()
        .collect();
    bench_bars.sort_by_key(|b| b.at);
    bench_bars.dedup_by_key(|b| b.at);

    let mut mkt_by_at = BTreeMap::new();
    for w in bench_bars.windows(2) {
        mkt_by_at.insert(w[1].at, (w[1].close / w[0].close) - 1.0);
    }

    // 1 & 2. Chronos-Bolt-small + NeoQuasar/Kronos-small (loaded & cached once per Models directory)
    let mut chronos_preds: Vec<Option<(f64, f64)>> = vec![None; n_tickers];
    let mut kronos_preds: Vec<Option<(f64, f64)>> = vec![None; n_tickers];
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get().clamp(1, 8))
        .min(n_tickers.max(1));
    let report_chunk = (workers * 3).max(6);

    with_native_models(&models_root, |chronos_opt, kronos_opt| {
        if let Some(model) = chronos_opt {
            let mut ok_cnt = 0usize;
            on_progress("chronos-bolt-small", 0, n_tickers, "");
            for chunk_start in (0..n_tickers).step_by(report_chunk) {
                let chunk_end = (chunk_start + report_chunk).min(n_tickers);
                let chunk_len = chunk_end - chunk_start;
                let partial: Vec<Result<(f64, f64), String>> = if workers > 1 && chunk_len > 1 {
                    let slots: Vec<Mutex<Option<Result<(f64, f64), String>>>> =
                        (0..chunk_len).map(|_| Mutex::new(None)).collect();
                    std::thread::scope(|scope| {
                        for w in 0..workers.min(chunk_len) {
                            let bars_ref = &causal_bars;
                            let slots_ref = &slots;
                            scope.spawn(move || {
                                let mut j = w;
                                while j < chunk_len {
                                    let idx = chunk_start + j;
                                    let closes: Vec<f64> = bars_ref[idx].iter().map(|b| b.close).collect();
                                    let start = closes.len().saturating_sub(512);
                                    let res = model
                                        .predict_log_close(&closes[start..], cfg.horizon)
                                        .map(|pred| {
                                            let sigma_h = (pred.sigma_h * (cfg.horizon as f64).sqrt()).max(1e-4);
                                            (pred.r_hat_h, sigma_h)
                                        });
                                    *slots_ref[j].lock().unwrap() = Some(res);
                                    j += workers.min(chunk_len);
                                }
                            });
                        }
                    });
                    slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
                } else {
                    (chunk_start..chunk_end)
                        .map(|idx| {
                            let closes: Vec<f64> = causal_bars[idx].iter().map(|b| b.close).collect();
                            let start = closes.len().saturating_sub(512);
                            model.predict_log_close(&closes[start..], cfg.horizon).map(|pred| {
                                let sigma_h = (pred.sigma_h * (cfg.horizon as f64).sqrt()).max(1e-4);
                                (pred.r_hat_h, sigma_h)
                            })
                        })
                        .collect()
                };
                for (j, res) in partial.into_iter().enumerate() {
                    let idx = chunk_start + j;
                    match res {
                        Ok(v) => {
                            chronos_preds[idx] = Some(v);
                            ok_cnt += 1;
                        }
                        Err(e) => warnings.push(format!("Chronos {}: {e}", input.tickers[idx].ticker)),
                    }
                }
                on_progress("chronos-bolt-small", chunk_end, n_tickers, &input.tickers[chunk_end - 1].ticker);
            }
            if ok_cnt > 0 {
                models_used.push("chronos-bolt-small".into());
            }
        } else {
            warnings.push("chronos-bolt-small files not found in Models/".into());
        }

        if let Some(model) = kronos_opt {
            let mut ok_cnt = 0usize;
            on_progress("kronos-small", 0, n_tickers, "");
            for chunk_start in (0..n_tickers).step_by(report_chunk) {
                let chunk_end = (chunk_start + report_chunk).min(n_tickers);
                let chunk_len = chunk_end - chunk_start;
                let partial: Vec<Result<(f64, f64), String>> = if workers > 1 && chunk_len > 1 {
                    let slots: Vec<Mutex<Option<Result<(f64, f64), String>>>> =
                        (0..chunk_len).map(|_| Mutex::new(None)).collect();
                    std::thread::scope(|scope| {
                        for w in 0..workers.min(chunk_len) {
                            let bars_ref = &causal_bars;
                            let slots_ref = &slots;
                            scope.spawn(move || {
                                let mut j = w;
                                while j < chunk_len {
                                    let idx = chunk_start + j;
                                    let bars = &bars_ref[idx];
                                    let res = if bars.len() < 16 {
                                        Err("need >= 16 bars".into())
                                    } else {
                                        model
                                            .predict_bars(
                                                bars,
                                                cfg.horizon,
                                                cfg.kronos_samples.max(1),
                                                cfg.kronos_seed,
                                            )
                                            .map(|pred| {
                                                let sigma_h = (pred.sigma_h * (cfg.horizon as f64).sqrt()).max(1e-4);
                                                (pred.r_hat_h, sigma_h)
                                            })
                                    };
                                    *slots_ref[j].lock().unwrap() = Some(res);
                                    j += workers.min(chunk_len);
                                }
                            });
                        }
                    });
                    slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
                } else {
                    (chunk_start..chunk_end)
                        .map(|idx| {
                            let bars = &causal_bars[idx];
                            if bars.len() < 16 {
                                Err("need >= 16 bars".into())
                            } else {
                                model
                                    .predict_bars(bars, cfg.horizon, cfg.kronos_samples.max(1), cfg.kronos_seed)
                                    .map(|pred| {
                                        let sigma_h = (pred.sigma_h * (cfg.horizon as f64).sqrt()).max(1e-4);
                                        (pred.r_hat_h, sigma_h)
                                    })
                            }
                        })
                        .collect()
                };
                for (j, res) in partial.into_iter().enumerate() {
                    let idx = chunk_start + j;
                    match res {
                        Ok(v) => {
                            kronos_preds[idx] = Some(v);
                            ok_cnt += 1;
                        }
                        Err(e) => warnings.push(format!("Kronos {}: {e}", input.tickers[idx].ticker)),
                    }
                }
                on_progress("kronos-small", chunk_end, n_tickers, &input.tickers[chunk_end - 1].ticker);
            }
            if ok_cnt > 0 {
                models_used.push("kronos-small".into());
            }
        } else {
            warnings.push("Kronos-small / Kronos-Tokenizer-base files not found in Models/".into());
        }
        Ok(())
    })?;

    // 3. NextGen requires every peer in the same batch. Legacy v3 isolates per-row failures.
    let tft_dir = tft::resolve_tft_dir(&models_root);
    let mut tft_preds: Vec<Option<(f64, f64)>> = vec![None; n_tickers];
    on_progress("tempus-tft", 0, n_tickers, "");
    if cfg.tempus == Tempus::NextGen {
        if cfg.horizon != tft::DECODER {
            return Err("Tempus v3.2 requires a three-session horizon".into());
        }
        let (predictions, missing) = tempus_v32::predict(input, &tft_dir)?;
        for (slot, pred) in tft_preds.iter_mut().zip(predictions) {
            *slot = Some((pred.log_return_h3, pred.sigma_h3));
        }
        if missing > 0 {
            warnings.push(format!("Tempus v3.2 used the CFTC missing flag on {missing}/30 sessions"));
        }
        models_used.push(tempus_v32::NAME.into());
        on_progress("tempus-tft", n_tickers, n_tickers, "");
    } else if cfg.tempus == Tempus::T217 {
        if live_options.is_some() || cfg.horizon != tft::DECODER {
            return Err("Tempus v3.1 requires file input and a three-session horizon".into());
        }
        let predictions = tempus_v31::predict(input, &tft_dir)?;
        for (slot, pred) in tft_preds.iter_mut().zip(predictions) {
            *slot = Some((pred.log_return_h3, pred.sigma_h3));
        }
        models_used.push("tempus-v3.1-t2-17".into());
        on_progress("tempus-tft", n_tickers, n_tickers, "");
    } else if let Ok(graph_bytes) = tft::model_bytes(&tft_dir) {
        if tft::ort_available() {
            let prep_id = if scaler.is_empty() {
                "deepgreen-causal-window-v1".to_string()
            } else {
                "deepgreen-scaler-v1".to_string()
            };
            let mut prepared_rows = Vec::new();
            let mut prepared_idx = Vec::new();
            for (i, t) in input.tickers.iter().enumerate() {
                let refs: Vec<&OhlcvBar> = causal_bars[i].iter().collect();
                match build_causal_tft_row(t, &refs, input.as_of, &tft_schema, &scaler) {
                    Ok(p) => {
                        let single = tft::Batch {
                            as_of: input.as_of,
                            synthetic: false,
                            preprocessing_id: prep_id.clone(),
                            feature_names: tft_schema.names().to_vec(),
                            rows: vec![p.clone()],
                        };
                        match single.validate(&tft_schema, input.as_of) {
                            Ok(()) => {
                                prepared_rows.push(p);
                                prepared_idx.push(i);
                            }
                            Err(e) => warnings.push(format!("TFT validate {}: {e}", t.ticker)),
                        }
                    }
                    Err(e) => warnings.push(format!("TFT prep {}: {e}", t.ticker)),
                }
            }
            if !prepared_rows.is_empty() {
                let total_valid = prepared_rows.len();
                let mut scored = 0usize;
                for (chunk_r, chunk_i) in prepared_rows.chunks(256).zip(prepared_idx.chunks(256)) {
                    let tft_batch = tft::Batch {
                        as_of: input.as_of,
                        synthetic: false,
                        preprocessing_id: prep_id.clone(),
                        feature_names: tft_schema.names().to_vec(),
                        rows: chunk_r.to_vec(),
                    };
                    match tft::score_predictions(&tft_batch, &tft_schema, &graph_bytes) {
                        Ok(preds) => {
                            for (&orig_idx, pred) in chunk_i.iter().zip(preds.iter()) {
                                tft_preds[orig_idx] = Some((pred.log_return_h3, pred.sigma_h3));
                            }
                            scored += chunk_r.len();
                            on_progress(
                                "tempus-tft",
                                scored,
                                total_valid,
                                chunk_r.last().map_or("", |r| r.ticker.as_str()),
                            );
                        }
                        Err(e) => warnings.push(format!("TFT inference skipped: {e}")),
                    }
                }
                if tft_preds.iter().any(Option::is_some) {
                    models_used.push("tempus-tft".into());
                }
            }
        } else {
            warnings.push(
                "ONNX Runtime library unavailable; set DG_ORT_LIBRARY or bundle libonnxruntime for TFT".into(),
            );
        }
    } else {
        warnings.push("Tempus TFT ONNX weights missing".into());
    }

    if models_used.is_empty() {
        return Err(format!(
            "No prediction model succeeded ({})",
            warnings.join("; ")
        ));
    }

    // 4. Ensemble combination per ticker (weighted average + inter-model epistemic disagreement)
    let mut details = Vec::with_capacity(input.tickers.len());
    let mut all_return_dates = BTreeSet::new();
    let mut ticker_ret_maps = Vec::with_capacity(input.tickers.len());
    for bars in &causal_bars {
        let mut rm = BTreeMap::new();
        for w in bars.windows(2) {
            let r = (w[1].close / w[0].close) - 1.0;
            rm.insert(w[1].at, r);
            all_return_dates.insert(w[1].at);
        }
        ticker_ret_maps.push(rm);
    }

    let ordered_dates: Vec<i64> = all_return_dates.into_iter().collect();
    let market_returns: Vec<f64> = ordered_dates
        .iter()
        .map(|d| {
            if let Some(&mr) = mkt_by_at.get(d) {
                mr
            } else {
                // Equal-weighted cross-sectional proxy when benchmark series omits a date
                let mut sum = 0.0;
                let mut cnt = 0;
                for rm in &ticker_ret_maps {
                    if let Some(&r) = rm.get(d) {
                        sum += r;
                        cnt += 1;
                    }
                }
                if cnt > 0 { sum / cnt as f64 } else { 0.0 }
            }
        })
        .collect();

    let mut alpha_inputs = Vec::with_capacity(input.tickers.len());
    // Also cross-sectionally standardize individual model IRs for comparable `model_scores` logging
    let zscore_opt = |preds: &[Option<(f64, f64)>]| -> Vec<Option<f64>> {
        let mut idx = Vec::new();
        let mut irs = Vec::new();
        for (i, p) in preds.iter().enumerate() {
            if let Some((r, s)) = p {
                idx.push(i);
                irs.push(*r / s.max(1e-4));
            }
        }
        let zs = zscore_ddof0(&irs);
        let mut out = vec![None; preds.len()];
        for (&pos, &z) in idx.iter().zip(zs.iter()) {
            out[pos] = Some(z.clamp(-10.0, 10.0));
        }
        out
    };
    let tft_z = zscore_opt(&tft_preds);
    let kro_z = zscore_opt(&kronos_preds);
    let chr_z = zscore_opt(&chronos_preds);

    for i in 0..input.tickers.len() {
        let t = &input.tickers[i];
        let bars = &causal_bars[i];
        let close = bars.last().unwrap().close;

        let mut candidates: Vec<(f64, f64, f64)> = Vec::new();
        if let Some((r, s)) = tft_preds[i] {
            candidates.push((cfg.weight_tft.max(0.0), r, s));
        }
        if let Some((r, s)) = kronos_preds[i] {
            candidates.push((cfg.weight_kronos.max(0.0), r, s));
        }
        if let Some((r, s)) = chronos_preds[i] {
            candidates.push((cfg.weight_chronos.max(0.0), r, s));
        }
        let w_sum: f64 = candidates.iter().map(|c| c.0).sum();
        let norm_w = |w: f64| if w_sum > 0.0 { w / w_sum } else { 1.0 / candidates.len() as f64 };

        let ens_r: f64 = candidates.iter().map(|(w, r, _)| norm_w(*w) * *r).sum();
        let mean_var: f64 = candidates.iter().map(|(w, _, s)| norm_w(*w) * *s * *s).sum();
        let disagree_var: f64 = if candidates.len() > 1 {
            candidates
                .iter()
                .map(|(w, r, _)| norm_w(*w) * (*r - ens_r).powi(2))
                .sum()
        } else {
            0.0
        };
        let ens_sigma = (mean_var + disagree_var).sqrt().max(1e-4);

        let aligned_rets: Vec<f64> = ordered_dates
            .iter()
            .map(|d| *ticker_ret_maps[i].get(d).unwrap_or(&f64::NAN))
            .collect();

        // Trailing ADV20 dollars
        let tail20 = &bars[bars.len().saturating_sub(20)..];
        let adv20 = tail20
            .iter()
            .map(|b| b.close * b.volume.max(0.0))
            .sum::<f64>()
            / tail20.len().max(1) as f64;

        let mut model_scores = BTreeMap::new();
        if let Some(z) = tft_z[i] {
            model_scores.insert("tft".into(), z);
        } else if let Some((r, _)) = tft_preds[i] {
            model_scores.insert("tft".into(), r);
        }
        if let Some(z) = kro_z[i] {
            model_scores.insert("kronos".into(), z);
        }
        if let Some(z) = chr_z[i] {
            model_scores.insert("chronos".into(), z);
        }
        model_scores.insert("ensemble_r_hat_h".into(), ens_r);

        details.push(ModelDetailRow {
            ticker: t.ticker.clone(),
            close,
            tft_r_hat_h: tft_preds[i].map(|x| x.0),
            tft_sigma_h: tft_preds[i].map(|x| x.1),
            kronos_r_hat_h: kronos_preds[i].map(|x| x.0),
            kronos_sigma_h: kronos_preds[i].map(|x| x.1),
            chronos_r_hat_h: chronos_preds[i].map(|x| x.0),
            chronos_sigma_h: chronos_preds[i].map(|x| x.1),
            ensemble_r_hat_h: ens_r,
            ensemble_sigma_h: ens_sigma,
        });

        alpha_inputs.push(AssetAlphaInput {
            ticker: t.ticker.clone(),
            close,
            pred_log_return_h: ens_r,
            sigma_pred_h: ens_sigma,
            daily_returns: aligned_rets,
            sector: normalize_sector(&t.sector, &tft_schema),
            market_cap: t.market_cap,
            shares_outstanding: t.shares_outstanding,
            adv20_dollars: Some(adv20),
            held_shares: 0.0,
            model_scores,
        });
    }

    // 5. Run Beta Neutralization + Black-Litterman + MVO Portfolio Optimization
    on_progress("alpha-mvo", n_tickers, n_tickers, "Beta neutralization & MVO");
    let mut alpha_cfg = cfg.alpha.clone();
    alpha_cfg.horizon = cfg.horizon;
    let alpha_out = run_alpha_and_optimize(
        &AlphaPortfolioInput {
            as_of: input.as_of,
            market_returns,
            assets: alpha_inputs,
        },
        &alpha_cfg,
    )?;

    // Rank the whole panel before fetching chains. Verified events get first
    // access to the bounded live scan. Prepared inputs keep their own cutoff.
    let mut order: Vec<usize> = (0..input.tickers.len()).collect();
    let reviewed = |i: usize| input.tickers[i].event.as_ref().is_some_and(|e|
        e.verified && e.event_at <= input.as_of && input.as_of.abs_diff(e.event_at) <= 172800
        && [e.legal, e.earnings, e.footnotes, e.insiders, e.bdc].iter().any(Option::is_some));
    let priority_review =
        |i: usize| reviewed(i) || cfg.local_reviews.contains(&input.tickers[i].ticker);
    if live_options.is_some() {
        let priority = |i: usize| {
            let a = &alpha_out.assets[i];
            a.opt_weight.abs() * 100.0 + a.option_signal.abs()
        };
        let focus = live_options.and_then(|(_, ticker)| ticker);
        let requested = |i: usize| focus == Some(input.tickers[i].ticker.as_str());
        order.sort_by(|&i, &j| {
            requested(j)
                .cmp(&requested(i))
                .then_with(|| priority_review(j).cmp(&priority_review(i)))
                .then_with(|| priority(j).total_cmp(&priority(i)))
                .then_with(|| input.tickers[i].ticker.cmp(&input.tickers[j].ticker))
        });
    }
    let limit = if live_options.is_some() {
        live_screen_count(
            n_tickers,
            order.iter().filter(|&&i| priority_review(i)).count(),
        )
    } else {
        n_tickers
    };
    let rate = input.risk_free_rate.unwrap_or(0.04).clamp(0.0, 0.25);
    let mut screens = Vec::new();
    let mut batch_rows = Vec::with_capacity(n_tickers);
    let mut decision_at = input.as_of;
    for (index, i) in order.into_iter().enumerate() {
        let a = &alpha_out.assets[i];
        let t = &input.tickers[i];
        let evt = t.event.as_ref().filter(|e| e.event_at <= input.as_of);
        let event_at = evt.map_or(causal_bars[i].last().unwrap().at, |e| e.event_at);
        let evidence = if let Some(e) = evt {
            format!(
                "{} | Models:[{}] beta={:.2} alpha_pure={:+.2} opt_w={:+.3}",
                e.evidence,
                models_used.join("+"),
                a.mkt_beta,
                a.alpha_pure,
                a.opt_weight
            )
        } else {
            format!(
                "Model+Alpha-MVO [{}] beta={:.2} alpha_pure={:+.2} w={:+.3} (no verified filing)",
                models_used.join("+"),
                a.mkt_beta,
                a.alpha_pure,
                a.opt_weight
            )
        };
        let verified = evt.is_some_and(|e| e.verified);
        let mut at = input.as_of;
        let mut option = None;
        let mut stock = None;
        if index < limit {
            let prepared;
            let mut scan;
            let options = if let Some((indicative, _)) = live_options {
                on_progress("options", index + 1, limit, &t.ticker);
                scan = Screen::new(&t.ticker, if indicative { "indicative" } else { "opra" }, now());
                let asset = if a.opt_weight > 0. && a.alpha_pure > 0. {
                    Some(crate::equity::asset(&Paper, &t.ticker))
                } else { None };
                prepared = scan.fetch(&Paper, indicative);
                match (asset, scan.iex) {
                    (None, _) => scan.stock_outcome = "No long allocation".into(),
                    (Some(Err(e)), _) => scan.stock_outcome = format!("Stock asset · {e}"),
                    (Some(Ok(_)), None) => scan.stock_outcome = "No usable IEX quote".into(),
                    (Some(Ok(fractionable)), Some(iex)) => {
                        let candidate = crate::equity::Stock::from_alpha(
                            a, iex, fractionable, cfg.alpha.reserve_fraction, cfg.horizon,
                        );
                        if candidate.validate(scan.at).is_ok() && (0..=5).contains(&(scan.at - iex.quote_at)) {
                            stock = Some(candidate);
                            scan.stock_outcome = "Priced".into();
                        } else {
                            scan.stock_outcome = "Stale or invalid IEX quote".into();
                        }
                    }
                }
                if let Some(e) = &scan.error {
                    warnings.push(format!("{} · {e}", t.ticker));
                }
                at = scan.at;
                if at < input.as_of {
                    return Err("Local clock moved backward during option scan".into());
                }
                decision_at = decision_at.max(at);
                &prepared
            } else {
                scan = Screen::new(&t.ticker, "prepared", input.as_of);
                scan.listed = t.options.len();
                &t.options
            };
            scan.reviewed = reviewed(i);
            scan.spendable_cents = cfg.budget_cents;
            option = select_best_option(
                options,
                &mut scan,
                a.alpha_daily,
                a.option_signal,
                a.close,
                rate,
                cfg,
            );
            screens.push(scan);
        }
        batch_rows.push(Row {
            ticker: t.ticker.clone(),
            at,
            event_at,
            evidence: evidence.chars().scan(0, |n, c| { *n += c.len_utf8(); (*n <= 1400).then_some(c) }).collect(),
            verified,
            signals: [
                evt.and_then(|e| e.legal),
                evt.and_then(|e| e.earnings),
                evt.and_then(|e| e.footnotes),
                evt.and_then(|e| e.insiders),
                evt.and_then(|e| e.bdc),
                Some(a.option_signal),
            ],
            option,
            stock,
            review: None,
        });
    }

    // Ensure alpha.assets keep `"alpha_pure"` score recorded in details if needed
    Ok(SignalGenerationOutput {
        as_of: decision_at,
        screens,
        models_used,
        model_warnings: warnings,
        details,
        alpha: alpha_out,
        batch: Batch {
            rows: batch_rows,
            outcomes: Vec::new(),
        },
    })
}

/// Enrich any BacktestDataset with actual historical model predictions (Kronos + Chronos)
/// using ONLY bars up to each `decision.decision_at`, preserving exact chronology!
pub fn enrich_backtest_with_models(
    dataset: &mut BacktestDataset,
    history: &SignalStudyInput,
    models_dir: Option<&Path>,
    cfg: &SignalGenConfig,
) -> R<(usize, Vec<String>)> {
    let models_root = tft::resolve_models_dir(models_dir)?;
    let chronos_cfg_p = models_root.join("chronos-bolt-small.config.json");
    let chronos_w_p = models_root.join("chronos-bolt-small.safetensors");
    let tok_cfg_p = models_root.join("Kronos-Tokenizer-base/config.json");
    let tok_w_p = models_root.join("Kronos-Tokenizer-base/model.safetensors");
    let kro_cfg_p = models_root.join("Kronos-small.config.json");
    let kro_w_p = models_root.join("Kronos-small.safetensors");

    let chronos = if chronos_cfg_p.is_file() && chronos_w_p.is_file() {
        ChronosBoltModel::load(&chronos_cfg_p, &chronos_w_p).ok()
    } else {
        None
    };
    let kronos = if tok_cfg_p.is_file() && tok_w_p.is_file() && kro_cfg_p.is_file() && kro_w_p.is_file() {
        KronosModel::load(&tok_cfg_p, &tok_w_p, &kro_cfg_p, &kro_w_p).ok()
    } else {
        None
    };
    let tft_schema = tft::config()?;
    let scaler = load_scaler(&models_root);
    let tft_bytes = if tft::ort_available() {
        tft::model_bytes(&tft::resolve_tft_dir(&models_root)).ok()
    } else {
        None
    };

    let bars_by_ticker: BTreeMap<&str, &TickerHistoryInput> = history
        .tickers
        .iter()
        .map(|t| (t.ticker.as_str(), t))
        .collect();

    let mut used = Vec::new();
    if tft_bytes.is_some() {
        used.push("tft".to_string());
    }
    if kronos.is_some() {
        used.push("kronos".to_string());
    }
    if chronos.is_some() {
        used.push("chronos".to_string());
    }
    let mut updated = 0;

    for obs in &mut dataset.decisions {
        let Some(&t_hist) = bars_by_ticker.get(obs.ticker.as_str()) else {
            continue;
        };
        let mut causal: Vec<&OhlcvBar> = t_hist
            .bars
            .iter()
            .filter(|b| b.at <= obs.at && b.close > 0.0)
            .collect();
        causal.sort_by_key(|b| b.at);
        causal.dedup_by_key(|b| b.at);
        if causal.len() < 8 {
            continue;
        }
        if let Some(m) = &chronos {
            let closes: Vec<f64> = causal.iter().map(|b| b.close).collect();
            let s = closes.len().saturating_sub(512);
            if let Ok(p) = m.predict_log_close(&closes[s..], cfg.horizon) {
                obs.models.insert("chronos".into(), p.r_hat_h / p.sigma_h.max(1e-4));
            }
        }
        if let Some(m) = &kronos {
            if causal.len() >= 16 {
                let owned: Vec<OhlcvBar> = causal.iter().map(|b| (*b).clone()).collect();
                if let Ok(p) = m.predict_bars(&owned, cfg.horizon, cfg.kronos_samples.max(1), cfg.kronos_seed) {
                    obs.models.insert("kronos".into(), p.r_hat_h / p.sigma_h.max(1e-4));
                }
            }
        }
        if let Some(bytes) = &tft_bytes {
            if let Ok(prep) = build_causal_tft_row(t_hist, &causal, obs.at, &tft_schema, &scaler) {
                let b = tft::Batch {
                    as_of: obs.at,
                    synthetic: false,
                    preprocessing_id: "backtest-causal-v1".into(),
                    feature_names: tft_schema.names().to_vec(),
                    rows: vec![prep],
                };
                if let Ok(preds) = tft::score_predictions(&b, &tft_schema, bytes) {
                    if let Some(p) = preds.first() {
                        obs.models.insert("tft".into(), p.log_return_h3 / p.sigma_h3.max(1e-4));
                    }
                }
            }
        }
        updated += 1;
    }
    Ok((updated, used))
}

fn parse_iso_unix(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp())
        .ok()
        .or_else(|| {
            NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(21, 0, 0)
                .map(|ndt| Utc.from_utc_datetime(&ndt).timestamp())
        })
}

static MASSIVE_COOLDOWN_UNTIL: AtomicI64 = AtomicI64::new(0);

fn massive_available_now() -> bool {
    env::get(env::MASSIVE).is_some() && now() >= MASSIVE_COOLDOWN_UNTIL.load(Ordering::Relaxed)
}

pub(crate) fn massive_get(path_and_query: &str) -> R<Value> {
    let token = env::get(env::MASSIVE).ok_or("Missing DG_MASSIVE_API_KEY")?;
    if !token
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
    {
        return Err("Check Massive key format".into());
    }
    let cur = now();
    if cur < MASSIVE_COOLDOWN_UNTIL.load(Ordering::Relaxed) {
        return Err("Massive API in 429 rate-limit cooldown; using Alpaca primary feeds".into());
    }
    let cfg = format!(
        "header = \"Accept: application/json\"\nheader = \"Authorization: Bearer {token}\"\nurl = \"https://api.massive.com{path_and_query}\"\n"
    );
    match sources::download(&cfg) {
        Ok(v) => Ok(v),
        Err(e) => {
            let low = e.to_ascii_lowercase();
            if low.contains("429") || low.contains("rate") || low.contains("too many") {
                MASSIVE_COOLDOWN_UNTIL.store(cur + 90, Ordering::Relaxed);
            }
            Err(e)
        }
    }
}

fn fred_latest(series: &str, as_of: i64) -> Option<f64> {
    let key = env::get(env::FRED)?;
    let url = format!(
        "https://api.stlouisfed.org/fred/series/observations?series_id={series}&file_type=json&sort_order=desc&limit=20&api_key={}",
        sources::encode(key)
    );
    let cfg = format!("header = \"Accept: application/json\"\nurl = \"{url}\"\n");
    let v = sources::download(&cfg).ok()?;
    let as_of_date = Utc.timestamp_opt(as_of, 0).single()?.date_naive();
    for obs in v["observations"].as_array()? {
        let d = NaiveDate::parse_from_str(obs["date"].as_str()?, "%Y-%m-%d").ok()?;
        if d <= as_of_date {
            if let Ok(val) = obs["value"].as_str()?.parse::<f64>() {
                if val.is_finite() {
                    return Some(val);
                }
            }
        }
    }
    None
}

fn fetch_alpaca_bars(symbols: &[String], as_of: i64) -> R<BTreeMap<String, Vec<OhlcvBar>>> {
    let start_ts = as_of - 240 * 86400;
    let start_iso = DateTime::from_timestamp(start_ts, 0)
        .ok_or("Bad start timestamp")?
        .to_rfc3339();
    let end_iso = DateTime::from_timestamp(as_of, 0)
        .ok_or("Bad end timestamp")?
        .to_rfc3339();
    let enc_start = sources::encode(&start_iso);
    let enc_end = sources::encode(&end_iso);
    let mut out: BTreeMap<String, Vec<OhlcvBar>> = BTreeMap::new();

    for chunk in symbols.chunks(40) {
        let joined = chunk.join(",");
        let enc_syms = sources::encode(&joined);
        let mut page_token: Option<String> = None;
        for _page in 0..8 {
            let mut route = format!(
                "/v2/stocks/bars?symbols={enc_syms}&timeframe=1Day&start={enc_start}&end={enc_end}&limit=10000&adjustment=split&feed=iex"
            );
            if let Some(tok) = &page_token {
                route.push_str("&page_token=");
                route.push_str(&sources::encode(tok));
            }
            let v = match Paper.send(&route, None) {
                Ok(v) => v,
                Err(_) if out.is_empty() && page_token.is_none() => {
                    return Err("Alpaca bars request failed".into());
                }
                Err(_) => break,
            };
            if let Some(obj) = v["bars"].as_object() {
                for (sym, arr) in obj {
                    let entry = out.entry(sym.clone()).or_default();
                    if let Some(bars) = arr.as_array() {
                        for b in bars {
                            let at = b["t"].as_str().and_then(parse_iso_unix).unwrap_or(0);
                            let open = b["o"].as_f64().unwrap_or(0.0);
                            let high = b["h"].as_f64().unwrap_or(0.0);
                            let low = b["l"].as_f64().unwrap_or(0.0);
                            let close = b["c"].as_f64().unwrap_or(0.0);
                            let volume = b["v"].as_f64().unwrap_or(0.0);
                            if at > 0 && at <= as_of && close > 0.0 {
                                entry.push(OhlcvBar {
                                    at,
                                    open,
                                    high,
                                    low,
                                    close,
                                    volume,
                                    amount: b["vw"].as_f64().map(|vw| vw * volume),
                                });
                            }
                        }
                    }
                }
            }
            page_token = v["next_page_token"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            if page_token.is_none() {
                break;
            }
        }
    }
    Ok(out)
}

fn score_headline_sentiment(text: &str) -> f64 {
    const POS: &[&str] = &[
        "beat", "upgrade", "growth", "record", "raises", "approval", "strong", "surge", "rally", "outperform",
    ];
    const NEG: &[&str] = &[
        "miss", "downgrade", "lawsuit", "investigation", "cuts", "recall", "warning", "loss", "drop", "underperform",
    ];
    let low = text.to_ascii_lowercase();
    let pos = POS.iter().filter(|w| low.contains(*w)).count() as f64;
    let neg = NEG.iter().filter(|w| low.contains(*w)).count() as f64;
    if pos + neg > 0.0 {
        (pos - neg) / (pos + neg)
    } else {
        0.0
    }
}

fn fetch_alpaca_news_batch(symbols: &[String], as_of: i64) -> BTreeMap<String, (i64, f64, String)> {
    let mut per_sym: BTreeMap<String, (i64, f64, i64, String)> = BTreeMap::new();
    let Some(end_iso) = DateTime::from_timestamp(as_of, 0).map(|d| d.to_rfc3339()) else {
        return BTreeMap::new();
    };
    let Some(start_iso) = DateTime::from_timestamp(as_of - 7 * 86400, 0).map(|d| d.to_rfc3339()) else {
        return BTreeMap::new();
    };
    let enc_start = sources::encode(&start_iso);
    let enc_end = sources::encode(&end_iso);
    for chunk in symbols.chunks(35) {
        let route = format!(
            "/v1beta1/news?symbols={}&start={enc_start}&end={enc_end}&limit=50&sort=desc",
            sources::encode(&chunk.join(",")),
        );
        let Ok(v) = Paper.send(&route, None) else {
            continue;
        };
        let Some(articles) = v["news"].as_array() else {
            continue;
        };
        for art in articles {
            let pub_at = art["updated_at"]
                .as_str()
                .or_else(|| art["created_at"].as_str())
                .and_then(parse_iso_unix)
                .unwrap_or(0);
            if pub_at <= 0 || pub_at > as_of || (as_of - pub_at) > 7 * 86400 {
                continue;
            }
            let headline = art["headline"].as_str().unwrap_or("");
            let summary = art["summary"].as_str().unwrap_or("");
            let sent = score_headline_sentiment(&format!("{headline} {summary}"));
            let snippet = format!(
                "Alpaca news ({pub_at}): {}",
                headline.chars().take(180).collect::<String>()
            );
            let Some(art_syms) = art["symbols"].as_array() else {
                continue;
            };
            for s in art_syms {
                let Some(sym) = s.as_str() else {
                    continue;
                };
                if !chunk.iter().any(|c| c == sym) {
                    continue;
                }
                let entry = per_sym.entry(sym.to_string()).or_insert((0, 0.0, 0, String::new()));
                entry.1 += sent;
                entry.2 += 1;
                if pub_at > entry.0 {
                    entry.0 = pub_at;
                    entry.3 = snippet.clone();
                }
            }
        }
    }
    per_sym
        .into_iter()
        .filter(|(_, (_, _, cnt, _))| *cnt > 0)
        .map(|(sym, (best_at, sum_s, cnt, line))| {
            (sym, (best_at, (sum_s / cnt as f64).clamp(-1.0, 1.0), line))
        })
        .collect()
}

fn fetch_massive_bars(sym: &str, as_of: i64) -> R<Vec<OhlcvBar>> {
    let from = DateTime::from_timestamp(as_of - 240 * 86400, 0)
        .ok_or("Bad start")?
        .format("%Y-%m-%d")
        .to_string();
    let to = DateTime::from_timestamp(as_of, 0)
        .ok_or("Bad end")?
        .format("%Y-%m-%d")
        .to_string();
    let v = massive_get(&format!(
        "/v2/aggs/ticker/{sym}/range/1/day/{from}/{to}?adjusted=true&sort=asc&limit=250"
    ))?;
    let mut list = Vec::new();
    if let Some(res) = v["results"].as_array() {
        for b in res {
            let at = b["t"].as_i64().unwrap_or(0) / 1000;
            let open = b["o"].as_f64().unwrap_or(0.0);
            let high = b["h"].as_f64().unwrap_or(0.0);
            let low = b["l"].as_f64().unwrap_or(0.0);
            let close = b["c"].as_f64().unwrap_or(0.0);
            let volume = b["v"].as_f64().unwrap_or(0.0);
            if at > 0 && at <= as_of && close > 0.0 {
                list.push(OhlcvBar {
                    at,
                    open,
                    high,
                    low,
                    close,
                    volume,
                    amount: b["vw"].as_f64().map(|vw| vw * volume),
                });
            }
        }
    }
    list.sort_by_key(|x| x.at);
    Ok(list)
}

fn fetch_massive_news_sentiment(sym: &str, as_of: i64) -> Option<(i64, f64, String)> {
    let as_of_iso = DateTime::from_timestamp(as_of, 0)?.to_rfc3339();
    let path = format!(
        "/v2/reference/news?ticker={sym}&published_utc.lte={}&order=desc&limit=8",
        sources::encode(&as_of_iso)
    );
    let v = massive_get(&path).ok()?;
    let results = v["results"].as_array()?;
    let pos_words = ["beat", "upgrade", "growth", "record", "raises", "approval", "strong", "surge"];
    let neg_words = ["miss", "downgrade", "lawsuit", "investigation", "cuts", "recall", "warning", "loss"];
    let mut best_at = 0_i64;
    let mut headline = String::new();
    let mut score_sum = 0.0_f64;
    let mut count = 0_i64;
    for art in results {
        let pub_at = art["published_utc"].as_str().and_then(parse_iso_unix).unwrap_or(0);
        if pub_at <= 0 || pub_at > as_of || (as_of - pub_at) > 7 * 86400 {
            continue;
        }
        let title = art["title"].as_str().unwrap_or("");
        let low = title.to_ascii_lowercase();
        let pos = pos_words.iter().filter(|w| low.contains(*w)).count() as f64;
        let neg = neg_words.iter().filter(|w| low.contains(*w)).count() as f64;
        if pos + neg > 0.0 {
            score_sum += (pos - neg) / (pos + neg);
        }
        if pub_at > best_at {
            best_at = pub_at;
            headline = format!("Massive news ({pub_at}): {}", title.chars().take(180).collect::<String>());
        }
        count += 1;
    }
    if count == 0 {
        None
    } else {
        Some((best_at, (score_sum / count as f64).clamp(-1.0, 1.0), headline))
    }
}

fn fetch_courtlistener_event(sym: &str, as_of: i64) -> Option<(i64, f64, String)> {
    let key = env::get(env::COURT)?;
    let q = format!("\"{sym}\"");
    let cfg = format!(
        "header = \"Accept: application/json\"\nheader = \"Authorization: Token {key}\"\nurl = \"https://www.courtlistener.com/api/rest/v4/search/?type=r&q={}&order_by=dateFiled+desc\"\n",
        sources::encode(&q)
    );
    let v = sources::download(&cfg).ok()?;
    let as_of_date = Utc.timestamp_opt(as_of, 0).single()?.date_naive();
    let arr = v["results"].as_array()?;
    for item in arr.iter().take(5) {
        let date_str = item["dateFiled"].as_str()?;
        let d = NaiveDate::parse_from_str(date_str.get(..10)?, "%Y-%m-%d").ok()?;
        if d <= as_of_date && (as_of_date - d).num_days() <= 14 {
            let filed_ts = d.and_hms_opt(21, 0, 0)?.and_utc().timestamp().min(as_of);
            let case_name = item["caseName"].as_str().unwrap_or("Federal docket");
            let court = item["court"].as_str().unwrap_or("court");
            let ev = format!("CourtListener {court} ({date_str}): {}", case_name.chars().take(160).collect::<String>());
            return Some((filed_ts, -0.25, ev));
        }
    }
    None
}

fn is_universe_token(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_uppercase().as_str(),
        "*" | "UNIVERSE" | "ALL"
    )
}

fn fetch_held_position_symbols() -> Vec<String> {
    let mut held = Vec::new();
    if env::pair(true).is_none() {
        return held;
    }
    if let Ok(v) = Paper.send("/v2/positions", None) {
        if let Some(arr) = v.as_array() {
            for pos in arr {
                if let Some(sym) = pos["symbol"].as_str() {
                    let up = sym.trim().to_ascii_uppercase();
                    if symbol(&up) && !held.contains(&up) {
                        held.push(up);
                    }
                }
            }
        }
    }
    held
}

/// Discovers an expanded `main`-branch US equity universe via Alpaca Paper/Data
/// (held positions + core multi-sector listings + most-actives + tradable NYSE/NASDAQ assets),
/// screening snapshots for `Close >= $3.00` and liquid trading activity.
fn discover_alpaca_universe(
    on_progress: &mut dyn FnMut(&str, usize, usize, &str),
) -> (Vec<String>, BTreeMap<String, String>) {
    on_progress("universe", 0, 3, "Collecting held & core equity listings");
    let mut asset_names: BTreeMap<String, String> = BTreeMap::new();
    let held = fetch_held_position_symbols();
    let held_set: BTreeSet<String> = held.iter().cloned().collect();
    let mut candidates: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();

    for sym in &held {
        if seen.insert(sym.clone()) {
            candidates.push(sym.clone());
        }
    }
    for &(sym, _) in MAIN_UNIVERSE_ENTRIES {
        if symbol(sym) && seen.insert(sym.to_string()) {
            candidates.push(sym.to_string());
        }
    }

    if env::pair(true).is_some() {
        on_progress("universe", 1, 3, "Querying Alpaca most-actives & active assets");
        if let Ok(v) = Paper.send("/v1beta1/screener/stocks/most-actives?by=volume&top=100", None) {
            if let Some(arr) = v["most_actives"].as_array() {
                for item in arr {
                    if let Some(s) = item["symbol"].as_str() {
                        let up = s.trim().to_ascii_uppercase();
                        if symbol(&up) && up.len() <= 5 && seen.insert(up.clone()) {
                            candidates.push(up);
                        }
                    }
                }
            }
        }
        if let Ok(v) = Paper.send("/v2/assets?status=active&asset_class=us_equity", None) {
            if let Some(arr) = v.as_array() {
                for a in arr {
                    let tradable = a["tradable"].as_bool().unwrap_or(false);
                    let marginable = a["marginable"].as_bool().unwrap_or(false);
                    let shortable = a["shortable"].as_bool().unwrap_or(false);
                    let exch = a["exchange"].as_str().unwrap_or("");
                    let Some(s) = a["symbol"].as_str() else {
                        continue;
                    };
                    let up = s.trim().to_ascii_uppercase();
                    if let Some(name) = a["name"].as_str() {
                        if symbol(&up) {
                            asset_names.entry(up.clone()).or_insert_with(|| name.to_string());
                        }
                    }
                    if candidates.len() >= 550 {
                        continue;
                    }
                    if tradable
                        && (marginable || shortable)
                        && matches!(exch, "NYSE" | "NASDAQ" | "ARCA")
                        && symbol(&up)
                        && up.len() <= 4
                        && !up.contains('.')
                        && !up.contains('-')
                        && seen.insert(up.clone())
                    {
                        candidates.push(up);
                    }
                }
            }
        }

        // Screen via Alpaca snapshots (`Close >= $3.00` & active volume) and rank by dollar volume
        on_progress("universe", 2, 3, "Screening Alpaca snapshots (Close >= $3, liquidity)");
        let mut ranked: Vec<(f64, bool, String)> = Vec::new();
        for chunk in candidates.chunks(250) {
            let route = format!(
                "/v2/stocks/snapshots?symbols={}&feed=iex",
                sources::encode(&chunk.join(","))
            );
            let Ok(snaps) = Paper.send(&route, None) else {
                continue;
            };
            let Some(obj) = snaps.as_object() else {
                continue;
            };
            for (sym, snap) in obj {
                let close = snap["dailyBar"]["c"]
                    .as_f64()
                    .or_else(|| snap["latestTrade"]["p"].as_f64())
                    .or_else(|| snap["prevDailyBar"]["c"].as_f64())
                    .unwrap_or(0.0);
                let vol = snap["dailyBar"]["v"]
                    .as_f64()
                    .filter(|v| *v > 0.0)
                    .or_else(|| snap["prevDailyBar"]["v"].as_f64())
                    .unwrap_or(0.0);
                let is_held = held_set.contains(sym);
                let is_core = MAIN_UNIVERSE_ENTRIES.iter().any(|&(s, _)| s == sym);
                // Free Alpaca IEX feed captures ~2-5% of consolidated volume (`10k IEX` ~ `350k consolidated`)
                if close >= 3.0 && (is_held || is_core || vol >= 10_000.0) {
                    let boost = if is_held {
                        1e15
                    } else if is_core {
                        1e12
                    } else {
                        0.0
                    };
                    ranked.push((boost + close * vol.max(1.0), is_held, sym.clone()));
                }
            }
        }
        if ranked.len() >= 10 {
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            ranked.truncate(LIVE_UNIVERSE_CAP);
            on_progress("universe", 3, 3, &format!("Selected {} liquid US equities", ranked.len()));
            return (ranked.into_iter().map(|(_, _, s)| s).collect(), asset_names);
        }
    }

    candidates.truncate(LIVE_UNIVERSE_CAP);
    on_progress("universe", 3, 3, &format!("Using {} core universe listings", candidates.len()));
    (candidates, asset_names)
}

/// The full forecast screen, before data availability, model and portfolio filters.
#[derive(Serialize, Deserialize)]
pub struct Selection {
    pub watchlist: Vec<String>,
    pub at: i64,
    pub syms: Vec<String>,
    pub asset_names: BTreeMap<String, String>,
    pub use_universe: bool,
}

pub fn select_watchlist(
    watchlist: &[String],
    on_progress: &mut dyn FnMut(&str, usize, usize, &str),
) -> Selection {
    let use_universe = watchlist.is_empty() || watchlist.iter().any(|s| is_universe_token(s));
    let (syms, mut asset_names): (Vec<String>, BTreeMap<String, String>) = if use_universe {
        discover_alpaca_universe(on_progress)
    } else {
        let mut s: Vec<String> = watchlist
            .iter()
            .map(|w| w.trim().to_ascii_uppercase())
            .filter(|w| symbol(w))
            .collect();
        s.sort();
        s.dedup();
        (s, BTreeMap::new())
    };
    let selected: BTreeSet<_> = syms.iter().collect();
    asset_names.retain(|symbol, _| selected.contains(symbol));
    Selection {
        watchlist: watchlist.to_vec(),
        at: now(),
        syms,
        asset_names,
        use_universe,
    }
}

/// Build the causal inputs first. All live quotes are collected after inference
/// and optimization so they can be frozen at a separate decision per symbol.
pub fn fetch_live_study_input_with_progress(
    selection: Selection,
    as_of: i64,
    recent_sec_filings: &[crate::backtest::EventVersion],
    on_progress: &mut dyn FnMut(&str, usize, usize, &str),
) -> R<SignalStudyInput> {
    let Selection { syms, asset_names, use_universe, .. } = selection;
    if syms.len() < 2 {
        return Err("Provide \"UNIVERSE\" or at least 2 valid watchlist symbols for cross-sectional alpha neutralization".into());
    }
    let mut query_syms = syms.clone();
    if !query_syms.iter().any(|s| s == "SPY") {
        query_syms.push("SPY".into());
    }

    on_progress("bars", 0, syms.len(), &format!("Fetching Alpaca daily bars ({} symbols)", query_syms.len()));
    let mut bars_map = if env::pair(true).is_some() {
        fetch_alpaca_bars(&query_syms, as_of).unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let closes = tempus_v32::history(as_of)?;
    for bars in bars_map.values_mut() {
        tempus_v32::provider_sessions(bars, &closes);
    }
    // Require a complete session-aligned price window before scoring any asset.
    if syms.len() <= 12 && massive_available_now() {
        for sym in &query_syms {
            if !massive_available_now() {
                break;
            }
            let missing = bars_map.get(sym).is_none_or(|b| b.len() < closes.len());
            if missing {
                if let Ok(mut mb) = fetch_massive_bars(sym, as_of) {
                    tempus_v32::provider_sessions(&mut mb, &closes);
                    if !mb.is_empty() {
                        bars_map.insert(sym.clone(), mb);
                    }
                }
            }
        }
    }
    on_progress("bars", syms.len(), syms.len(), &format!("Loaded OHLCV bars for {} symbols", bars_map.len()));

    let benchmark_bars = bars_map.get("SPY").cloned().unwrap_or_default();
    let dgs3mo = fred_latest("DGS3MO", as_of).map(|pct| (pct / 100.0).clamp(0.0, 0.25));
    let vix_close = fred_latest("VIXCLS", as_of);

    on_progress("events", 0, syms.len(), "Fetching Alpaca batch news & macro inputs");
    let alpaca_news = if env::pair(true).is_some() {
        fetch_alpaca_news_batch(&syms, as_of)
    } else {
        BTreeMap::new()
    };

    let total_syms = syms.len();
    let mut tickers = Vec::new();
    for (idx, sym) in syms.iter().enumerate() {
        let Some(bars) = bars_map.remove(sym) else {
            continue;
        };
        if bars.len() != closes.len() {
            continue;
        }
        let last_close = bars.last().map_or(0.0, |b| b.close);
        if use_universe && last_close < 3.0 {
            continue;
        }
        let mut sector = sector_for_symbol(sym, asset_names.get(sym).map(String::as_str));
        let mut market_cap = None;
        let mut shares_outstanding = None;
        if sector == "Other" && syms.len() <= 6 && massive_available_now() {
            if let Ok(det) = massive_get(&format!("/v3/reference/tickers/{sym}")) {
                let r = &det["results"];
                if let Some(desc) = r["sic_description"].as_str() {
                    if !desc.trim().is_empty() {
                        sector = desc.to_string();
                    }
                }
                market_cap = r["market_cap"].as_f64();
                shares_outstanding = r["share_class_shares_outstanding"].as_f64();
            }
        }

        // Public events: Alpaca batch news + SEC filings (+ optional Massive/CourtListener for small watchlists)
        let mut ev_pieces = Vec::new();
        let mut best_event_at = bars.last().unwrap().at;
        let mut legal_sig = None;

        let mut sentiment_sig = None;

        if let Some((nat, sent, line)) = alpaca_news.get(sym) {
            best_event_at = best_event_at.min(as_of).max(*nat);
            sentiment_sig = Some(*sent);
            ev_pieces.push(line.clone());
        } else if syms.len() <= 6 && massive_available_now() {
            if let Some((nat, sent, line)) = fetch_massive_news_sentiment(sym, as_of) {
                best_event_at = best_event_at.min(as_of).max(nat);
                sentiment_sig = Some(sent);
                ev_pieces.push(line);
            }
        }
        if syms.len() <= 15 {
            if let Some((cat, lsig, line)) = fetch_courtlistener_event(sym, as_of) {
                best_event_at = cat.min(as_of);
                legal_sig = Some(lsig);
                ev_pieces.push(line);
            }
        }
        let event = if let Some(ev) = recent_sec_filings.iter().find(|e| {
            e.ticker == *sym
                && e.status == "verified"
                && e.usable_at
                    .is_some_and(|u| u <= as_of && as_of - u <= 172800)
        }) {
            let mut scores = [None; 6];
            if let Some(i) = crate::backtest::family_index(&ev.family) {
                scores[i] = ev.signal
            }
            Some(EventEvidenceInput {
                legal: scores[0],
                earnings: scores[1],
                footnotes: scores[2],
                insiders: scores[3],
                bdc: scores[4],
                sentiment: sentiment_sig,
                event_at: ev.usable_at.unwrap(),
                evidence: ev.evidence.clone(),
                verified: true,
            })
        } else if !ev_pieces.is_empty() {
            Some(EventEvidenceInput {
                legal: legal_sig,
                earnings: None,
                footnotes: None,
                insiders: None,
                bdc: None,
                sentiment: sentiment_sig,
                event_at: best_event_at.min(as_of),
                evidence: ev_pieces.join(" | "),
                verified: false,
            })
        } else {
            None
        };

        if (idx + 1) % 25 == 0 || idx + 1 == total_syms {
            on_progress("events", idx + 1, total_syms, sym);
        }

        tickers.push(TickerHistoryInput {
            ticker: sym.clone(),
            sector,
            market_cap,
            shares_outstanding,
            bars,
            event,
            options: Vec::new(),
        });
    }

    if tickers.len() < 2 {
        return Err("Insufficient historical bars fetched for universe/watchlist (need >= 2 symbols with 128 consecutive completed sessions)".into());
    }

    Ok(SignalStudyInput {
        as_of,
        risk_free_rate: dgs3mo,
        vix_close,
        benchmark_bars,
        cftc_043602: vec![],
        tickers,
    })
}

impl SignalStudyInput {
    /// Deterministic multi-sector offline study example with 128 causal bars per ticker & option chains.
    pub fn sample(as_of: i64) -> Self {
        let times = tempus_v32::history(as_of).expect("valid sample clock");
        let bench_bars: Vec<OhlcvBar> = (0..times.len())
            .map(|i| {
                let c = 500.0 + (i as f64) * 0.4 + ((i as f64) * 0.25).sin() * 2.2;
                OhlcvBar {
                    at: times[i],
                    open: c - 0.5,
                    high: c + 1.2,
                    low: c - 1.2,
                    close: c,
                    volume: 45_000_000.0,
                    amount: None,
                }
            })
            .collect();

        let specs = [
            ("AAPL", "Technology", 3.1e12, 220.0, 0.0022, 1.2),
            ("MSFT", "Technology", 2.9e12, 410.0, 0.0018, 1.1),
            ("JPM", "Financial", 6.1e11, 210.0, 0.0010, 1.0),
            ("LLY", "Healthcare", 7.8e11, 780.0, 0.0025, 0.7),
            ("XOM", "Energy", 5.1e11, 118.0, -0.0015, 0.9),
            ("FICTA", "Technology", 1.2e10, 100.0, -0.0030, 1.4),
        ];

        let mut tickers = Vec::new();
        for (idx, &(sym, sec, mcap, base_p, drift, beta)) in specs.iter().enumerate() {
            let bars: Vec<OhlcvBar> = (0..times.len())
                .map(|i| {
                    let wave = ((i as f64) * 0.35 + idx as f64).sin() * 0.8 * beta;
                    let c = (base_p * (1.0 + drift * (i as f64 - 22.0)) + wave).max(5.0);
                    OhlcvBar {
                        at: times[i],
                        open: c - 0.3,
                        high: c + 0.9,
                        low: c - 0.9,
                        close: c,
                        volume: 1_500_000.0 + (i as f64) * 12_000.0,
                        amount: None,
                    }
                })
                .collect();
            let last_close = bars.last().unwrap().close;
            let strike = ((last_close * 100.0) / 100.0).round() as i64 * 100;
            let exp = (Utc.timestamp_opt(as_of, 0).single().unwrap().date_naive() + chrono::Days::new(32))
                .format("%Y-%m-%d")
                .to_string();
            let right = if drift < 0.0 { "put" } else { "call" };
            let delta = if right == "put" { -0.45 } else { 0.45 };
            let options = vec![OptionCandidateInput {
                expiry: exp,
                strike,
                right: right.into(),
                bid: 165,
                ask: 180,
                delta,
                size: 12,
                oi: 850,
                standard: true,
                feed: "indicative".into(),
                spot_mid: None,
                quote_at: as_of - 5,
                spot_at: as_of - 5,
                iv: None,
            }];
            tickers.push(TickerHistoryInput {
                ticker: sym.into(),
                sector: sec.into(),
                market_cap: Some(mcap),
                shares_outstanding: Some(mcap / last_close),
                bars,
                event: Some(EventEvidenceInput {
                    legal: None,
                    earnings: Some(if drift > 0.0 { 0.3 } else { -0.35 }),
                    footnotes: None,
                    insiders: None,
                    bdc: None,
                    sentiment: Some(if drift > 0.0 { 0.2 } else { -0.2 }),
                    event_at: as_of - 600,
                    evidence: format!("Sample study public filing for {sym} at {}", as_of - 600),
                    verified: false,
                }),
                options,
            });
        }
        Self {
            as_of,
            risk_free_rate: Some(0.0425),
            vix_close: Some(16.5),
            benchmark_bars: bench_bars,
            cftc_043602: vec![],
            tickers,
        }
    }
}

/// Checks presence and loadability of ALL three signal generation models (TFT, Kronos-small, Chronos-Bolt-small).
pub fn models_check(explicit_dir: Option<&Path>) -> R<Value> {
    let root = tft::resolve_models_dir(explicit_dir)?;
    let tft_dir = tft::resolve_tft_dir(&root);
    tempus_v32::check(&tft_dir)?;

    let chronos_cfg = root.join("chronos-bolt-small.config.json");
    let chronos_w = root.join("chronos-bolt-small.safetensors");
    let _chronos = ChronosBoltModel::load(&chronos_cfg, &chronos_w)?;

    let tok_cfg = root.join("Kronos-Tokenizer-base/config.json");
    let tok_w = root.join("Kronos-Tokenizer-base/model.safetensors");
    let kro_cfg = root.join("Kronos-small.config.json");
    let kro_w = root.join("Kronos-small.safetensors");
    let _kronos = KronosModel::load(&tok_cfg, &tok_w, &kro_cfg, &kro_w)?;

    Ok(json!({
        "models_dir": root.display().to_string(),
        "tempus_default": tempus_v32::NAME,
        "tft_onnx_verified": true,
        "tft_ort_runtime_available": true,
        "tft_graph_checked": true,
        "kronos_small_loaded": true,
        "chronos_bolt_small_loaded": true,
    }))
}

/// Report coverage without saving raw quotes, model inputs, evidence, or
/// decisions. These quantities describe the original $500 study only.
fn live_summary(output:&SignalGenerationOutput,indicative:bool)->Value {
    let book=crate::engine::Book::default();
    let risk=crate::risk::Risk::default();
    let mut stock_sized=0;
    let mut stock_stress_positive=0;
    let mut stock_blocks=BTreeMap::<String,usize>::new();
    for row in &output.batch.rows {
        if let Some(stock)=&row.stock {
            if !crate::engine::spread_ok(stock.iex.bid,stock.iex.ask) {
                *stock_blocks.entry("Spread".into()).or_default()+=1;
                continue;
            }
            match stock.ticket(&book,risk) {
                Ok(ticket)=>{
                    stock_sized+=1;
                    stock_stress_positive+=usize::from(ticket.stress_net>0);
                }
                Err(reason)=>*stock_blocks.entry(reason.into()).or_default()+=1,
            }
        }
    }
    serde_json::json!({
        "read_only":true, "as_of":output.as_of,"feed":if indicative {"indicative"} else {"opra"},
        "models":output.models_used,"warning_count":output.model_warnings.len(),
        "modeled":output.batch.rows.len(),"spendable_cents":risk.spendable(&book),
        "summary":crate::screen::summarize(&output.screens),
        "positive_stock_allocations":output.alpha.assets.iter().filter(|a|a.opt_weight>0.&&a.alpha_pure>0.).count(),
        "stocks_sized_before_review":stock_sized,"stocks_with_positive_stressed_net_before_review":stock_stress_positive,
        "stock_sizing_exclusions":stock_blocks,
        "net_beta":output.alpha.portfolio.net_beta
    })
}

pub fn run(args: &[String]) -> R<bool> {
    match args.first().map(String::as_str) {
        Some("--tft-v32-check" | "--tft-v32-run") => {
            tempus_v32::run(args)?;
            Ok(true)
        }
        Some("--tft-v31-check" | "--tft-v31-run") => {
            tempus_v31::run(args)?;
            Ok(true)
        }
        Some("--models-check") => {
            let explicit = args.get(1).map(Path::new);
            let res = models_check(explicit)?;
            println!("{}", serde_json::to_string_pretty(&res).map_err(err)?);
            Ok(true)
        }
        Some("--generate-signals-example") => {
            let out = args.get(1).ok_or("Use --generate-signals-example OUTPUT.json")?;
            let path = Path::new(out);
            if path.exists() {
                return Err("Choose a new output file".into());
            }
            let sample = SignalStudyInput::sample(now());
            let encoded = serde_json::to_vec_pretty(&sample).map_err(err)?;
            fs::write(path, encoded).map_err(err)?;
            println!("Wrote example 6-symbol SignalStudyInput to {}.", path.display());
            Ok(true)
        }
        Some("--generate-signals" | "--generate-signals-v32" | "--generate-signals-v31" | "--generate-signals-v3") => {
            let input_path = args.get(1).ok_or("Use --generate-signals INPUT.json OUTPUT.json [MODELS_DIR]")?;
            let output_path = args.get(2).ok_or("Use --generate-signals INPUT.json OUTPUT.json [MODELS_DIR]")?;
            let models_dir = args.get(3).map(Path::new);
            let bytes = fs::read(input_path).map_err(err)?;
            let study: SignalStudyInput = serde_json::from_slice(&bytes).map_err(err)?;
            let cfg = SignalGenConfig {
                tempus: match args[0].as_str() {
                    "--generate-signals-v3" => Tempus::Legacy,
                    "--generate-signals-v31" => Tempus::T217,
                    _ => Tempus::NextGen,
                },
                ..Default::default()
            };
            let result = generate_signals(&study, models_dir, &cfg)?;
            let encoded = serde_json::to_vec_pretty(&result).map_err(err)?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output_path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, &encoded))
                .map_err(err)?;
            println!(
                "Generated {} signals via [{}]; portfolio net_beta={:.4}, sharpe={:.2}.",
                result.batch.rows.len(),
                result.models_used.join(", "),
                result.alpha.portfolio.net_beta,
                result.alpha.portfolio.expected_sharpe
            );
            Ok(true)
        }
        Some("--generate-signals-live") => {
            let syms_csv = args.get(1).ok_or("Use --generate-signals-live UNIVERSE|SYM1,SYM2,... OUTPUT.json|--summary [--feed opra|indicative]")?;
            let output_path = args.get(2).ok_or("Use --generate-signals-live UNIVERSE|SYM1,SYM2,... OUTPUT.json|--summary [--feed opra|indicative]")?;
            let indicative = match &args[3..] {
                [] => false,
                [flag,feed] if flag=="--feed" && feed=="opra"=>false,
                [flag,feed] if flag=="--feed" && feed=="indicative"=>true,
                _=>return Err("Choose --feed opra or --feed indicative".into())
            };
            let watchlist: Vec<String> = syms_csv.split(',').map(|s| s.trim().to_string()).collect();
            let as_of_ts = now();
            let study = fetch_live_study_input_with_progress(
                select_watchlist(&watchlist, &mut |_, _, _, _| {}),
                as_of_ts,
                &[],
                &mut |_, _, _, _| {},
            )?;
            let live_opts = Some((indicative, None));
            let mut cfg = SignalGenConfig { allow_indicative:indicative, ..Default::default() };
            cfg.alpha.portfolio_value = crate::risk::Risk::default().capital_cents as f64/100.;
            let result = generate_signals_with_progress(
                &study,
                None,
                &cfg,
                live_opts,
                &mut |_, _, _, _| {},
            )?;
            if output_path=="--summary" {
                println!("{}",serde_json::to_string_pretty(&live_summary(&result,indicative)).map_err(err)?);
                return Ok(true);
            }
            let encoded = serde_json::to_vec_pretty(&result).map_err(err)?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output_path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, &encoded))
                .map_err(err)?;
            println!(
                "Generated {} live signals via [{}] · net_beta={:.4}.",
                result.batch.rows.len(),
                result.models_used.join(", "),
                result.alpha.portfolio.net_beta
            );
            println!("{}",serde_json::to_string(&crate::screen::summarize(&result.screens)).map_err(err)?);
            Ok(true)
        }
        Some("--enrich-backtest") => {
            let bt_in = args.get(1).ok_or("Use --enrich-backtest BACKTEST.json STUDY.json OUTPUT.json")?;
            let study_in = args.get(2).ok_or("Use --enrich-backtest BACKTEST.json STUDY.json OUTPUT.json")?;
            let out_p = args.get(3).ok_or("Use --enrich-backtest BACKTEST.json STUDY.json OUTPUT.json")?;
            let mut dataset: BacktestDataset =
                serde_json::from_slice(&fs::read(bt_in).map_err(err)?).map_err(err)?;
            let study: SignalStudyInput =
                serde_json::from_slice(&fs::read(study_in).map_err(err)?).map_err(err)?;
            let (updated, used) = enrich_backtest_with_models(&mut dataset, &study, None, &SignalGenConfig::default())?;
            let encoded = serde_json::to_vec_pretty(&dataset).map_err(err)?;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(out_p)
                .and_then(|mut f| std::io::Write::write_all(&mut f, &encoded))
                .map_err(err)?;
            println!(
                "Enriched {} observations using [{}] without look-ahead.",
                updated,
                used.join(", ")
            );
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_rank_is_frozen_before_affordability() {
        let at = crate::DEMO_START;
        let mut item = SignalStudyInput::sample(at).tickers.remove(0);
        let mut preferred = item.options[0].clone();
        preferred.expiry = crate::engine::day(at + 45 * 86400).to_string();
        preferred.strike = 10000;
        preferred.quote_at = at;
        preferred.spot_at = at;
        preferred.standard = true;
        preferred.feed = "indicative".into();
        preferred.right = "call".into();
        preferred.delta = 0.45;
        preferred.oi = 150;
        preferred.size = 2;
        preferred.bid = 349;
        preferred.ask = 350;
        preferred.iv = Some(0.25);
        let mut cheap = preferred.clone();
        cheap.delta = 0.3;
        cheap.bid = 8;
        cheap.ask = 9;
        item.options = vec![cheap, preferred];
        let cfg = SignalGenConfig {
            budget_cents: 1000,
            ..Default::default()
        };
        let mut scan = Screen::new("AAPL", "indicative", at);
        scan.listed = item.options.len();
        let q = select_best_option(&item.options, &mut scan, 0.02, 1., 100., 0.04, &cfg).unwrap();
        assert_eq!((scan.qualified, scan.fits_500), (2, 1));
        assert_eq!(scan.outcome, "Cost limit");
        assert_eq!(q.ask, 350);
        assert!(q.ask * 100 > cfg.budget_cents);
    }

    #[test]
    fn live_scans_include_all_reviewed_events_and_decay_over_nontrading_days() {
        assert_eq!(live_screen_count(150, 3),10);
        assert_eq!(live_screen_count(150, 21),21);
        assert_eq!(live_screen_count(15, 0),15);
        // Wednesday heading into Thanksgiving. Fri, Mon and Tue are the next three sessions.
        let wed=chrono::DateTime::parse_from_rfc3339("2026-11-25T15:00:00Z").unwrap().timestamp();
        assert_eq!(remaining_days(wed,45,3),Some(39));
        assert_eq!(remaining_days(wed,19,3),None);
    }

    #[test]
    fn sample_signals_run_models_and_beta_neutral_mvo_without_lookahead() {
        let models_dir = Path::new("Models");
        if !models_dir.join("chronos-bolt-small.safetensors").is_file() {
            return;
        }
        let as_of = 1_796_000_000_i64;
        let mut study = SignalStudyInput::sample(as_of);
        let mut cfg = SignalGenConfig::default();
        cfg.kronos_samples = 1;
        if !tft::ort_available() {
            cfg.tempus = Tempus::Legacy;
        }

        let out1 = generate_signals(&study, Some(models_dir), &cfg).unwrap();
        if cfg.tempus == Tempus::NextGen {
            assert!(out1.models_used.contains(&tempus_v32::NAME.to_owned()));
        }
        assert!(out1.models_used.contains(&"chronos-bolt-small".to_string()));
        assert!(out1.models_used.contains(&"kronos-small".to_string()));
        assert_eq!(out1.batch.rows.len(), 6);
        assert!(out1.alpha.portfolio.alpha_beta_corr.abs() < 1e-6);
        assert!(out1.alpha.portfolio.net_beta.abs() < 1e-3);
        // Exercise the mapping from optimized assets back to immutable keys
        // even when the quote screen changes the row order.
        let mut trial=out1.clone();
        trial.batch.rows.reverse();
        for row in &mut trial.batch.rows {
            let asset=trial.alpha.assets.iter().find(|a|a.ticker==row.ticker).unwrap();
            row.signals[..5].fill(None);
            row.stock=Some(crate::equity::Stock::from_alpha(asset,crate::equity::Iex{bid:9999,ask:10000,size:10,quote_at:as_of},true,0.02,3));
        }
        let policies=crate::evidence::Session::test_outage().decisions(&crate::store::Settings::initial(),&trial);
        assert!(!policies.is_empty());
        for row in &trial.batch.rows {
            let a=trial.alpha.assets.iter().find(|a|a.ticker==row.ticker).unwrap();
            assert_eq!(policies.contains_key(&row.key()),a.alpha_pure*a.option_signal>0. && a.opt_weight*a.option_signal>0.);
        }
        for row in &out1.batch.rows {
            // Metadata alone is never evidence approval.
            assert!(!row.verified);
            let s6 = row.signals[5].unwrap();
            assert!((-1.0..=1.0).contains(&s6));
        }

        // Appending future bars AFTER `as_of` must not change outputs at `as_of` (point-in-time guarantee!)
        for t in &mut study.tickers {
            t.bars.push(OhlcvBar {
                at: as_of + 86400,
                open: 9999.0,
                high: 9999.0,
                low: 9999.0,
                close: 9999.0,
                volume: 99_000_000.0,
                amount: None,
            });
        }
        let out2 = generate_signals(&study, Some(models_dir), &cfg).unwrap();
        for (a, b) in out1.alpha.assets.iter().zip(out2.alpha.assets.iter()) {
            assert!((a.alpha_pure - b.alpha_pure).abs() < 1e-12);
            assert!((a.opt_weight - b.opt_weight).abs() < 1e-12);
        }
    }

    #[test]
    fn causal_tft_feature_builder_validates_against_embedded_schema() {
        let schema = tft::config().unwrap();
        let study = SignalStudyInput::sample(1_796_000_000);
        let t = &study.tickers[0];
        let refs: Vec<&OhlcvBar> = t.bars.iter().collect();
        let scaler = BTreeMap::new();
        let prep = build_causal_tft_row(t, &refs, study.as_of, &schema, &scaler).unwrap();
        let b = tft::Batch {
            as_of: study.as_of,
            synthetic: false,
            preprocessing_id: "test".into(),
            feature_names: schema.names().to_vec(),
            rows: vec![prep],
        };
        b.validate(&schema, study.as_of).unwrap();
    }

    #[test]
    fn sector_normalization_always_matches_tft_schema_and_covers_unknown_jpm() {
        let schema = tft::config().unwrap();
        let samples = [
            "Unknown",
            "",
            "Public Utilities",
            "Transportation",
            "Capital Goods",
            "Basic Industries",
            "Consumer Durables",
            "Consumer Non-Durables",
            "Consumer Services",
            "Real Estate Investment Trust",
            "NATIONAL COMMERCIAL BANKS",
            "PHARMACEUTICAL PREPARATIONS",
            "CRUDE PETROLEUM & NATURAL GAS",
        ];
        for raw in samples {
            let norm = normalize_sector(raw, &schema);
            assert!(
                schema.sectors().contains_key(&norm),
                "normalized sector {norm:?} from {raw:?} must exist in TFT schema"
            );
        }
        assert_eq!(sector_for_symbol("JPM", None), "Financial");
        assert_eq!(sector_for_symbol("AAPL", None), "Technology");
        assert_eq!(sector_for_symbol("XOM", None), "Energy");
        assert_eq!(sector_for_symbol("LLY", None), "Healthcare");
        assert_eq!(sector_for_symbol("PLD", None), "Real_Estate");
        assert_eq!(sector_for_symbol("ZZZZZ", Some("Acme Semiconductor Inc.")), "Technology");
        assert_eq!(sector_for_symbol("ZZZZZ", Some("Unknown Corp")), "Other");

        // Regression check for the live failure mode: JPM with messy/empty sector still validates for TFT.
        let mut study = SignalStudyInput::sample(1_796_000_000);
        for t in &mut study.tickers {
            t.sector = if t.ticker == "JPM" {
                "Unknown".into()
            } else {
                "Consumer Services".into()
            };
        }
        let scaler = BTreeMap::new();
        for t in &study.tickers {
            let refs: Vec<&OhlcvBar> = t.bars.iter().collect();
            let prep = build_causal_tft_row(t, &refs, study.as_of, &schema, &scaler).unwrap();
            let b = tft::Batch {
                as_of: study.as_of,
                synthetic: false,
                preprocessing_id: "test".into(),
                feature_names: schema.names().to_vec(),
                rows: vec![prep],
            };
            b.validate(&schema, study.as_of).unwrap();
        }
    }
}
