use crate::{
    archive_schema::*,
    backtest::{self, BacktestDataset, EventVersion, IssuerMapping},
    engine::R,
    now, ops,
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
    Ok(
        json!({"hash":hash,"url":url,"text":String::from_utf8_lossy(&raw),"reviews":reviews,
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
}
pub fn review(db: &mut Store, v: &Value, t: i64) -> R<String> {
    let r: Review = serde_json::from_value(v.clone()).map_err(err)?;
    let member = book_at(&db.conn, t)?
        .into_iter()
        .find(|m| r.key.starts_with(&m.cik) && m.ticker == r.ticker)
        .ok_or("Map this issuer and share class in Settings first")?;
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
    let ev = EventVersion {
        event_id: event_id.clone(),
        matter_id: (!r.matter.is_empty()).then(|| r.matter.clone()),
        revision,
        issuer_id: member.id(),
        ticker: member.ticker,
        family: r.family.clone(),
        sector: Some(member.sector),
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
            "{} sha256:{hash} span {start}–{} · {}",
            r.key,
            start + r.passage.len(),
            r.note
        ),
    };
    let mut detail = serde_json::to_value(&r).map_err(err)?;
    detail["start"] = json!(start);
    detail["status"] = json!(status);
    detail["validated"] = json!(t);
    detail["revision"] = json!(revision);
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
                ticker: m.ticker,
                known_at: known,
                effective_from: known,
                effective_to: end,
                sector: Some(m.sector),
            });
        }
        end = Some(known);
    }
    let panels: Vec<Value> = load(c, "SELECT body FROM panels ORDER BY at")?;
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
            d.sector = Some(m.sector.clone());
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
