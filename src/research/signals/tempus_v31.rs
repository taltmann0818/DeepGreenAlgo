//! Tempus v3.1 is a price-only, last-close log-return model. Keep its
//! preprocessing and output units separate from the seven-input v3 graph.
use super::{build_tft_features, SignalStudyInput, TickerHistoryInput};
use crate::{
    calendar::{et_date, SessionCalendar, TradingSession},
    engine::{symbol, R},
    kronos::OhlcvBar,
    now,
    ops::digest,
    store::err,
    tft::{self, DECODER, ENCODER, MAX_BATCH, OUTPUTS, WIDTH},
};
use chrono::NaiveDate;
use ort::value::Tensor;
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path};

const MODEL: &str = "v3.1/tempus_v3_1_t2_17.onnx";
const SHA256: &str = "a88415c0ad9ac91dd01a17c43dd13be118df87876292c231f05ee7dd23ab6e77";
const HISTORY: usize = 128;
pub(super) const FEATURES: [&str; WIDTH] = [
    "encoder_length",
    "day_of_week",
    "sent_count_T0",
    "sent_mean_T0",
    "sent_vol_T0",
    "sent_sum_3d",
    "buzz_score_T0",
    "pos_ratio_T0",
    "neg_ratio_T0",
    "atr_5",
    "log_ret_1",
    "log_ret_2",
    "log_ret_3",
    "sma_5_close",
    "ema_fast5_slow10",
    "rsi_3",
    "rsi_7",
    "macd_fast5_slow13",
    "bb_width_10",
    "real_vol_5",
    "obv",
    "mfi_5",
    "dollar_vol_z",
    "stoch_k_5",
    "stoch_d_5",
    "adx_7",
    "williams_r_7",
];

#[derive(Serialize)]
pub(super) struct Forecast {
    ticker: String,
    last_input_at: i64,
    last_close: f64,
    pub(super) log_return_by_horizon: [[f32; OUTPUTS]; DECODER],
    pub(super) log_return_h3: f64,
    pub(super) sigma_h3: f64,
}

fn graph(root: &Path) -> R<Vec<u8>> {
    let path = root.join(MODEL);
    if fs::metadata(&path).map_err(err)?.len() != 286_758 {
        return Err("Wrong Tempus v3.1 graph size".into());
    }
    let bytes = fs::read(path).map_err(err)?;
    if digest(&bytes) != SHA256 {
        return Err("Wrong Tempus v3.1 graph digest".into());
    }
    Ok(bytes)
}

pub(super) fn calendar() -> R<SessionCalendar> {
    // Exceptional exchange closures in the checkpoint's history and since.
    let closed = ["2018-12-05", "2025-01-09"].map(|date| TradingSession {
        date: date.into(),
        closed: true,
        open_utc: None,
        close_utc: None,
        early_close: false,
    });
    SessionCalendar::from_sessions(&closed, false)
}

fn prepare(input: &SignalStudyInput) -> R<(Vec<f32>, Vec<f64>)> {
    let n = input.tickers.len();
    // Selection consumed the final validation label on Oct 17, 2018 at 16:01 ET.
    if !(1..=MAX_BATCH).contains(&n) || !(1_539_806_461..=now()).contains(&input.as_of) {
        return Err("Invalid Tempus v3.1 batch size or decision time".into());
    }
    let cal = calendar()?;
    let schema = tft::config()?;
    if schema.names() != FEATURES {
        return Err("Tempus v3.1 feature order changed".into());
    }
    let mut seen = BTreeSet::new();
    let mut x = Vec::with_capacity(n * (ENCODER + DECODER) * WIDTH);
    let mut closes = Vec::with_capacity(n);
    for item in &input.tickers {
        if !symbol(&item.ticker) || !seen.insert(&item.ticker) {
            return Err(format!("Invalid or duplicate ticker {}", item.ticker));
        }
        let mut bars: Vec<_> = item.bars.iter().filter(|b| b.at <= input.as_of).collect();
        bars.sort_by_key(|b| b.at);
        if bars.len() < HISTORY
            || (bars.len() > HISTORY
                && bars[bars.len() - HISTORY - 1].at == bars[bars.len() - HISTORY].at)
        {
            return Err(format!("Need 128 distinct sessions for {}", item.ticker));
        }
        let bars = &bars[bars.len() - HISTORY..];
        let mut previous = None;
        for b in bars {
            if b.at < 946_684_800
                || b.high < b.open.max(b.close)
                || b.low > b.open.min(b.close)
                || ![b.open, b.high, b.low, b.close, b.volume]
                    .iter()
                    .all(|v| v.is_finite() && *v > 0.)
            {
                return Err(format!("Invalid daily bar for {}", item.ticker));
            }
            let day = et_date(b.at);
            let session = match previous {
                None => cal.session(day),
                Some(date) => cal.nth_trading_day_after(date, 1),
            };
            if session.is_none_or(|s| s.close_utc != b.at) {
                return Err(format!(
                    "Missing, duplicate or off-close bar for {}",
                    item.ticker
                ));
            }
            previous = Some(day);
        }
        let last = bars[HISTORY - 1];
        if last.at + 60 != input.as_of {
            return Err(format!("Expected close + 60s for {}", item.ticker));
        }
        // Use no event, no external scaler and exactly 128 sessions for EMA and OBV.
        let p = build_tft_features(item, bars, &schema, &Default::default(), None, &cal)?;
        x.extend(p.enc_cont.iter().chain(&p.dec_cont).flatten().copied());
        closes.push(last.close);
    }
    Ok((x, closes))
}

