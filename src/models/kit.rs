//! US daily KiT (EMA velocity field, FP8 weights, FP32 CPU execution).
use crate::{
    bars::OhlcvBar,
    calendar::{et_date, SessionCalendar},
    engine::R,
    ops::digest,
    store::err,
    tft,
};
use chrono::{Datelike, NaiveDate};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::{f64::consts::TAU, fs, path::Path};

pub const MODEL: &str = "KiT_step_market_284M_fp8.onnx";
pub const NAME: &str = "kit-284m-fp8-us-d1-v1";
pub const SHA256: &str = "9fa8f34d9245417e95674922ffe23b5a0a95d467d742641d0b6f0015c6c19fa8";
const HISTORY: usize = 128;
const CTX: usize = 64;
const H: usize = 3;
const L: usize = CTX + H;
const PATHS: usize = 4;
const STEPS: usize = 4;
const WIDTH: usize = 5;
// Frozen US daily MAD scales (through 2025-12-10), gap/body/upper/lower/volume.
const SCALES: [f64; WIDTH] = [
    0.00534171792643108,
    0.011349984178895113,
    0.004133218746495802,
    0.00400518213079497,
    0.2708823511881841,
];

// The CPU provider expands FP8 weights to FP32. Bound peak memory when
// independent desktop, scheduler or test requests overlap in one process.
pub struct Model {
    session: Session,
    _permit: std::sync::MutexGuard<'static, ()>,
}

pub fn load(root: &Path) -> R<Model> {
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let permit = ACTIVE.lock().map_err(|_| "KiT session lock poisoned")?;

    let path = root.join(MODEL);
    if fs::metadata(&path)
        .map_err(|e| format!("KiT {}: {e}", path.display()))?
        .len()
        != 292_189_890
    {
        return Err("Wrong KiT FP8 graph size".into());
    }
    let bytes = fs::read(path).map_err(err)?;
    if digest(&bytes) != SHA256 {
        return Err("Wrong KiT FP8 graph digest".into());
    }
    Ok(Model {
        session: tft::session(&bytes)?,
        _permit: permit,
    })
}

pub struct Window {
    origin: i64,
    clock: Vec<f32>,
    dow: Vec<i64>,
    month: Vec<i64>,
    yday: Vec<f32>,
}

fn harmonics(out: &mut Vec<f32>, phase: f64, n: usize) {
    for k in 1..=n {
        let (s, c) = (phase * k as f64).sin_cos();
        out.extend([s as f32, c as f32]);
    }
}

impl Window {
    pub fn new(times: &[i64], cal: &SessionCalendar) -> R<Self> {
        if times.len() != HISTORY {
            return Err("KiT needs 128 completed sessions".into());
        }
        let origin = times[HISTORY - 1];
        let day = et_date(origin);
        if day <= NaiveDate::from_ymd_opt(2025, 12, 31).unwrap() {
            return Err(
                "KiT forecast must follow the checkpoint training cutoff of 2025-12-31".into(),
            );
        }
        let mut dates: Vec<_> = times[HISTORY - CTX..]
            .iter()
            .copied()
            .map(et_date)
            .collect();
        for h in 1..=H {
            dates.push(
                cal.nth_trading_day_after(day, h)
                    .ok_or("Missing KiT future session")?
                    .date,
            );
        }
        let mut w = Self {
            origin,
            clock: vec![],
            dow: vec![],
            month: vec![],
            yday: vec![],
        };
        for d in dates {
            // KiT represents a daily US token at 16:00 even on short sessions.
            harmonics(&mut w.clock, TAU * 960. / 1440., 8);
            w.dow.push(d.weekday().num_days_from_monday() as i64);
            w.month.push(d.month0() as i64);
            harmonics(
                &mut w.yday,
                TAU * f64::from(d.ordinal0()) / if d.leap_year() { 366. } else { 365. },
                4,
            );
        }
        Ok(w)
    }

    pub fn predict(&self, model: &mut Model, symbol: &str, bars: &[OhlcvBar]) -> R<(f64, f64)> {
        let session = &mut model.session;
        let ctx = context(bars)?;
        let mut paths = noise(symbol, self.origin);
        for step in 0..STEPS {
            let mut z = Vec::with_capacity(PATHS * L * WIDTH);
            for path in paths.chunks_exact(H * WIDTH) {
                z.extend_from_slice(&ctx);
                z.extend_from_slice(path);
            }
            // A full, consecutive window includes a warm-up predecessor. No gap,
            // padding or future event tags. Unknown instrument and sector IDs.
            let outputs=session.run(ort::inputs! {
                "z"=>Tensor::from_array(([PATHS,L,WIDTH],z)).map_err(err)?,
                "t"=>Tensor::from_array(([PATHS],vec![1.-step as f32/STEPS as f32;PATHS])).map_err(err)?,
                "clock"=>Tensor::from_array(([PATHS,L,16],self.clock.repeat(PATHS))).map_err(err)?,
                "sess"=>Tensor::from_array(([PATHS,L,2],vec![0.5f32;PATHS*L*2])).map_err(err)?,
                "dow"=>Tensor::from_array(([PATHS,L],self.dow.repeat(PATHS))).map_err(err)?,
                "event"=>Tensor::from_array(([PATHS,L],vec![0i64;PATHS*L])).map_err(err)?,
                "month"=>Tensor::from_array(([PATHS,L],self.month.repeat(PATHS))).map_err(err)?,
                "yday"=>Tensor::from_array(([PATHS,L,8],self.yday.repeat(PATHS))).map_err(err)?,
                "market"=>Tensor::from_array(([PATHS],vec![3i64;PATHS])).map_err(err)?,
                "sector"=>Tensor::from_array(([PATHS],vec![0i64;PATHS])).map_err(err)?,
                "inst"=>Tensor::from_array(([PATHS],vec![0i64;PATHS])).map_err(err)?,
                "scale"=>Tensor::from_array(([PATHS],vec![7i64;PATHS])).map_err(err)?
            }).map_err(err)?;
            let (shape, v) = outputs
                .get("velocity")
                .ok_or("Missing KiT velocity")?
                .try_extract_tensor::<f32>()
                .map_err(err)?;
            if **shape != [PATHS as i64, H as i64, WIDTH as i64] || v.iter().any(|x| !x.is_finite())
            {
                return Err("Invalid KiT velocity".into());
            }
            for (x, dx) in paths.iter_mut().zip(v) {
                *x -= dx / STEPS as f32;
            }
        }
        decode(&paths)
    }
}

