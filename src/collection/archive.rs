use crate::{
    archive_schema::*,
    backtest::{self, BacktestDataset, EventVersion, IssuerMapping, SourceSpan},
    engine::R,
    now, ops,
    signals::{SignalGenerationOutput, SignalStudyInput},
    store::*,
    App,
};
use chrono::DateTime;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

pub fn queue(c: &Connection, offset: i64, all: bool) -> R<Value> {
    let mut q=c.prepare("SELECT json_object('key',d.k,'filing',json(f.v),'hash',d.hash,'retrieved',d.retrieved,'seen',f.t,
        'last',(SELECT json_extract(body,'$.label') FROM reviews WHERE k=d.k ORDER BY validated DESC,revision DESC LIMIT 1))
        FROM documents d JOIN filings f USING(k)
        WHERE ?1 OR NOT EXISTS(SELECT 1 FROM reviews WHERE k=d.k)
        ORDER BY json_extract(f.v,'$.filed') DESC,d.k DESC LIMIT 31 OFFSET ?2").map_err(err)?;
    let rows = q
        .query_map(params![all, offset.max(0)], |r| r.get::<_, String>(0))
        .map_err(err)?;
    let entries = rows
        .map(|s| serde_json::from_str::<Value>(&s.map_err(err)?).map_err(err))
        .collect::<R<Vec<_>>>()?;
    Ok(json!(entries))
}
pub fn document(c: &Connection, key: &str) -> R<Value> {
    let (hash, raw, url): (String, Vec<u8>, String) = c
        .query_row(
            "SELECT hash,raw,url FROM documents WHERE k=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(err)?;
    if ops::digest(&raw) != hash {
        return Err("Document checksum mismatch".into());
    }
    let mut q = c
        .prepare("SELECT body FROM reviews WHERE k=?1 ORDER BY validated DESC, revision DESC")
        .map_err(err)?;
    let reviews = q
        .query_map([key], |r| r.get::<_, String>(0))
        .map_err(err)?
        .map(|s| serde_json::from_str::<Value>(&s.map_err(err)?).map_err(err))
        .collect::<R<Vec<_>>>()?;
    let members = book_at(c, now())?;
    let metadata = document_meta(c, key)?;
    Ok(
        json!({"hash":hash,"url":url,"metadata":metadata,"text":String::from_utf8_lossy(&raw),"reviews":reviews,
        "symbols":members.iter().filter(|m|key.starts_with(&m.cik)).map(|m|&m.ticker).collect::<Vec<_>>() }),
    )
}
#[derive(Deserialize, Serialize)]
pub struct Review {
    key: String,
    hash: String,
    ticker: String,
    family: String,
    label: String,
    passage: String,
    note: String,
    matter: String,
    signal: Option<f64>,
    parent: String,
    #[serde(default)]
    issuer_role: Option<String>,
    #[serde(default)]
    event_type: Option<String>,
    #[serde(default)]
    stage: Option<String>,
    #[serde(default)]
    amount_min: Option<f64>,
    #[serde(default)]
    amount_max: Option<f64>,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default)]
    comparator_hash: Option<String>,
}
fn clean_opt(s: Option<&str>, max: usize, label: &str) -> R<Option<String>> {
    let Some(raw) = s.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if raw.len() > max {
        return Err(format!("{label} exceeds {max} bytes"));
    }
    Ok(Some(raw.to_string()))
}
pub fn review(db: &mut Store, v: &Value, t: i64) -> R<String> {
    let r: Review = serde_json::from_value(v.clone()).map_err(err)?;
    let member = book_at(&db.conn, t)?
        .into_iter()
        .find(|m| r.key.starts_with(&m.cik) && m.ticker == r.ticker)
        .ok_or("Map this issuer and share class in Settings first")?;
    let issuer_role = clean_opt(r.issuer_role.as_deref(), 64, "Issuer role")?;
    let event_type = clean_opt(r.event_type.as_deref(), 80, "Event type")?;
    let stage = clean_opt(r.stage.as_deref(), 64, "Stage")?;
    let currency = clean_opt(r.currency.as_deref(), 16, "Currency")?
        .map(|c| {
            let up = c.to_ascii_uppercase();
            if !(3..=12).contains(&up.len()) || !up.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("Currency must be a 3–12 character code such as USD".to_string());
            }
            Ok(up)
        })
        .transpose()?;
    if r.amount_min.is_some_and(|x| !x.is_finite())
        || r.amount_max.is_some_and(|x| !x.is_finite())
        || matches!((r.amount_min, r.amount_max), (Some(lo), Some(hi)) if lo > hi)
    {
        return Err("Amount bounds must be finite with min <= max".into());
    }
    let explicit_cmp = clean_opt(r.comparator_hash.as_deref(), 128, "Comparator hash")?;
    if !matches!(
        r.label.as_str(),
        "changed" | "unchanged" | "ambiguous" | "rejected" | "withdrawn"
    ) || backtest::family_index(&r.family).is_none_or(|i| i >= 5)
        || r.note.trim().is_empty()
        || r.note.len() > 700
        || r.passage.trim().is_empty()
        || r.passage.len() > 8192
        || r.matter.len() > 100
        || r.signal.is_some_and(|x| !x.is_finite() || x.abs() > 1.)
        || (r.label == "changed" && r.signal.is_none())
    {
        return Err("Provide a passage, review note and valid label. Changed disclosures need a signed score from −1 to 1.".into());
    }
    let tx = db.conn.transaction().map_err(err)?;
    let (hash, raw, seen, retrieved, parsed, body): (String, Vec<u8>, i64, i64, i64, String) = tx
        .query_row(
            "SELECT hash,raw,t,retrieved,parsed,v FROM documents JOIN filings USING(k) WHERE k=?1",
            [&r.key],
            |x| {
                Ok((
                    x.get(0)?,
                    x.get(1)?,
                    x.get(2)?,
                    x.get(3)?,
                    x.get(4)?,
                    x.get(5)?,
                ))
            },
        )
        .map_err(err)?;
    if r.hash != hash || ops::digest(&raw) != hash {
        return Err("Review does not match archived document".into());
    }
    let text = String::from_utf8_lossy(&raw)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let start = text
        .find(&r.passage)
        .ok_or("Paste an exact passage from the archived source")?;
    let end = start + r.passage.len();
    let filing: Value = serde_json::from_str(&body).map_err(err)?;
    let parent = r.parent.trim();
    let root = if parent.is_empty() { &r.key } else { parent };
    let event_id = format!("sec/{root}/{}/{}", member.id(), r.family);
    let prev: i64 = tx
        .query_row(
            "SELECT coalesce(max(revision),0) FROM reviews WHERE event_id=?1",
            [&event_id],
            |x| x.get(0),
        )
        .map_err(err)?;
    if !parent.is_empty() && prev == 0 {
        return Err("Parent must have a prior review for this security and family".into());
    }
    if filing["type"].as_str().is_some_and(|x| x.ends_with("/A"))
        && parent.is_empty()
        && matches!(r.label.as_str(), "changed" | "unchanged" | "withdrawn")
    {
        return Err("Link this amendment to its original reviewed filing".into());
    }
    let revision = prev + 1;
    let accepted = filing["accepted"]
        .as_str()
        .and_then(|x| DateTime::parse_from_rfc3339(x).ok())
        .map(|d| d.timestamp());
    // Successful public retrieval gives a conservative upper bound on dissemination.
    // A historical download never earns a fresh intraday signal.
    let public = retrieved;
    let usable = public.max(seen).max(parsed).max(t);
    let valid = seen > 0
        && parsed >= retrieved
        && retrieved >= seen
        && t >= parsed
        && accepted.is_some_and(|a| a > 0 && a <= retrieved && t - a <= 172800);
    let status = if !valid || r.label == "ambiguous" {
        "quarantined"
    } else if matches!(r.label.as_str(), "withdrawn" | "rejected") {
        "withdrawn"
    } else {
        "verified"
    };
    let normalized_passage: String = r.passage.split_whitespace().collect::<Vec<_>>().join(" ");
    let comparator_hash = explicit_cmp.unwrap_or_else(|| {
        ops::digest(format!("{root}:{}:{}:{normalized_passage}", r.matter.trim(), r.family).as_bytes())
    });
    let sec_id = member.id();
    let ev = EventVersion {
        event_id: event_id.clone(),
        matter_id: (!r.matter.trim().is_empty()).then(|| r.matter.trim().to_string()),
        revision,
        issuer_id: sec_id.clone(),
        security_id: Some(sec_id),
        ticker: member.ticker,
        family: r.family.clone(),
        sector: Some(member.sector),
        issuer_role,
        event_type,
        stage,
        amount_min: r.amount_min,
        amount_max: r.amount_max,
        currency,
        comparator_hash: Some(comparator_hash),
        source_span: Some(SourceSpan {
            key: r.key.clone(),
            hash: hash.clone(),
            start,
            end,
        }),
        event_at: usable,
        public_at: public,
        first_seen_at: seen,
        parsed_at: parsed,
        validated_at: t,
        usable_at: Some(usable),
        status: status.into(),
        signal: match r.label.as_str() {
            "changed" => r.signal,
            "unchanged" => Some(0.),
            _ => None,
        },
        evidence: format!(
            "{} sha256:{hash} span {start}–{end} · {}",
            r.key, r.note
        ),
    };
    let mut detail = serde_json::to_value(&r).map_err(err)?;
    detail["start"] = json!(start);
    detail["end"] = json!(end);
    detail["status"] = json!(status);
    detail["validated"] = json!(t);
    detail["revision"] = json!(revision);
    detail["comparator_hash"] = json!(ev.comparator_hash);
    tx.execute(
        "INSERT INTO reviews VALUES(?1,?2,?3,?4,?5)",
        params![r.key, event_id, revision, t, detail.to_string()],
    )
    .map_err(err)?;
    tx.execute(
        "INSERT INTO event_archive VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            event_id,
            revision,
            ev.issuer_id,
            usable,
            status,
            serde_json::to_string(&ev).map_err(err)?
        ],
    )
    .map_err(err)?;
    upsert_event_record(&tx, &ev)?;
    if !parent.is_empty() {
        set_document_parent(&tx, &r.key, parent)?;
    }
    audit(
        &tx,
        t,
        "Evidence",
        &format!("{} revision {revision} · {status}", r.key),
    )?;
    tx.commit().map_err(err)?;
    Ok(format!("Review saved · {status}"))
}

