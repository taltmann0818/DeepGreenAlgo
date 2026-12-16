//! Import a single, point-in-time cross-section from the earlier TFT workflow.
//! Only the caller can verify that "Close" was known at forecast creation.
use crate::engine::{Batch, Row, R};
use crate::store::err;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::io::Write;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub as_of: i64,
    pub model: String,
    pub rows: Vec<Prediction>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prediction {
    #[serde(rename = "Ticker")]
    pub ticker: String,
    #[serde(rename = "Close")]
    pub close: f64,
    #[serde(rename = "Predicted")]
    pub median: f64,
    pub q_low: f64,
    pub q_high: f64,
}
pub fn convert(panel: Panel, t: i64) -> R<Batch> {
    let mut seen = BTreeSet::new();
    if panel.rows.len() < 2
        || panel.rows.len() > 6000
        || panel.model.trim().is_empty()
        || panel.model.len() > 100
    {
        return Err(
            "Supply a model version and 2 to 6,000 predictions at one decision time".into(),
        );
    }
    let mut rows = Vec::with_capacity(panel.rows.len());
    for p in panel.rows {
        if !seen.insert(p.ticker.clone())
            || ![p.close, p.median, p.q_low, p.q_high]
                .iter()
                .all(|v| v.is_finite() && *v > 0.0 && *v < 1e8)
            || p.q_low > p.median
            || p.median > p.q_high
            || !(p.median / p.close).is_finite()
        {
            return Err(format!(
                "Duplicate symbol, crossed quantiles or invalid prices for {}",
                p.ticker
            ));
        }
        rows.push((p.median / p.close - 1.0, p));
    }
    rows.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.ticker.cmp(&b.1.ticker))
    });
    let mut data = Batch::default();
    let mut i = 0;
    while i < rows.len() {
        let mut j = i + 1;
        while j < rows.len() && rows[j].0 == rows[i].0 {
            j += 1
        }
        let rank = (i + j - 1) as f64 / (rows.len() - 1) as f64 - 1.0;
        for (ret, p) in &rows[i..j] {
            let row=Row{
                ticker:p.ticker.clone(),at:panel.as_of,event_at:panel.as_of,
                verified:false,
                evidence:format!("TFT {} | h=3 | Close {} | quantiles {} / {} / {} | forecast return {:.6} | verify input timestamps",panel.model,p.close,p.q_low,p.median,p.q_high,ret),
                signals:[None,None,None,None,None,Some(rank)],option:None,stock:None,review:None
            };
            row.validate(t)?;
            data.rows.push(row);
        }
        i = j;
    }
    Ok(data)
}
pub fn run(args: &[String]) -> R<()> {
    if args.len() != 3 {
        return Err("Use --from-tft INPUT.json OUTPUT.json".into());
    }
    if std::fs::metadata(&args[1]).map_err(err)?.len() > 4_000_000 {
        return Err("Input too large".into());
    }
    let data = convert(
        serde_json::from_slice(&std::fs::read(&args[1]).map_err(err)?).map_err(err)?,
        crate::now(),
    )?;
    let bytes = serde_json::to_vec(&data).map_err(err)?;
    if bytes.len() > 4_000_000 {
        return Err("Converted panel exceeds the import limit".into());
    }
    let mut file = std::fs::File::create_new(&args[2]).map_err(err)?;
    file.write_all(&bytes).map_err(err)?;
    println!(
        "{} research rows. Verify the input times before merging with event signals.",
        data.rows.len()
    );
    Ok(())
}