fn context(bars: &[OhlcvBar]) -> R<Vec<f32>> {
    if bars.len() != HISTORY {
        return Err("Wrong KiT history length".into());
    }
    let mut ema = bars[0].volume;
    let alpha = 1. - 2f64.powf(-1. / 5.);
    let mut ctx = Vec::with_capacity(CTX * WIDTH);
    for (i, b) in bars.iter().enumerate() {
        if i >= HISTORY - CTX {
            let raw = [
                b.open / bars[i - 1].close,
                b.close / b.open,
                b.high / b.open.max(b.close),
                b.open.min(b.close) / b.low,
                (b.volume + 1.) / (ema + 1.),
            ];
            for (ratio, scale) in raw.into_iter().zip(SCALES) {
                if !ratio.is_finite() || ratio <= 0. {
                    return Err("Invalid KiT OHLCV ratio".into());
                }
                ctx.push((6. * (ratio.ln() / scale / 6.).tanh()) as f32);
            }
        }
        ema = (1. - alpha) * ema + alpha * b.volume;
    }
    Ok(ctx)
}

// Counter-based Box-Muller pairs keep draws independent of peer order and batch size.
fn noise(symbol: &str, origin: i64) -> Vec<f32> {
    let half = PATHS * H * WIDTH / 2;
    let mut z = Vec::with_capacity(2 * half);
    for i in 0..half / 2 {
        let h = Sha256::digest(format!("kit-v1/29/{symbol}/{origin}/{i}"));
        let unit = |p: usize| {
            (f64::from(u32::from_le_bytes(h[p..p + 4].try_into().unwrap())) + 0.5) / 4294967296.
        };
        let r = (-2. * unit(0).ln()).sqrt();
        let (s, c) = (TAU * unit(4)).sin_cos();
        z.extend([(r * c) as f32, (r * s) as f32]);
    }
    for i in 0..half {
        z.push(-z[i]);
    }
    z
}

fn decode(paths: &[f32]) -> R<(f64, f64)> {
    if paths.len() != PATHS * H * WIDTH || paths.iter().any(|x| !x.is_finite()) {
        return Err("Invalid KiT paths".into());
    }
    let mut returns = [0f64; PATHS];
    for (r, path) in returns.iter_mut().zip(paths.chunks_exact(H * WIDTH)) {
        for bar in path.chunks_exact(WIDTH) {
            // Close-to-close log return is the sum of inverse-scaled gap and body.
            for j in 0..2 {
                *r += 6. * SCALES[j] * (f64::from(bar[j]) / 6.).clamp(-0.999999, 0.999999).atanh();
            }
        }
    }
    returns.sort_by(f64::total_cmp);
    let median = ((returns[1].exp() + returns[2].exp()) / 2.).ln();
    // Linear empirical 2nd and 98th percentiles of four log returns, as for TFT.
    let lo = 0.94 * returns[0] + 0.06 * returns[1];
    let hi = 0.06 * returns[2] + 0.94 * returns[3];
    Ok((median, ((hi - lo) / 4.107497821263645).max(1e-4)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_are_paired_and_reproducible() {
        let z = noise("AAPL", 123);
        assert_eq!(z, noise("AAPL", 123));
        assert_ne!(z, noise("AAPL", 124));
        assert_ne!(z, noise("MSFT", 123));
        let (a, b) = z.split_at(z.len() / 2);
        assert!(a.iter().zip(b).all(|(x, y)| *x == -*y));
    }
    #[test]
    fn decode_accumulates_only_gap_and_body() {
        let mut z = vec![5.; PATHS * H * WIDTH];
        for b in z.chunks_exact_mut(WIDTH) {
            b[0] = 1.;
            b[1] = -1.;
        }
        let (r, s) = decode(&z).unwrap();
        assert!((r - 18. * (SCALES[0] - SCALES[1]) * (1f64 / 6.).atanh()).abs() < 1e-12);
        assert_eq!(s, 1e-4);
        z[0] = f32::NAN;
        assert!(decode(&z).is_err());
    }
}