pub fn active(c: &Connection, t: i64) -> R<Vec<EventVersion>> {
    let book = book_at(c, t)?;
    let mut q = c
        .prepare(
            "SELECT e.body_json FROM event_archive e JOIN reviews USING(event_id,revision)
        WHERE e.usable_at<=?1 AND e.usable_at>=?1-172800
        ORDER BY e.usable_at DESC,e.revision DESC,e.event_id",
        )
        .map_err(err)?;
    let mut seen = BTreeSet::new();
    let mut events = vec![];
    for row in q.query_map([t], |r| r.get::<_, String>(0)).map_err(err)? {
        let mut e: EventVersion = serde_json::from_str(&row.map_err(err)?).map_err(err)?;
        // Select the newest known revision before checking status. A newer
        // ambiguous review must not revive the previous trade permission.
        if seen.insert(e.event_id.clone()) && e.status == "verified" {
            if let Some(m) = book.iter().find(|m| m.id() == e.issuer_id) {
                e.ticker = m.ticker.clone();
                events.push(e)
            }
        }
    }
    Ok(events)
}
/// Reject a decision if the underlying filing was revised, withdrawn, aged
/// out, or mapped to a different security after model inference started.
pub fn still_active(c: &Connection, row: &crate::engine::Row, t: i64) -> R<bool> {
    let Some((id, revision)) = &row.review else { return Ok(true) };
    Ok(active(c, t)?.iter().any(|e| {
        e.event_id == *id && e.revision == *revision && e.ticker == row.ticker
            && e.usable_at == Some(row.event_at) && row.event_at <= row.at
            && backtest::family_index(&e.family).is_some_and(|i| i < 5 && row.signals[i] == e.signal)
    }))
}