pub(super) fn decode(ticker: &str, at: i64, last_close: f64, values: &[f32]) -> R<Forecast> {
    if values.len() != DECODER * OUTPUTS {
        return Err("Wrong Tempus quantile count".into());
    }
    let mut q = [[0.; OUTPUTS]; DECODER];
    for (row, h) in q.iter_mut().zip(values.chunks_exact(OUTPUTS)) {
        if h.iter().any(|v| !v.is_finite()) || h.windows(2).any(|p| p[0] > p[1]) {
            return Err(format!(
                "Nonfinite or crossed Tempus quantiles for {ticker}"
            ));
        }
        row.copy_from_slice(h);
    }
    let h3 = q[DECODER - 1].map(f64::from);
    const Z98: f64 = 2.053_748_910_631_822_5;
    Ok(Forecast {
        ticker: ticker.into(),
        last_input_at: at,
        last_close,
        log_return_by_horizon: q,
        log_return_h3: h3[3],
        sigma_h3: ((h3[6] - h3[0]) / (2. * Z98)).max(1e-4),
    })
}

pub(super) fn predict(input: &SignalStudyInput, root: &Path) -> R<Vec<Forecast>> {
    let (x, closes) = prepare(input)?;
    let n = closes.len();
    let mut session = tft::session(&graph(root)?)?;
    let tensor = Tensor::from_array(([n, ENCODER + DECODER, WIDTH], x)).map_err(err)?;
    let outputs = session.run(ort::inputs! {"x"=>tensor}).map_err(err)?;
    let (shape, values) = outputs
        .get("log_return")
        .ok_or("Missing Tempus v3.1 output")?
        .try_extract_tensor::<f32>()
        .map_err(err)?;
    if **shape != [n as i64, DECODER as i64, OUTPUTS as i64] {
        return Err(format!("Unexpected Tempus v3.1 output shape {shape:?}"));
    }
    input
        .tickers
        .iter()
        .zip(closes)
        .zip(values.chunks_exact(DECODER * OUTPUTS))
        .map(|((item, close), v)| decode(&item.ticker, input.as_of - 60, close, v))
        .collect()
}

fn fixture() -> R<SignalStudyInput> {
    let cal = calendar()?;
    let start = NaiveDate::from_ymd_opt(2018, 6, 1).unwrap();
    let mut bars = Vec::new();
    let mut session = cal.session(start).ok_or("Missing fixture date")?;
    for i in 0..HISTORY {
        let close = 90. + i as f64 * 0.125 + (i % 7) as f64 * 0.25;
        bars.push(OhlcvBar {
            at: session.close_utc,
            open: close,
            high: close + 2.,
            low: close - 1.,
            close,
            volume: 10000. + i as f64 * 11.,
            amount: None,
        });
        session = cal
            .nth_trading_day_after(session.date, 1)
            .ok_or("Missing fixture session")?;
    }
    Ok(SignalStudyInput {
        as_of: 1_543_611_660,
        risk_free_rate: None,
        vix_close: None,
        benchmark_bars: vec![],
        cftc_043602: vec![],
        tickers: vec![TickerHistoryInput {
            ticker: "FICTA".into(),
            sector: "Unknown".into(),
            market_cap: None,
            shares_outstanding: None,
            bars,
            event: None,
            options: vec![],
        }],
    })
}

