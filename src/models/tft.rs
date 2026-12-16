//! Hand-off for a single dated cross-section of prepared TFT tensors.
//! No fit, de-normalization, broker calls, signal admission or live features.
use crate::{
    engine::{symbol, R},
    now,
    ops::digest,
    store::err,
};
use ort::{session::Session, value::Tensor};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const CONFIG: &str = include_str!("../../Models/Tempus_tft/onnx_bundle/config.yaml");
pub const MODEL: &str = "tft_20250628_122613_6d872b_fp8.onnx";
pub const SHA256: &str = "288a4a15d7bdafbca75f724331db0a82ca4ba6d8111996d9add0902e16ca56c0";
pub const ENCODER: usize = 30;
pub const DECODER: usize = 3;
pub const WIDTH: usize = 27;
pub const OUTPUTS: usize = 7;
pub const MAX_BATCH: usize = 256;

#[derive(Clone)]
pub struct Schema {
    names: Vec<String>,
    sectors: BTreeMap<String, i64>,
}

impl Schema {
    pub fn names(&self) -> &[String] {
        &self.names
    }
    pub fn sectors(&self) -> &BTreeMap<String, i64> {
        &self.sectors
    }
}

pub fn config() -> R<Schema> {
    // The inference subset is serialized as JSON, a subset of YAML 1.2, so
    // the legacy PyYAML reader and the Rust binary share a single document.
    let c: Value = serde_json::from_str(CONFIG).map_err(err)?;
    let d = &c["dataset_parameters"]["value"];
    let sectors: BTreeMap<String, i64> =
        serde_json::from_value(c["embedding_labels"]["value"]["sic_sector"].clone())
            .map_err(err)?;
    let names: Vec<String> = serde_json::from_value(c["x_reals"]["value"].clone()).map_err(err)?;
    let mut layout = vec![String::from("encoder_length")];
    for key in ["time_varying_known_reals", "time_varying_unknown_reals"] {
        let part: Vec<String> = serde_json::from_value(d[key].clone()).map_err(err)?;
        layout.extend(part);
    }
    if c["onnx_model_name"]["value"] != MODEL
        || d["max_encoder_length"] != ENCODER
        || d["max_prediction_length"] != DECODER
        || d["min_prediction_length"] != DECODER
        || d["target"] != "Close"
        || d["group_ids"] != json!(["Ticker"])
        || c["output_size"]["value"] != OUTPUTS
        || c["batch_size"]["value"] != MAX_BATCH
        || !d["target_normalizer"]
            .as_str()
            .is_some_and(|v| v.contains("transformation='log'"))
        || c["x_categoricals"]["value"] != json!(["sic_sector"])
        || c["time_varying_reals_decoder"]["value"] != d["time_varying_known_reals"]
        || d["time_varying_known_reals"].as_array().map(Vec::len) != Some(12)
        || sectors.len() != 13
        || sectors.values().copied().collect::<BTreeSet<_>>() != (0..13).collect()
        || names != layout
        || names.len() != WIDTH
        || names.iter().collect::<BTreeSet<_>>().len() != WIDTH
        || names.iter().any(|n| d["scalers"][n] != "StandardScaler()")
    {
        return Err("TFT input contract differs from the expected export".into());
    }
    Ok(Schema { names, sectors })
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub as_of: i64,
    pub synthetic: bool,
    pub preprocessing_id: String,
    pub feature_names: Vec<String>,
    pub rows: Vec<Prepared>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Prepared {
    pub ticker: String,
    pub last_input_at: i64,
    pub sector: String,
    pub target_scale: [f32; 2],
    pub enc_cont: Vec<Vec<f32>>,
    pub dec_cont: Vec<Vec<f32>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TftPrediction {
    pub ticker: String,
    pub last_input_at: i64,
    pub raw_by_horizon: Vec<[f64; OUTPUTS]>,
    pub log_return_h3: f64,
    pub sigma_h3: f64,
    pub sigma_daily: f64,
}

impl Batch {
    fn fixture(schema: &Schema) -> Self {
        let as_of = 1_797_261_300;
        let rows = ["Financial", "Technology"]
            .into_iter()
            .enumerate()
            .map(|(i, sector)| Prepared {
                ticker: if i == 0 { "FICTA" } else { "FICTB" }.into(),
                last_input_at: as_of,
                sector: sector.into(),
                target_scale: [(10.0_f32 + i as f32).ln(), 0.05],
                enc_cont: vec![vec![0.; WIDTH]; ENCODER],
                dec_cont: vec![vec![0.; WIDTH]; DECODER],
            })
            .collect();
        Self {
            as_of,
            synthetic: true,
            preprocessing_id: "synthetic-zero-v1".into(),
            feature_names: schema.names.clone(),
            rows,
        }
    }
    pub fn validate(&self, schema: &Schema, cutoff: i64) -> R<()> {
        if self.feature_names != schema.names
            || self.preprocessing_id.trim().is_empty()
            || self.preprocessing_id.len() > 128
            || !(946684800..=cutoff).contains(&self.as_of)
            || !(1..=MAX_BATCH).contains(&self.rows.len())
        {
            return Err("Check feature order, batch size, time and preprocessing_id".into());
        }
        let mut seen = BTreeSet::new();
        for r in &self.rows {
            let valid = |x: &[Vec<f32>], n: usize| {
                x.len() == n
                    && x.iter()
                        .all(|v| v.len() == WIDTH && v.iter().all(|z| z.is_finite()))
            };
            if !symbol(&r.ticker)
                || !seen.insert(&r.ticker)
                || !(946684800..=self.as_of).contains(&r.last_input_at)
                || !schema.sectors.contains_key(&r.sector)
                || !r.target_scale.iter().all(|z| z.is_finite())
                || r.target_scale[1] <= 0.0
                || !valid(&r.enc_cont, ENCODER)
                || !valid(&r.dec_cont, DECODER)
            {
                return Err(format!("Invalid TFT row for {}. Check time, unique ticker, sector, scales and tensor dimensions.",r.ticker));
            }
        }
        Ok(())
    }
}
fn library() -> R<PathBuf> {
    #[cfg(test)]
    let library_path = std::env::var_os("DG_ORT_LIBRARY");
    #[cfg(not(test))]
    let library_path = crate::environment::get("DG_ORT_LIBRARY");
    let path = if let Some(v) = library_path {
        let p = PathBuf::from(v);
        if !p.is_absolute() {
            return Err("Use an absolute path for DG_ORT_LIBRARY".into());
        }
        p
    } else {
        let filename = if cfg!(windows) {
            "onnxruntime.dll"
        } else if cfg!(target_os = "macos") {
            "libonnxruntime.dylib"
        } else {
            "libonnxruntime.so"
        };
        let exe = std::env::current_exe().map_err(err)?;
        let beside = exe.with_file_name(filename);
        let frameworks = exe
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("Frameworks").join(filename));
        if beside.is_file() {
            beside
        } else if cfg!(not(test)) && frameworks.as_ref().is_some_and(|p| p.is_file()) {
            frameworks.unwrap()
        } else {
            #[cfg(not(test))]
            {
                let mut found = None;
                for ancestor in exe.ancestors().skip(1).take(5) {
                    for sub in ["ort-cache", "target/ort-cache"] {
                        let cand = ancestor.join(sub).join(filename);
                        if cand.is_file() {
                            found = Some(cand);
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                found.unwrap_or(beside)
            }
            #[cfg(test)]
            {
                beside
            }
        }
    };
    if !path.is_file() {
        return Err("Missing CPU ONNX Runtime. Put the trusted runtime beside DeepGreen or set DG_ORT_LIBRARY.".into());
    }
    Ok(path)
}

fn has_models(dir: &Path) -> bool {
    dir.join("Tempus_tft").is_dir()
        || dir.join(MODEL).is_file()
        || dir.join("chronos-bolt-small.safetensors").is_file()
        || dir.join("Kronos-small.safetensors").is_file()
}

pub fn resolve_models_dir(explicit: Option<&Path>) -> R<PathBuf> {
    if let Some(dir) = explicit {
        if dir.is_dir() {
            return Ok(dir.to_path_buf());
        }
        return Err(format!("Models directory {} does not exist", dir.display()));
    }
    #[cfg(test)]
    let env_dir = std::env::var_os("DG_MODELS_DIR").map(PathBuf::from);
    #[cfg(not(test))]
    let env_dir = crate::environment::get("DG_MODELS_DIR").map(PathBuf::from);
    if let Some(dir) = env_dir {
        if dir.is_dir() {
            return Ok(dir);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        for _ in 0..4 {
            if let Some(p) = cur {
                candidates.push(p.join("Resources").join("Models"));
                candidates.push(p.join("Models"));
                cur = p.parent();
            }
        }
    }
    candidates.push(PathBuf::from("Models"));
    candidates.push(PathBuf::from("../Models"));
    for cand in candidates {
        if cand.is_dir() && has_models(&cand) {
            return Ok(cand);
        }
    }
    Err("Could not locate Models directory (set DG_MODELS_DIR or keep Models/ beside DeepGreen)".into())
}

pub fn resolve_tft_dir(models_root: &Path) -> PathBuf {
    let sub = models_root.join("Tempus_tft");
    if sub.is_dir() {
        sub
    } else {
        models_root.to_path_buf()
    }
}

pub fn ort_available() -> bool {
    library().is_ok()
}

pub fn model_bytes(root: &Path) -> R<Vec<u8>> {
    let bundle = root.join("onnx_bundle");
    let graph = root.join(MODEL);
    let path = if graph.is_file() {
        graph
    } else {
        bundle.join(MODEL)
    };
    let meta = fs::metadata(&path)
        .map_err(|e| format!("TFT model directory must contain {MODEL}: {e}"))?;
    if meta.len() != 8_530_836 {
        return Err("Unexpected model size. Check the ONNX download.".into());
    }
    let bytes = fs::read(&path).map_err(err)?;
    if digest(&bytes) != SHA256 {
        return Err("Wrong TFT graph digest. Use the original export.".into());
    }
    Ok(bytes)
}

pub(crate) fn session(bytes: &[u8]) -> R<Session> {
    let lib = library()?;
    ort::init_from(&lib).map_err(err)?.commit();
    // On Linux/Windows, a dynamically loaded library can tear down its C++ globals
    // before ort's finalizer runs. On macOS, ort registers __cxa_atexit after dlopen
    // so ReleaseEnv runs before dylib destructors unless an extra Arc keeps it alive.
    #[cfg(not(target_os = "macos"))]
    {
        static PROCESS_ENV: std::sync::OnceLock<std::sync::Arc<ort::environment::Environment>> =
            std::sync::OnceLock::new();
        let _ = PROCESS_ENV.set(ort::environment::Environment::current().map_err(err)?);
    }
    Session::builder()
        .map_err(err)?
        .with_intra_threads(2)
        .map_err(err)?
        .commit_from_memory(bytes)
        .map_err(err)
}

pub fn score_predictions(b: &Batch, schema: &Schema, bytes: &[u8]) -> R<Vec<TftPrediction>> {
    let mut session = session(bytes)?;
    let n = b.rows.len();
    let mut enc = Vec::with_capacity(n * ENCODER * WIDTH);
    let mut dec = Vec::with_capacity(n * DECODER * WIDTH);
    let mut cats = Vec::with_capacity(n * ENCODER);
    let mut future = Vec::with_capacity(n * DECODER);
    let mut scale = Vec::with_capacity(n * 2);
    for row in &b.rows {
        let sector = schema.sectors[&row.sector];
        cats.extend(std::iter::repeat_n(sector, ENCODER));
        future.extend(std::iter::repeat_n(sector, DECODER));
        scale.extend_from_slice(&row.target_scale);
        enc.extend(row.enc_cont.iter().flatten().copied());
        dec.extend(row.dec_cont.iter().flatten().copied());
    }
    let outputs = session
        .run(ort::inputs! {
            "enc_cont"=>Tensor::from_array(([n,ENCODER,WIDTH],enc)).map_err(err)?,
            "enc_cat"=>Tensor::from_array(([n,ENCODER,1],cats)).map_err(err)?,
            "dec_cont"=>Tensor::from_array(([n,DECODER,WIDTH],dec)).map_err(err)?,
            "dec_cat"=>Tensor::from_array(([n,DECODER,1],future)).map_err(err)?,
            "enc_len"=>Tensor::from_array(([n],vec![ENCODER as i64;n])).map_err(err)?,
            "dec_len"=>Tensor::from_array(([n],vec![DECODER as i64;n])).map_err(err)?,
            "target_scale"=>Tensor::from_array(([n,2],scale)).map_err(err)?
        })
        .map_err(err)?;
    let (shape, values) = outputs
        .get("output")
        .ok_or("Missing TFT output")?
        .try_extract_tensor::<f32>()
        .map_err(err)?;
    if **shape != [n as i64, DECODER as i64, OUTPUTS as i64]
        || values.iter().any(|v| !v.is_finite())
    {
        return Err(format!("Unexpected or nonfinite TFT result at {shape:?}"));
    }
    const Z_98: f64 = 2.053_748_910_631_822_5;
    let mut out = Vec::with_capacity(n);
    for (row, v) in b.rows.iter().zip(values.chunks_exact(DECODER * OUTPUTS)) {
        let mut raw_by_horizon = Vec::with_capacity(DECODER);
        for h in v.chunks_exact(OUTPUTS) {
            let mut arr = [0.0_f64; OUTPUTS];
            for (dst, &src) in arr.iter_mut().zip(h.iter()) {
                *dst = src as f64;
            }
            raw_by_horizon.push(arr);
        }
        let h3 = raw_by_horizon[DECODER - 1];
        if h3[0] <= 0.0 || h3[3] <= 0.0 || h3[6] <= 0.0 || !(h3[0] <= h3[3] && h3[3] <= h3[6]) {
            return Err(format!(
                "Crossed or nonpositive TFT quantile band for {}",
                row.ticker
            ));
        }
        let ref_price = (row.target_scale[0] as f64).exp();
        if !ref_price.is_finite() || ref_price <= 0.0 {
            return Err(format!("Invalid target_scale center for {}", row.ticker));
        }
        let log_return_h3 = (h3[3] / ref_price).ln();
        let sigma_h3 = ((h3[6] / h3[0]).ln() / (2.0 * Z_98)).max(1e-4);
        let sigma_daily = (sigma_h3 / (DECODER as f64).sqrt()).max(1e-4);
        out.push(TftPrediction {
            ticker: row.ticker.clone(),
            last_input_at: row.last_input_at,
            raw_by_horizon,
            log_return_h3,
            sigma_h3,
            sigma_daily,
        });
    }
    Ok(out)
}

fn score(b: &Batch, schema: &Schema, bytes: &[u8]) -> R<Value> {
    let preds = score_predictions(b, schema, bytes)?;
    let n = preds.len();
    let rows = preds
        .into_iter()
        .map(|p| json!({"ticker":p.ticker,"last_input_at":p.last_input_at,"raw_by_horizon":p.raw_by_horizon}))
        .collect::<Vec<_>>();
    Ok(json!({
        "kind":"research_only_raw_tft_output",
        "synthetic":b.synthetic,"as_of":b.as_of,"model":MODEL,"sha256":SHA256,
        "input_hash":digest(&serde_json::to_vec(b).map_err(err)?),
        "preprocessing_id":b.preprocessing_id,"shape":[n,DECODER,OUTPUTS],
        "rows":rows
    }))
}
fn write_new(path: &str, data: &impl Serialize) -> R<()> {
    let encoded = serde_json::to_vec_pretty(data).map_err(err)?;
    let mut file = fs::File::create_new(path).map_err(err)?;
    file.write_all(&encoded).map_err(err)
}
pub fn run(args: &[String]) -> R<()> {
    let schema = config()?;
    match (args[0].as_str(), args.len()) {
        ("--tft-example", 2) => {
            write_new(&args[1], &Batch::fixture(&schema))?;
            println!("Created a synthetic two-symbol tensor batch with the configured feature order.");
        }
        ("--tft-check", 2) | ("--tft-run", 4) => {
            let check = args[0] == "--tft-check";
            let batch = if check {
                Batch::fixture(&schema)
            } else {
                if fs::metadata(&args[2]).map_err(err)?.len() > 32_000_000 {
                    return Err("Input over 32 MB".into());
                }
                serde_json::from_slice(&fs::read(&args[2]).map_err(err)?).map_err(err)?
            };
            batch.validate(&schema, now())?;
            let graph = model_bytes(Path::new(&args[1]))?;
            let result = score(&batch, &schema, &graph)?;
            if check {
                println!("TFT graph passed. Synthetic inputs, finite output shape {}. No trading or market validation.", result["shape"]);
            } else {
                write_new(&args[3], &result)?;
                println!("Wrote raw TFT research output {}. Check preprocessing and horizon alignment before interpretation.", result["shape"]);
            }
        }
        _ => return Err("Use --tft-check MODEL_DIR, --tft-example OUTPUT.json or --tft-run MODEL_DIR INPUT.json OUTPUT.json".into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_schema_and_rejects_misaligned_inputs() {
        let s = config().unwrap();
        assert_eq!(s.sectors["Technology"], 10);
        assert_eq!(s.sectors["Financial"], 4);
        assert_eq!(s.sectors["Unknown"], 11);
        assert_eq!(s.sectors["Utilities"], 12);
        let mut b = Batch::fixture(&s);
        b.validate(&s, b.as_of).unwrap();
        b.feature_names.swap(0, 1);
        assert!(b.validate(&s, b.as_of).is_err());
        b.feature_names.swap(0, 1);
        b.rows[0].dec_cont.pop();
        assert!(b.validate(&s, b.as_of).is_err());
    }
    #[test]
    fn checks_availability_scale_and_ticker_identity() {
        let s = config().unwrap();
        for i in 0..5 {
            let mut b = Batch::fixture(&s);
            match i {
                0 => b.rows[0].last_input_at += 1,
                1 => b.rows[0].sector = "Unmapped".into(),
                2 => b.rows[0].target_scale[1] = 0.,
                3 => b.rows[1].ticker = b.rows[0].ticker.clone(),
                _ => b.rows[1].enc_cont[5][1] = f32::NAN,
            }
            assert!(b.validate(&s, b.as_of).is_err())
        }
    }
    #[test]
    #[ignore = "Requires the original TFT graph and ONNX Runtime"]
    fn real_graph_smoke() {
        let s = config().unwrap();
        let b = Batch::fixture(&s);
        let raw = model_bytes(Path::new("Models/Tempus_tft")).unwrap();
        let result = score(&b, &s, &raw).unwrap();
        assert_eq!(result["shape"], json!([2, 3, 7]));
        assert_eq!(result["synthetic"], true);
        // Reference from tft_20250628_122613_6d872b_fp8.onnx on CPU with ONNX Runtime 1.22.1.
        let expected = [
            9.697681, 9.744773, 9.786643, 9.832241, 9.877761, 9.918740, 9.973566,
        ];
        for (i, target) in expected.iter().enumerate() {
            let value = result["rows"][0]["raw_by_horizon"][2][i].as_f64().unwrap();
            assert!(
                (value - target).abs() < 0.0005,
                "Unexpected synthetic output at {i}"
            );
        }
    }
}