pub fn save_signal_features(
    c: &mut Connection,
    study: &SignalStudyInput,
    out: &SignalGenerationOutput,
) -> R<()> {
    let study_by_ticker: BTreeMap<&str, _> = study
        .tickers
        .iter()
        .map(|t| (t.ticker.as_str(), t))
        .collect();
    let alpha_by_ticker: BTreeMap<&str, _> = out
        .alpha
        .assets
        .iter()
        .map(|a| (a.ticker.as_str(), a))
        .collect();
    let details_by_ticker: BTreeMap<&str, _> = out
        .details
        .iter()
        .map(|d| (d.ticker.as_str(), d))
        .collect();
    let tempus = out.models_used.iter().find(|m| m.starts_with("tempus-v"))
        .map(String::as_str).unwrap_or(crate::tft::MODEL);
    let nextgen = tempus == crate::signals::NEXTGEN;
    let tx = c.transaction().map_err(err)?;
    for row in &out.batch.rows {
        let sec_id = security_id_at(&tx, &row.ticker, row.at)?;
        save_row_features(&tx, row, Some(&sec_id), "signal-gen/0.3.0")?;

        let th = study_by_ticker.get(row.ticker.as_str()).copied();
        let alpha = alpha_by_ticker.get(row.ticker.as_str()).copied();
        let detail = details_by_ticker.get(row.ticker.as_str()).copied();

        let mut causal_bars: Vec<_> = th
            .map(|item| {
                item.bars
                    .iter()
                    .filter(|b| b.at <= row.at && b.close.is_finite() && b.close > 0.0)
                    .collect()
            })
            .unwrap_or_default();
        causal_bars.sort_by_key(|b| b.at);
        let last_bar_at = causal_bars
            .last()
            .map_or(row.event_at.min(row.at), |b| b.at)
            .min(row.at);
        let last_close = causal_bars
            .last()
            .map(|b| b.close)
            .or_else(|| alpha.map(|a| a.close));
        let adv20 = if causal_bars.is_empty() {
            None
        } else {
            let tail = &causal_bars[causal_bars.len().saturating_sub(20)..];
            let mean = tail
                .iter()
                .map(|b| b.amount.unwrap_or(b.close * b.volume))
                .sum::<f64>()
                / tail.len() as f64;
            mean.is_finite().then_some(mean)
        };
        let mkt_cap = th.and_then(|item| {
            item.market_cap.or_else(|| {
                item.shares_outstanding
                    .zip(last_close)
                    .map(|(sh, px)| sh * px)
            })
        });
        let realized_vol = alpha.map(|a| a.sigma_idio_daily * (252.0_f64).sqrt());
        let sector = alpha
            .map(|a| a.sector.clone())
            .or_else(|| th.map(|item| item.sector.clone()));

        upsert_feature(
            &tx,
            &sec_id,
            &row.ticker,
            row.at,
            3,
            "market",
            "causal-bars/v1",
            last_bar_at,
            &json!({
                "spot_close": last_close,
                "mkt_cap_usd": mkt_cap,
                "adv20": adv20,
                "realized_vol": realized_vol,
                "mkt_beta": alpha.map(|a| a.mkt_beta),
                "sector": sector,
            }),
            &json!({
                "spot_close": last_close.is_none(),
                "mkt_cap_usd": mkt_cap.is_none(),
                "adv20": adv20.is_none(),
                "realized_vol": realized_vol.is_none(),
                "mkt_beta": alpha.is_none(),
                "sector": sector.is_none(),
            }),
        )?;

        // NextGen can use CFTC receipts through close + 60 seconds.
        let forecast_cutoff = if nextgen { (last_bar_at + 60).min(row.at) } else { last_bar_at };
        if let Some(d) = detail {
            let ratio_score = |r: Option<f64>, s: Option<f64>| -> Option<f64> {
                match (r, s) {
                    (Some(rh), Some(sh)) if rh.is_finite() && sh.is_finite() => {
                        Some(rh / sh.max(1e-4))
                    }
                    _ => None,
                }
            };
            let ens_score = (d.ensemble_r_hat_h.is_finite() && d.ensemble_sigma_h.is_finite())
                .then(|| d.ensemble_r_hat_h / d.ensemble_sigma_h.max(1e-4));
            for (model_key, model_ver, r_hat, sigma, score) in [
                (
                    "chronos",
                    "amazon/chronos-bolt-small",
                    d.chronos_r_hat_h,
                    d.chronos_sigma_h,
                    ratio_score(d.chronos_r_hat_h, d.chronos_sigma_h),
                ),
                (
                    "kronos",
                    "NeoQuasar/Kronos-small",
                    d.kronos_r_hat_h,
                    d.kronos_sigma_h,
                    ratio_score(d.kronos_r_hat_h, d.kronos_sigma_h),
                ),
                (
                    "tft",
                    tempus,
                    d.tft_r_hat_h,
                    d.tft_sigma_h,
                    ratio_score(d.tft_r_hat_h, d.tft_sigma_h),
                ),
                (
                    "ensemble",
                    if nextgen { "ensemble-v1/tempus-v3.2-nextgen" } else { "ensemble-v1" },
                    Some(d.ensemble_r_hat_h),
                    Some(d.ensemble_sigma_h),
                    ens_score,
                ),
            ] {
                upsert_feature(
                    &tx,
                    &sec_id,
                    &row.ticker,
                    row.at,
                    3,
                    "forecast",
                    model_ver,
                    if matches!(model_key, "tft" | "ensemble") { forecast_cutoff } else { last_bar_at },
                    &json!({
                        "model_key": model_key,
                        "score": score,
                        "r_hat_h": r_hat,
                        "sigma_h": sigma,
                    }),
                    &json!({
                        "score": score.is_none(),
                        "r_hat_h": r_hat.is_none(),
                        "sigma_h": sigma.is_none(),
                    }),
                )?;
            }
        }
        if let Some(a) = alpha {
            let last_any = forecast_cutoff.max(row.event_at.min(row.at));
            upsert_feature(
                &tx,
                &sec_id,
                &row.ticker,
                row.at,
                3,
                "alpha",
                "mvo-bl/v1",
                last_any,
                &json!({
                    "alpha_pure": a.alpha_pure,
                    "alpha_daily": a.alpha_daily,
                    "opt_weight": a.opt_weight,
                    "option_signal": a.option_signal,
                }),
                &json!({
                    "alpha_pure": !a.alpha_pure.is_finite(),
                    "alpha_daily": !a.alpha_daily.is_finite(),
                    "opt_weight": !a.opt_weight.is_finite(),
                    "option_signal": !a.option_signal.is_finite(),
                }),
            )?;
        }
    }
    tx.commit().map_err(err)
}

