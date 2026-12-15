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

const CONFIG: &str = include_str!("../Models/Tempus_tft/onnx_bundle/config.yaml");
const MODEL: &str = "tft_20250803_152503_b5ce4d.onnx";
const SHA256: &str = "5c23e14dae8cadacfbcc9376d49b1a3af5cb488f3692166f981a187f77911461";
const ENCODER: usize = 30;
const DECODER: usize = 3;
const WIDTH: usize = 83;
const OUTPUTS: usize = 7;
const MAX_BATCH: usize = 256;

pub struct Schema {
    names: Vec<String>,
    sectors: BTreeMap<String, i64>,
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
        || d["time_varying_known_reals"].as_array().map(Vec::len) != Some(68)
        || sectors.len() != 12
        || sectors.values().copied().collect::<BTreeSet<_>>() != (0..12).collect()
        || names != layout
        || names.len() != WIDTH
        || names.iter().collect::<BTreeSet<_>>().len() != WIDTH
        || names.iter().any(|n| d["scalers"][n] != "StandardScaler()")
    {
        return Err("TFT input contract differs from the expected export".into());
    }
    Ok(Schema { names, sectors })
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    as_of: i64,
    synthetic: bool,
    preprocessing_id: String,
    feature_names: Vec<String>,
    rows: Vec<Prepared>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    ticker: String,
    last_input_at: i64,
    sector: String,
    target_scale: [f32; 2],
    enc_cont: Vec<Vec<f32>>,
    dec_cont: Vec<Vec<f32>>,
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
    fn validate(&self, schema: &Schema, cutoff: i64) -> R<()> {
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
        std::env::current_exe()
            .map_err(err)?
            .with_file_name(filename)
    };
    if !path.is_file() {
        return Err("Missing CPU ONNX Runtime. Put the trusted runtime beside DeepGreen or set DG_ORT_LIBRARY.".into());
    }
    Ok(path)
}

fn model_bytes(root: &Path) -> R<Vec<u8>> {
    let bundle = root.join("onnx_bundle");
    let graph = root.join(MODEL);
    let path = if graph.is_file() {
        graph
    } else {
        bundle.join(MODEL)
    };
    let meta = fs::metadata(&path)
        .map_err(|e| format!("TFT model directory must contain {MODEL}: {e}"))?;
    if meta.len() != 89_819_352 {
        return Err("Unexpected model size. Check the ONNX download.".into());
    }
    let bytes = fs::read(&path).map_err(err)?;
    if digest(&bytes) != SHA256 {
        return Err("Wrong TFT graph digest. Use the original export.".into());
    }
    Ok(bytes)
}

fn score(b: &Batch, schema: &Schema, bytes: &[u8]) -> R<Value> {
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
    let mut session = Session::builder()
        .map_err(err)?
        .with_intra_threads(2)
        .map_err(err)?
        .commit_from_memory(bytes)
        .map_err(err)?;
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
    let rows = b
        .rows
        .iter()
        .zip(values.chunks_exact(DECODER * OUTPUTS))
        .map(|(row, v)| {
            let steps: Vec<_> = v.chunks_exact(OUTPUTS).collect();
            json!({"ticker":row.ticker,"last_input_at":row.last_input_at,"raw_by_horizon":steps})
        })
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
        // Reference from the original graph on CPU with ONNX Runtime 1.22.1.
        let expected = [
            9.838702, 9.869959, 9.894482, 9.925205, 9.956410, 9.982116, 10.011776,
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
