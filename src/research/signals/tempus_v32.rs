//! NextGen needs a complete, contemporaneous cross-section in one ONNX call.
use super::{
    raw_encoder,
    tempus_v31::{calendar, decode, Forecast, FEATURES},
    SignalStudyInput,
};
use crate::{
    calendar::{et_date, utc_from_et},
    engine::{symbol, R},
    kronos::OhlcvBar,
    now,
    ops::digest,
    store::err,
    tft::{self, DECODER, ENCODER, OUTPUTS, WIDTH},
};
use chrono::{Datelike, Duration, NaiveDate};
use ort::value::Tensor;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path};

pub(crate) const NAME: &str = "tempus-v3.2-nextgen";
const HISTORY: usize = 128;
const MANIFEST: &str = include_str!("../../../Models/Tempus_tft/v3.2/manifest.json");

#[derive(Deserialize)]
struct Package {
    model: String,
    sha256: String,
    bytes: u64,
    static_mean: [f32; 3],
    static_sd: [f32; 3],
    regime_mean: [f32; 4],
    regime_sd: [f32; 4],
    cftc_mean: [f32; 3],
    cftc_sd: [f32; 3],
}
fn package() -> R<Package> {
    serde_json::from_str(MANIFEST).map_err(err)
}

fn graph(root: &Path) -> R<Vec<u8>> {
    let p = package()?;
    let path = root.join("v3.2").join(p.model);
    if fs::metadata(&path).map_err(err)?.len() != p.bytes {
        return Err("Wrong Tempus v3.2 graph size".into());
    }
    let bytes = fs::read(path).map_err(err)?;
    if digest(&bytes) != p.sha256 {
        return Err("Wrong Tempus v3.2 graph digest".into());
    }
    Ok(bytes)
}

pub(super) fn history(as_of: i64) -> R<Vec<i64>> {
    if !(946684800..=253402214399).contains(&as_of) {
        return Err("Invalid session clock".into());
    }
    let cal = calendar()?;
    let mut day = et_date(as_of);
    let mut closes = Vec::with_capacity(HISTORY);
    while closes.len() < HISTORY {
        if let Some(s) = cal.session(day) {
            if s.close_utc + 60 <= as_of {
                closes.push(s.close_utc);
            }
        }
        day = day.pred_opt().ok_or("Invalid session date")?;
    }
    closes.reverse();
    Ok(closes)
}

fn valid(b: &OhlcvBar) -> bool {
    b.high >= b.open.max(b.close)
        && b.low <= b.open.min(b.close)
        && [b.open, b.high, b.low, b.close, b.volume]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
}