pub fn extend_replay(c: &Connection, ds: &mut BacktestDataset, t: i64) -> R<()> {
    ds.decisions.retain(|d| d.at <= t);
    ds.event_versions.retain(|e| {
        e.usable_at.unwrap_or_else(|| {
            e.validated_at
                .max(e.parsed_at)
                .max(e.first_seen_at)
                .max(e.public_at)
        }) <= t
    });
    ds.outcomes.retain(|o| o.known <= t);

    let mut map_q = c
        .prepare(
            "SELECT security_id,cik,class,ticker,sector,size_group,aliases,subsidiaries,effective_from,effective_to,known_at,mapping_source
             FROM issuer_map WHERE known_at<=?1 ORDER BY known_at,security_id",
        )
        .map_err(err)?;
    let mut from_issuer_map = false;
    for row in map_q
        .query_map([t], |r| {
            Ok(IssuerMapping {
                issuer_id: r.get(0)?,
                security_id: Some(r.get(0)?),
                cik: Some(r.get(1)?),
                share_class: Some(r.get(2)?),
                ticker: r.get(3)?,
                sector: r.get::<_, String>(4).ok().filter(|s| !s.is_empty()),
                size_group: r.get::<_, String>(5).ok().filter(|s| !s.is_empty()),
                aliases: r.get::<_, String>(6).ok().filter(|s| !s.is_empty()),
                subsidiaries: r.get::<_, String>(7).ok().filter(|s| !s.is_empty()),
                effective_from: r.get(8)?,
                effective_to: r.get::<_, Option<i64>>(9)?.filter(|&end| end <= t),
                known_at: r.get(10)?,
                mapping_source: Some(r.get(11)?),
            })
        })
        .map_err(err)?
    {
        ds.issuer_map.push(row.map_err(err)?);
        from_issuer_map = true;
    }
    drop(map_q);

    if !from_issuer_map {
        let mut books = c
            .prepare("SELECT known,body FROM issuer_books WHERE known<=?1 ORDER BY known DESC")
            .map_err(err)?;
        let mut end = None;
        for row in books
            .query_map([t], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(err)?
        {
            let (known, body) = row.map_err(err)?;
            for m in serde_json::from_str::<Vec<Member>>(&body).map_err(err)? {
                ds.issuer_map.push(IssuerMapping {
                    issuer_id: m.id(),
                    security_id: Some(m.id()),
                    cik: Some(m.cik),
                    share_class: Some(m.class),
                    ticker: m.ticker,
                    known_at: known,
                    effective_from: known,
                    effective_to: end,
                    sector: (!m.sector.is_empty()).then_some(m.sector),
                    size_group: (!m.size.is_empty()).then_some(m.size),
                    aliases: (!m.aliases.is_empty()).then_some(m.aliases),
                    subsidiaries: (!m.subsidiaries.is_empty()).then_some(m.subsidiaries),
                    mapping_source: None,
                });
            }
            end = Some(known);
        }
    }

    // Hydrate structured Section 3 event metadata when present.
    let mut ev_q = c
        .prepare(
            "SELECT event_id,revision,security_id,issuer_role,event_type,stage,
                    amount_min,amount_max,currency,comparator_hash,source_key,span_start,span_end
             FROM events WHERE usable_at<=?1",
        )
        .map_err(err)?;
    let mut ev_meta: BTreeMap<(String, i64), Value> = BTreeMap::new();
    for row in ev_q
        .query_map([t], |r| {
            Ok((
                (r.get::<_, String>(0)?, r.get::<_, i64>(1)?),
                json!({
                    "security_id": r.get::<_, String>(2)?,
                    "issuer_role": r.get::<_, Option<String>>(3)?,
                    "event_type": r.get::<_, Option<String>>(4)?,
                    "stage": r.get::<_, Option<String>>(5)?,
                    "amount_min": r.get::<_, Option<f64>>(6)?,
                    "amount_max": r.get::<_, Option<f64>>(7)?,
                    "currency": r.get::<_, Option<String>>(8)?,
                    "comparator_hash": r.get::<_, Option<String>>(9)?,
                    "source_key": r.get::<_, Option<String>>(10)?,
                    "span_start": r.get::<_, Option<i64>>(11)?,
                    "span_end": r.get::<_, Option<i64>>(12)?,
                }),
            ))
        })
        .map_err(err)?
    {
        let (k, v) = row.map_err(err)?;
        ev_meta.insert(k, v);
    }
    drop(ev_q);
    for ev in &mut ds.event_versions {
        if let Some(meta) = ev_meta.get(&(ev.event_id.clone(), ev.revision)) {
            if ev.security_id.is_none() {
                ev.security_id = meta["security_id"].as_str().map(String::from);
            }
            if ev.issuer_role.is_none() {
                ev.issuer_role = meta["issuer_role"].as_str().map(String::from);
            }
            if ev.event_type.is_none() {
                ev.event_type = meta["event_type"].as_str().map(String::from);
            }
            if ev.stage.is_none() {
                ev.stage = meta["stage"].as_str().map(String::from);
            }
            if ev.amount_min.is_none() {
                ev.amount_min = meta["amount_min"].as_f64();
            }
            if ev.amount_max.is_none() {
                ev.amount_max = meta["amount_max"].as_f64();
            }
            if ev.currency.is_none() {
                ev.currency = meta["currency"].as_str().map(String::from);
            }
            if ev.comparator_hash.is_none() {
                ev.comparator_hash = meta["comparator_hash"].as_str().map(String::from);
            }
            if ev.source_span.is_none() {
                if let (Some(k), Some(st), Some(en)) = (
                    meta["source_key"].as_str(),
                    meta["span_start"].as_u64(),
                    meta["span_end"].as_u64(),
                ) {
                    ev.source_span = Some(SourceSpan {
                        key: k.into(),
                        hash: String::new(),
                        start: st as usize,
                        end: en as usize,
                    });
                }
            }
        }
    }

    let mut panel_q = c
        .prepare("SELECT body FROM panels WHERE at<=?1 ORDER BY at")
        .map_err(err)?;
    let panels = panel_q
        .query_map([t], |r| r.get::<_, String>(0))
        .map_err(err)?
        .map(|s| serde_json::from_str::<Value>(&s.map_err(err)?).map_err(err))
        .collect::<R<Vec<_>>>()?;
    drop(panel_q);
    let mut frozen = BTreeMap::new();
    for panel in panels {
        let at = panel["at"].as_i64().ok_or("Missing decision time")?;
        for m in serde_json::from_value::<Vec<Member>>(panel["book"].clone()).map_err(err)? {
            frozen.insert((at, m.ticker.clone()), m);
        }
    }
    for d in &mut ds.decisions {
        if let Some(m) = frozen.get(&(d.at, d.ticker.clone())) {
            d.issuer_id = Some(m.id());
            if !m.sector.is_empty() {
                d.sector = Some(m.sector.clone());
            }
        }
    }

    // Replay normalized features strictly gated by decision_at <= t and last_input_at <= d.at.
    #[derive(Clone)]
    struct FeatureRow {
        security_id: String,
        family: String,
        last_input_at: i64,
        values: Value,
        missing: Value,
    }
    let mut feat_q = c
        .prepare(
            "SELECT security_id,ticker,decision_at,family,last_input_at,values_json,missing_json
             FROM features WHERE decision_at<=?1 AND last_input_at<=?1
             ORDER BY decision_at,ticker,family,model_version",
        )
        .map_err(err)?;
    let mut feat_map: BTreeMap<(i64, String), Vec<FeatureRow>> = BTreeMap::new();
    let mut baseline_by_sec: BTreeMap<String, Vec<FeatureRow>> = BTreeMap::new();
    let mut baseline_by_ticker: BTreeMap<String, Vec<FeatureRow>> = BTreeMap::new();
    for row in feat_q
        .query_map([t], |r| {
            Ok((
                r.get::<_, i64>(2)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(0)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(err)?
    {
        let (dec_at, ticker, security_id, family, last_input_at, v_raw, m_raw) = row.map_err(err)?;
        let values: Value = serde_json::from_str(&v_raw).map_err(err)?;
        let missing: Value = serde_json::from_str(&m_raw).map_err(err)?;
        let item = FeatureRow {
            security_id: security_id.clone(),
            family: family.clone(),
            last_input_at,
            values,
            missing,
        };
        if family.starts_with("baseline_") {
            baseline_by_sec.entry(security_id).or_default().push(item.clone());
            baseline_by_ticker.entry(ticker).or_default().push(item);
        } else {
            feat_map.entry((dec_at, ticker)).or_default().push(item);
        }
    }
    drop(feat_q);
    for d in &mut ds.decisions {
        if let Some(rows) = feat_map.get(&(d.at, d.ticker.clone())) {
            for f in rows {
                if f.last_input_at > d.at {
                    continue;
                }
                if d.issuer_id.is_none() || d.issuer_id.as_deref() == Some(d.ticker.as_str()) {
                    d.issuer_id = Some(f.security_id.clone());
                }
                match f.family.as_str() {
                    "signals" if d.signals.is_none() => {
                        let mut sigs = [None; 6];
                        for (idx, name) in ["legal", "earnings", "footnotes", "insiders", "bdc", "forecast"]
                            .iter()
                            .enumerate()
                        {
                            if f.missing[*name] != true {
                                sigs[idx] = f.values[*name].as_f64().filter(|x| x.is_finite());
                            }
                        }
                        d.signals = Some(sigs);
                    }
                    "market" => {
                        if d.spot_close.is_none() && f.missing["spot_close"] != true {
                            d.spot_close = f.values["spot_close"].as_f64().filter(|x| x.is_finite());
                        }
                        if d.spot_at.is_none() && d.spot_close.is_some() {
                            d.spot_at = Some(f.last_input_at);
                        }
                        if d.mkt_cap_usd.is_none() && f.missing["mkt_cap_usd"] != true {
                            d.mkt_cap_usd = f.values["mkt_cap_usd"].as_f64().filter(|x| x.is_finite());
                        }
                        if d.adv20.is_none() && f.missing["adv20"] != true {
                            d.adv20 = f.values["adv20"].as_f64().filter(|x| x.is_finite());
                        }
                        if d.realized_vol.is_none() && f.missing["realized_vol"] != true {
                            d.realized_vol = f.values["realized_vol"].as_f64().filter(|x| x.is_finite());
                        }
                        if d.sector.is_none() && f.missing["sector"] != true {
                            d.sector = f.values["sector"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(String::from);
                        }
                    }
                    "forecast" => {
                        if f.missing["score"] != true {
                            if let (Some(k), Some(sc)) = (
                                f.values["model_key"].as_str(),
                                f.values["score"].as_f64().filter(|x| x.is_finite()),
                            ) {
                                d.models.entry(k.to_string()).or_insert(sc);
                            }
                        }
                    }
                    "alpha" => {
                        if f.missing["alpha_pure"] != true {
                            if let Some(ap) = f.values["alpha_pure"].as_f64().filter(|x| x.is_finite())
                            {
                                d.models.entry("alpha_pure".to_string()).or_insert(ap);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if d.issuer_id.is_none() {
            if let Some(m) = ds.issuer_map.iter().rfind(|m| {
                m.known_at <= d.at
                    && m.effective_from <= d.at
                    && m.effective_to.is_none_or(|end| d.at < end)
                    && m.ticker == d.ticker
            }) {
                d.issuer_id = Some(m.security_id.as_deref().unwrap_or(&m.issuer_id).to_string());
            }
        }
        let brows = d
            .issuer_id
            .as_deref()
            .and_then(|sid| baseline_by_sec.get(sid))
            .or_else(|| baseline_by_ticker.get(&d.ticker));
        if let Some(brows) = brows {
            for f in brows.iter().rev() {
                if f.last_input_at <= d.at
                    && d.at - f.last_input_at <= 172_800
                    && f.missing["score"] != true
                {
                    if let (Some(k), Some(sc)) = (
                        f.values["model_key"].as_str(),
                        f.values["score"].as_f64().filter(|x| x.is_finite()),
                    ) {
                        d.models.entry(k.to_string()).or_insert(sc);
                    }
                }
            }
        }
    }

    ds.corporate_actions
        .extend(load::<backtest::CorporateAction>(
            c,
            "SELECT body FROM actions ORDER BY known,id",
        )?);
    ds.stock_quotes.extend(load::<backtest::HistoricalStockQuote>(c,"SELECT normalized FROM samples WHERE kind='stock' AND normalized IS NOT NULL ORDER BY observed,received")?);
    ds.option_quotes.extend(load::<backtest::HistoricalOptionQuote>(c,"SELECT normalized FROM samples WHERE kind='option' AND normalized IS NOT NULL ORDER BY observed,received")?);
    ds.stock_quotes
        .retain(|q| q.at <= t && q.received_at.is_none_or(|u| u <= t));
    ds.option_quotes
        .retain(|q| q.at <= t && q.received_at.is_none_or(|u| u <= t));
    ds.corporate_actions
        .retain(|a| a.known_at.unwrap_or(a.effective_at) <= t);
    Ok(())
}

pub fn backup(app: &App, automatic: bool) -> R<String> {
    let dir = app.root.join("backups");
    fs::create_dir_all(&dir).map_err(err)?;
    let stamp = now();
    let prefix = if automatic { "daily" } else { "manual" };
    let name = format!("DeepGreen-{prefix}-{stamp}.sqlite3");
    let output = dir.join(&name);
    let temp = dir.join(format!("{name}.partial"));
    // Separate connection: VACUUM INTO creates a consistent snapshot including WAL changes.
    let c = Connection::open_with_flags(
        app.root.join("deepgreen.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(err)?;
    c.execute(
        "VACUUM INTO ?1",
        [temp.to_str().ok_or("Invalid backup path")?],
    )
    .map_err(err)?;
    let check = Connection::open_with_flags(&temp, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(err)?;
    let ok: String = check
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(err)?;
    if ok != "ok" {
        return Err("Backup failed SQLite verification".into());
    }
    drop(check);
    fs::File::open(&temp)
        .map_err(err)?
        .sync_all()
        .map_err(err)?;
    fs::rename(&temp, output).map_err(err)?;
    if automatic {
        let mut recent: Vec<i64> = get(&app.db()?.conn, "daily_backups", vec![])?;
        recent.push(stamp);
        while recent.len() > 2 {
            let old = dir.join(format!("DeepGreen-daily-{}.sqlite3", recent.remove(0)));
            if old.is_file() {
                fs::remove_file(old).map_err(err)?
            }
        }
        put(&app.db()?.conn, "daily_backups", &recent)?;
    }
    put(&app.db()?.conn, "last_backup", &stamp)?;
    Ok(format!("Verified backup · {name}"))
}