pub(super) fn run(args: &[String]) -> R<()> {
    match (args[0].as_str(), args.len()) {
        ("--tft-v31-check", 2) => {
            let rows = predict(&fixture()?, Path::new(&args[1]))?;
            // Independent Python preprocessing + ONNX Runtime reference, including Dec 5 closure.
            let expected = [
                -0.05631913,
                -0.03017061,
                -0.01199547,
                0.00195819,
                0.01397278,
                0.03155892,
                0.05568275,
            ];
            if rows[0].log_return_by_horizon[2]
                .iter()
                .zip(expected)
                .any(|(x, y)| (x - y).abs() > 1e-5)
            {
                return Err("Tempus v3.1 numeric self-check failed".into());
            }
            println!("Tempus v3.1 T2-17 passed synthetic CPU inference ({SHA256}).");
        }
        ("--tft-v31-run", 4) => {
            if fs::metadata(&args[2]).map_err(err)?.len() > 32_000_000 {
                return Err("Input over 32 MB".into());
            }
            let data = fs::read(&args[2]).map_err(err)?;
            let input: SignalStudyInput = serde_json::from_slice(&data).map_err(err)?;
            let rows = predict(&input, Path::new(&args[1]))?;
            let output = json!({"model":MODEL, "sha256":SHA256, "input_hash":digest(&data),
                "as_of":input.as_of, "reference":"last_close", "quantiles":[0.02,0.1,0.25,0.5,0.75,0.9,0.98],
                "rows":rows});
            serde_json::to_writer(fs::File::create_new(&args[3]).map_err(err)?, &output)
                .map_err(err)?;
        }
        _ => {
            return Err(
                "Use --tft-v31-check MODEL_DIR or --tft-v31-run MODEL_DIR INPUT.json OUTPUT.json"
                    .into(),
            )
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_matches_manifest_and_v3_is_distinct() {
        let root = Path::new("Models/Tempus_tft");
        let m: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("v3.1/manifest.json")).unwrap()).unwrap();
        assert_eq!(m["sha256"], SHA256);
        assert_eq!(m["bytes"], graph(root).unwrap().len());
        assert_eq!(m["features"], json!(FEATURES));
        assert_eq!(
            m["model"],
            Path::new(MODEL).file_name().unwrap().to_str().unwrap()
        );
        assert_ne!(SHA256, tft::SHA256);
        assert!(tft::model_bytes(&root.join("v3.1")).is_err());
        assert_ne!(
            super::super::SignalGenConfig::default().tempus,
            super::super::Tempus::T217
        );
    }

    #[test]
    fn only_the_causal_window_and_calendar_enter_the_graph() {
        let mut input = fixture().unwrap();
        let (x, closes) = prepare(&input).unwrap();
        assert_eq!(closes, [106.125]);
        for (t, row) in x.chunks_exact(WIDTH).enumerate() {
            assert_eq!(row[0], 30.);
            assert!(row[2..9].iter().all(|v| *v == 0.));
            if t >= ENCODER {
                assert!(row[2..].iter().all(|v| *v == 0.));
                assert!((row[1] - [-1.4035046, -0.7132565, 0.6672399][t - ENCODER]).abs() < 1e-6);
            }
        }
        let item = &mut input.tickers[0];
        item.event = Some(
            serde_json::from_value(
                json!({"event_at":input.as_of-86400,"sentiment":0.7,"evidence":"fixture"}),
            )
            .unwrap(),
        );
        let mut extra = item.bars[0].clone();
        extra.close = 500.;
        extra.at = input.as_of + 1;
        item.bars.push(extra.clone());
        extra.at = item.bars[0].at - 86400;
        item.bars.push(extra);
        item.bars.reverse();
        assert_eq!(prepare(&input).unwrap(), (x, closes));
    }

    #[test]
    fn rejects_bad_timing_and_bad_history() {
        for case in 0..8 {
            let mut input = fixture().unwrap();
            let bars = &mut input.tickers[0].bars;
            match case {
                0 => input.as_of += 1,
                1 => bars[5].at = bars[4].at,
                2 => bars[72].volume = 0.,
                3 => {
                    bars.remove(3);
                }
                4 => bars[7].at += 86400,
                5 => input.tickers.push(input.tickers[0].clone()),
                6 => bars[90].close = f64::NAN,
                _ => bars[4].high = bars[4].low,
            }
            assert!(prepare(&input).is_err(), "case {case}");
        }
    }

    #[test]
    fn median_is_already_a_log_return_and_crossings_fail_closed() {
        let mut values = [-0.04, -0.03, -0.02, -0.01, 0., 0.01, 0.02].repeat(DECODER);
        let pred = decode("FICTA", 1, 200., &values).unwrap();
        assert!((pred.log_return_h3 + 0.01).abs() < 1e-8);
        assert!((pred.sigma_h3 - 0.06 / 4.107497821263645).abs() < 1e-8);
        values.swap(0, 1);
        assert!(decode("FICTA", 1, 200., &values).is_err());
        values[0] = f32::NAN;
        assert!(decode("FICTA", 1, 200., &values).is_err());
    }

    #[test]
    #[ignore = "Requires ONNX Runtime"]
    fn v31_real_graph() {
        run(&["--tft-v31-check".into(), "Models/Tempus_tft".into()]).unwrap();
        let mut input = fixture().unwrap();
        let mut item = input.tickers[0].clone();
        item.ticker = "FICTB".into();
        input.tickers.push(item);
        let rows = predict(&input, Path::new("Models/Tempus_tft")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].ticker, "FICTB");
        assert!((rows[1].log_return_h3 - 0.00195819).abs() < 1e-5);

        // Use the TFT-only directory to isolate the file-based ensemble adapter.
        let cfg = super::super::SignalGenConfig {
            tempus: super::super::Tempus::T217,
            ..Default::default()
        };
        let output =
            super::super::generate_signals(&input, Some(Path::new("Models/Tempus_tft")), &cfg)
                .unwrap();
        assert_eq!(output.models_used, ["tempus-v3.1-t2-17"]);
        assert_eq!(output.details[0].tft_r_hat_h, Some(rows[0].log_return_h3));
        assert_eq!(output.details[0].tft_sigma_h, Some(rows[0].sigma_h3));
    }
}