// Provider daily timestamps label the trading date, not the session close.
// Never convert a still-forming candle to a completed one.
pub(super) fn provider_sessions(bars: &mut Vec<OhlcvBar>, closes: &[i64]) {
    let dates: std::collections::BTreeMap<_, _> = closes.iter().map(|&c| (et_date(c), c)).collect();
    bars.retain_mut(|b| {
        if !(946684800..=253402214399).contains(&b.at) {
            return false;
        }
        let Some(&at) = dates.get(&et_date(b.at)) else {
            return false;
        };
        b.at = at;
        true
    });
    bars.sort_by_key(|b| b.at);
    if bars.len() != closes.len()
        || bars
            .iter()
            .zip(closes)
            .any(|(b, &at)| b.at != at || !valid(b))
    {
        bars.clear()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Positioning {
    pub known_at: i64,
    pub date: String,
    pub value: f64,
    pub change: Option<f64>,
}

fn positioning(rows: &[Positioning], times: &[i64], p: &Package) -> R<(Vec<f32>, usize)> {
    let mut reports = Vec::new();
    for row in rows {
        if row.known_at > times[times.len() - 1] + 60 {
            continue;
        }
        let date = NaiveDate::parse_from_str(&row.date, "%Y-%m-%d").map_err(err)?;
        if row.known_at < 946684800
            || date > et_date(row.known_at)
            || !(-1.0..=1.0).contains(&row.value)
            || row.change.is_some_and(|v| !(-2.0..=2.0).contains(&v))
        {
            return Err("Invalid CFTC 043602 observation".into());
        }
        let monday = date + Duration::days(7 - date.weekday().num_days_from_monday() as i64);
        reports.push((date, utc_from_et(monday, 34200).max(row.known_at), row));
    }
    reports.sort_by_key(|(date, _, row)| (*date, row.known_at));
    let mut features = Vec::with_capacity(times.len() * 4);
    let mut missing = 0;
    for &t in times {
        let day = et_date(t);
        if let Some((date, _, row)) = reports
            .iter()
            .rev()
            .find(|(date, available, _)| *available <= t + 60 && (day - *date).num_days() <= 14)
        {
            let vals = [
                row.value as f32,
                row.change.unwrap_or_default() as f32,
                (day - *date).num_days() as f32,
            ];
            features.extend((0..3).map(|i| (vals[i] - p.cftc_mean[i]) / p.cftc_sd[i]));
            features.push(0.);
        } else {
            features.extend([0., 0., 0., 1.]);
            missing += 1;
        }
    }
    Ok((features, missing))
}

struct Batch {
    x: Vec<f32>,
    scale: Vec<f32>,
    sigma: Vec<f32>,
    regime: Vec<f32>,
    cftc: Vec<f32>,
    missing: usize,
    closes: Vec<f64>,
    at: i64,
}

fn prepare(input: &SignalStudyInput) -> R<Batch> {
    let n = input.tickers.len();
    if !(2..=4096).contains(&n) {
        return Err("NextGen needs 2–4096 distinct peers in one batch".into());
    }
    let sessions = history(input.as_of)?;
    let at = sessions[HISTORY - 1];
    let cal = calendar()?;
    let schema = tft::config()?;
    if schema.names() != FEATURES {
        return Err("Tempus v3.2 feature order changed".into());
    }
    let p = package()?;
    let (cftc, missing) = positioning(&input.cftc_043602, &sessions[HISTORY - ENCODER..], &p)?;
    let mut x = vec![0f32; n * (ENCODER + DECODER) * WIDTH];
    let mut scale = Vec::with_capacity(3 * n);
    let mut sigma = Vec::with_capacity(n);
    let mut closes = Vec::with_capacity(n);
    let mut peers = [(); 4].map(|_| Vec::with_capacity(n));
    let mut seen = BTreeSet::new();
    let mut weekdays = Vec::new();
    for h in 1..=DECODER {
        let day = cal
            .nth_trading_day_after(et_date(at), h)
            .ok_or("Missing decoder date")?;
        weekdays.push(day.date.weekday().num_days_from_monday() as f64);
    }
    for (item, chunk) in input
        .tickers
        .iter()
        .zip(x.chunks_exact_mut((ENCODER + DECODER) * WIDTH))
    {
        if !symbol(&item.ticker) || item.ticker.contains("..") || !seen.insert(&item.ticker) {
            return Err(format!("Invalid or duplicate ticker {}", item.ticker));
        }
        let mut bars: Vec<_> = item
            .bars
            .iter()
            .filter(|b| b.at >= sessions[0] && b.at <= input.as_of)
            .collect();
        bars.sort_by_key(|b| b.at);
        if bars.len() != HISTORY
            || bars
                .iter()
                .zip(&sessions)
                .any(|(b, &t)| b.at != t || !valid(b))
        {
            return Err(format!(
                "Expected 128 consecutive completed close-stamped sessions for {}",
                item.ticker
            ));
        }
        let raw = raw_encoder(item, &bars, &schema, None)?.rows;
        // Transform the unclipped z-scores. Decoder columns after weekday and
        // encoder sentiment columns remain zero, even if an event is supplied.
        for row in chunk.chunks_exact_mut(WIDTH) {
            row[0] = ENCODER as f32
        }
        for j in std::iter::once(1).chain(9..WIDTH) {
            let mean = raw.iter().map(|r| r[j]).sum::<f64>() / ENCODER as f64;
            let sd =
                (raw.iter().map(|r| (r[j] - mean).powi(2)).sum::<f64>() / ENCODER as f64).sqrt();
            let transform =
                |v: f64| (((v - mean) / if sd <= 1e-8 { 1. } else { sd }) as f32).asinh();
            for (i, r) in raw.iter().enumerate() {
                chunk[i * WIDTH + j] = transform(r[j]);
            }
            if j == 1 {
                for (i, &v) in weekdays.iter().enumerate() {
                    chunk[(ENCODER + i) * WIDTH + j] = transform(v);
                }
            }
        }
        let last = bars[HISTORY - 1];
        closes.push(last.close);
        let rv = (bars[HISTORY - 21..]
            .windows(2)
            .map(|w| (w[1].close.max(1e-4).ln() - w[0].close.max(1e-4).ln()).powi(2))
            .sum::<f64>()
            / 20.)
            .sqrt();
        sigma.push(rv.clamp(0.005, 0.25) as f32);
        let r = &raw[ENCODER - 1];
        let vals = [
            (rv + 1e-4).ln() as f32,
            (r[9] + 1e-4).ln() as f32,
            (last.close * last.volume + 1.).ln() as f32,
        ];
        scale.extend((0..3).map(|j| (vals[j] - p.static_mean[j]) / p.static_sd[j]));
        for (col, j) in peers.iter_mut().zip([9, 19, 25, 18]) {
            col.push(r[j] as f32)
        }
    }
    let mut regime = [0.; 4];
    for (i, col) in peers.iter_mut().enumerate() {
        col.sort_unstable_by(f32::total_cmp);
        let median = (col[(n - 1) / 2] + col[n / 2]) * 0.5;
        regime[i] = (median - p.regime_mean[i]) / p.regime_sd[i];
    }
    if x.iter()
        .chain(&scale)
        .chain(&sigma)
        .chain(&regime)
        .chain(&cftc)
        .any(|v| !v.is_finite())
    {
        return Err("Nonfinite Tempus v3.2 inputs".into());
    }
    Ok(Batch {
        x,
        scale,
        sigma,
        regime: regime.repeat(n),
        cftc: cftc.repeat(n),
        missing,
        closes,
        at,
    })
}

pub(super) fn predict(input: &SignalStudyInput, root: &Path) -> R<(Vec<Forecast>, usize)> {
    if !(1_767_225_600..=now()).contains(&input.as_of) {
        return Err(
            "NextGen requires a post-validation decision in 2026 or later, no later than now"
                .into(),
        );
    }
    infer(input, root)
}

fn infer(input: &SignalStudyInput, root: &Path) -> R<(Vec<Forecast>, usize)> {
    let b = prepare(input)?;
    let n = b.closes.len();
    let mut session = tft::session(&graph(root)?)?;
    let outputs = session
        .run(ort::inputs! {
            "x"=>Tensor::from_array(([n,ENCODER+DECODER,WIDTH],b.x)).map_err(err)?,
            "static"=>Tensor::from_array(([n,3],b.scale)).map_err(err)?,
            "sigma20"=>Tensor::from_array(([n,1],b.sigma)).map_err(err)?,
            "regime"=>Tensor::from_array(([n,4],b.regime)).map_err(err)?,
            "cftc"=>Tensor::from_array(([n,ENCODER,4],b.cftc)).map_err(err)?
        })
        .map_err(err)?;
    let (shape, values) = outputs
        .get("log_return")
        .ok_or("Missing NextGen output")?
        .try_extract_tensor::<f32>()
        .map_err(err)?;
    if **shape != [n as i64, DECODER as i64, OUTPUTS as i64] {
        return Err("Wrong NextGen output shape".into());
    }
    let rows = input
        .tickers
        .iter()
        .zip(b.closes)
        .zip(values.chunks_exact(DECODER * OUTPUTS))
        .map(|((item, c), q)| decode(&item.ticker, b.at, c, q))
        .collect::<R<Vec<_>>>()?;
    Ok((rows, b.missing))
}

fn fixture() -> SignalStudyInput {
    let mut s = SignalStudyInput::sample(1_797_022_860);
    s.tickers.truncate(2);
    for (j, item) in s.tickers.iter_mut().enumerate() {
        for (i, b) in item.bars.iter_mut().enumerate() {
            let c = 90. + 10. * j as f64 + i as f64 * 0.125 + (i % (7 + j)) as f64 * 0.25;
            *b = OhlcvBar {
                at: b.at,
                open: c,
                high: c + 2.,
                low: c - 1.,
                close: c,
                volume: 10000. + i as f64 * 11. + j as f64 * 500.,
                amount: None,
            };
        }
    }
    s
}

pub(super) fn check(root: &Path) -> R<()> {
    let (rows, _) = infer(&fixture(), root)?;
    let expected = [
        [
            -0.039358336,
            -0.019378388,
            -0.009450909,
            -0.0007855395,
            0.008865304,
            0.018767932,
            0.037143972,
        ],
        [
            -0.02971881,
            -0.014800284,
            -0.007504224,
            -0.00069537445,
            0.007177641,
            0.0145768,
            0.028466722,
        ],
    ];
    for (row, q) in rows.iter().zip(expected) {
        if row.log_return_by_horizon[2]
            .iter()
            .zip(q)
            .any(|(x, y)| (x - y).abs() > 1e-5)
        {
            return Err("Tempus v3.2 numeric self-check failed".into());
        }
    }
    Ok(())
}

pub(super) fn run(args: &[String]) -> R<()> {
    match (args[0].as_str(), args.len()) {
        ("--tft-v32-check", 2) => {
            check(Path::new(&args[1]))?;
            println!(
                "Tempus v3.2 NextGen passed synthetic CPU inference ({}).",
                package()?.sha256
            );
        }
        ("--tft-v32-run", 4) => {
            if fs::metadata(&args[2]).map_err(err)?.len() > 128_000_000 {
                return Err("Input over 128 MB".into());
            }
            let data = fs::read(&args[2]).map_err(err)?;
            let input: SignalStudyInput = serde_json::from_slice(&data).map_err(err)?;
            let (rows, missing) = predict(&input, Path::new(&args[1]))?;
            let output = json!({"model":NAME,"sha256":package()?.sha256,"input_hash":digest(&data),"as_of":input.as_of,"cftc_missing_sessions":missing,"reference":"last_close","quantiles":[0.02,0.1,0.25,0.5,0.75,0.9,0.98],"rows":rows});
            serde_json::to_writer(fs::File::create_new(&args[3]).map_err(err)?, &output)
                .map_err(err)?;
        }
        _ => {
            return Err(
                "Use --tft-v32-check MODEL_DIR or --tft-v32-run MODEL_DIR INPUT.json OUTPUT.json"
                    .into(),
            )
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signals::{SignalGenConfig, Tempus};

    #[test]
    fn default_package_and_encoder_contract() {
        assert_eq!(SignalGenConfig::default().tempus, Tempus::NextGen);
        let bytes = graph(Path::new("Models/Tempus_tft")).unwrap();
        assert_eq!(
            digest(&bytes),
            "a6e7066470eafded954906b0b6e16ac98be6dfab6e9631b7ddf1afcae510626f"
        );
        let s = fixture();
        let b = prepare(&s).unwrap();
        assert_eq!(b.at, 1797022800);
        assert_eq!(b.missing, 30);
        assert!(b.cftc.chunks_exact(4).all(|v| v == [0., 0., 0., 1.]));
        assert_eq!(b.regime[..4], b.regime[4..]);
        for (i, row) in b.x.chunks_exact(WIDTH).enumerate() {
            assert_eq!(row[0], 30.);
            assert!(row[2..9].iter().all(|v| *v == 0.));
            if i % 33 >= 30 {
                assert!(row[2..].iter().all(|v| *v == 0.));
            }
        }
    }

    #[test]
    fn requires_complete_unambiguous_peers_and_ignores_future_data() {
        let s = fixture();
        let mut t = s.clone();
        t.tickers.pop();
        assert!(prepare(&t).is_err());
        let mut t = s.clone();
        t.tickers[1].ticker = t.tickers[0].ticker.clone();
        assert!(prepare(&t).is_err());
        for mode in 0..4 {
            let mut t = s.clone();
            let bars = &mut t.tickers[0].bars;
            match mode {
                0 => {
                    bars.remove(5);
                }
                1 => bars.push(bars[0].clone()),
                2 => bars[7].at -= 1,
                _ => bars[8].volume = 0.,
            }
            assert!(prepare(&t).is_err());
        }
        let mut t = s.clone();
        let mut future = t.tickers[0].bars[127].clone();
        future.at += 86400;
        t.tickers[0].bars.push(future);
        assert_eq!(prepare(&t).unwrap().x, prepare(&s).unwrap().x);
    }

    #[test]
    fn provider_uses_only_completed_sessions_including_early_close() {
        let friday = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        let close = utc_from_et(friday, 13 * 3600);
        assert_eq!(
            et_date(*history(close + 59).unwrap().last().unwrap()).to_string(),
            "2026-11-25"
        );
        let times = history(close + 60).unwrap();
        assert_eq!(times[127], close);
        let mut bars = fixture().tickers.remove(0).bars;
        for (b, &t) in bars.iter_mut().zip(&times) {
            b.at = utc_from_et(et_date(t), 0);
        }
        let mut later = bars[127].clone();
        later.at += 3 * 86400;
        bars.push(later);
        provider_sessions(&mut bars, &times);
        assert_eq!(bars.len(), 128);
        assert_eq!(bars[127].at, close);
        bars.push(bars[0].clone());
        provider_sessions(&mut bars, &times);
        assert!(bars.is_empty());
    }

    #[test]
    fn cftc_respects_release_floor_receipt_corrections_and_expiry() {
        let t = |d| utc_from_et(NaiveDate::from_ymd_opt(2026, 12, d).unwrap(), 16 * 3600);
        let first = Positioning {
            date: "2026-12-01".into(),
            known_at: t(4),
            value: -0.3,
            change: Some(0.01),
        };
        let correction = Positioning {
            known_at: t(8) + 61,
            value: -0.2,
            ..first.clone()
        };
        let p = package().unwrap();
        let (x, m) =
            positioning(&[correction, first], &[t(4), t(7), t(8), t(9), t(16)], &p).unwrap();
        assert_eq!(m, 2);
        assert_eq!(x[3], 1.);
        assert_eq!(x[4], (-0.3 - p.cftc_mean[0]) / p.cftc_sd[0]);
        assert_eq!(x[8], x[4]);
        assert_eq!(x[12], (-0.2 - p.cftc_mean[0]) / p.cftc_sd[0]);
        assert_eq!(x[19], 1.);
    }

    #[test]
    #[ignore = "Requires ONNX Runtime"]
    fn v32_real_graph_preserves_peer_mapping() {
        let root = Path::new("Models/Tempus_tft");
        check(root).unwrap();
        let mut s = fixture();
        let (a, _) = infer(&s, root).unwrap();
        s.tickers.reverse();
        let (b, _) = infer(&s, root).unwrap();
        let result =
            super::super::generate_signals(&s, Some(root), &SignalGenConfig::default()).unwrap();
        assert_eq!(result.models_used, [NAME]);
        assert_eq!(result.details[0].tft_r_hat_h, Some(b[0].log_return_h3));
        assert_eq!(result.details[0].tft_sigma_h, Some(b[0].sigma_h3));
        assert!(result.model_warnings.iter().any(|w| w.contains("30/30")));
        for (left, right) in a.iter().zip(b.iter().rev()) {
            assert!((left.log_return_h3 - right.log_return_h3).abs() < 1e-6);
            assert!((left.sigma_h3 - right.sigma_h3).abs() < 1e-6);
        }
    }
}
