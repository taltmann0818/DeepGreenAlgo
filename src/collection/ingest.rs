//! Public SEC discovery and durable document retrieval.
use crate::{
    archive_schema::mark,
    calendar::et_date,
    engine::{parse_date, R},
    environment, now, ops, signals,
    store::*,
    App,
};
use chrono::Duration as Days;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{collections::BTreeSet, thread, time::Duration};

pub fn accession(id: &str) -> bool {
    id.len() == 20
        && id.bytes().enumerate().all(|(i, b)| {
            if i == 10 || i == 13 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}
pub(crate) fn filing_url(key: &str) -> R<String> {
    let (cik, id) = key.split_once('/').ok_or("Bad filing key")?;
    if cik.len() != 10 || !cik.bytes().all(|b| b.is_ascii_digit()) || !accession(id) {
        return Err("Invalid filing identity".into());
    }
    Ok(format!(
        "https://www.sec.gov/Archives/edgar/data/{}/{}/{id}.txt",
        cik.trim_start_matches('0'),
        id.replace('-', "")
    ))
}
fn save_page(
    c: &mut Connection,
    cfg: &Settings,
    source: &str,
    rows: &[Value],
    seen: i64,
) -> R<usize> {
    let tx = c.transaction().map_err(err)?;
    let mut count = 0;
    let first = et_date(seen) - Days::days(cfg.history_days);
    for row in rows {
        let key = format!(
            "{}/{}",
            row["cik"].as_str().ok_or("Missing CIK")?,
            row["id"].as_str().ok_or("Missing accession")?
        );
        filing_url(&key)?;
        let date = row["filed"].as_str().ok_or("No filing date")?;
        let filed = parse_date(date)?;
        let v = row.to_string();
        count += tx
            .execute(
                "INSERT OR IGNORE INTO filings VALUES(?1,?2,?3)",
                params![key, seen, v],
            )
            .map_err(err)?;
        tx.execute(
            "INSERT OR IGNORE INTO discoveries VALUES(?1,?2,?3,?4)",
            params![key, source, seen, v],
        )
        .map_err(err)?;
        if source == "EDGAR" {
            tx.execute(
                "UPDATE filings SET v=?2 WHERE k=?1 AND json_extract(v,'$.accepted') IS NULL",
                params![key, v],
            )
            .map_err(err)?;
        }
        if cfg.archive && filed >= first {
            tx.execute("INSERT OR IGNORE INTO downloads(k,filed) SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM documents WHERE k=?1)",params![key,date]).map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(count)
}
fn massive_page(cik: &str, data: &Value) -> R<(Vec<Value>, Option<String>)> {
    let mut rows = vec![];
    for m in data["results"]
        .as_array()
        .ok_or("Missing Massive filing results")?
    {
        let id = m["accession_number"].as_str().ok_or("Missing accession")?;
        if !accession(id) || m["cik"].as_str().is_none_or(|v| format!("{v:0>10}") != cik) {
            return Err("Mismatched filing identity".into());
        }
        let form = m["form_type"].as_str().ok_or("Missing form")?;
        if !ops::supported_form(form) {
            continue;
        }
        let url = filing_url(&format!("{cik}/{id}"))?;
        rows.push(json!({"id":id,"cik":cik,"issuer":m["issuer_name"],"type":form,"ticker":m["ticker"],"filed":m["filing_date"],"link":url,"source":"Massive"}));
    }
    Ok((rows, next_page(data, "/stocks/filings/vX/index")?))
}
pub fn next_page(data: &Value, endpoint: &str) -> R<Option<String>> {
    if data["next_url"].is_null() {
        return Ok(None);
    }
    let prefix = format!("https://api.massive.com{endpoint}?cursor=");
    let cursor = data["next_url"]
        .as_str()
        .and_then(|s| s.strip_prefix(&prefix))
        .ok_or("Invalid Massive cursor URL")?;
    if cursor.is_empty()
        || cursor.len() > 4096
        || !cursor
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_+=%./~".contains(&b))
    {
        return Err("Invalid Massive cursor".into());
    }
    Ok(Some(format!("{endpoint}?cursor={cursor}")))
}
fn massive_path(cik: &str, start: chrono::NaiveDate, t: i64) -> String {
    format!("/stocks/filings/vX/index?cik={cik}&filing_date.gte={start}&filing_date.lte={}&sort=filing_date.asc&limit=1000",et_date(t))
}
pub fn check(cik: &str, t: i64) -> R<usize> {
    let data = signals::massive_get(&massive_path(cik, et_date(t) - Days::days(60), t))?;
    Ok(massive_page(cik, &data)?.0.len())
}
fn reconcile(app: &App, cfg: &Settings, cik: &str, t: i64) -> R<usize> {
    let name = format!("Massive {cik}");
    let ck = format!("filings/{cik}/{}", cfg.history_days);
    let last = get(&app.db()?.conn, &ck, 0i64)?;
    if last > 0 && et_date(last) >= et_date(t) {
        return Ok(0);
    }
    let start = (et_date(t) - Days::days(cfg.history_days)).max(et_date(last) - Days::days(2));
    let mut route = massive_path(cik, start, t);
    let mut seen = BTreeSet::new();
    let mut n = 0;
    let result = (|| {
        loop {
            if !seen.insert(route.clone()) || seen.len() > 1000 {
                return Err("Massive pagination did not terminate".to_string());
            }
            let (rows, next) = massive_page(cik, &signals::massive_get(&route)?)?;
            n += save_page(&mut app.db()?.conn, cfg, "Massive", &rows, now())?;
            match next {
                Some(path) => route = path,
                None => break,
            }
        }
        put(&app.db()?.conn, &ck, &t)?;
        Ok(n)
    })();
    mark(
        &app.db()?.conn,
        &name,
        now(),
        result.as_ref().err().map(String::as_str),
    )?;
    result
}
pub fn sec_bytes(url: &str, cfg: &Settings) -> R<Vec<u8>> {
    let ua = format!(
        "DeepGreen/0.3 {}",
        environment::get(environment::SEC).unwrap_or(&cfg.contact)
    );
    let bytes = ops::download(url, None, &ua);
    thread::sleep(Duration::from_millis(650));
    bytes
}
fn store_document(c: &mut Connection, key: &str, raw: &[u8], retrieved: i64) -> R<()> {
    let url = filing_url(key)?;
    let text = String::from_utf8_lossy(raw);
    if !text.contains(&format!("<SEC-DOCUMENT>{}", key.split_once('/').unwrap().1))
        || !text.contains("<DOCUMENT>")
        || !text.contains("</SEC-DOCUMENT>")
    {
        return Err("Incomplete or mismatched EDGAR submission".into());
    }
    let hash = ops::digest(raw);
    let parsed = now().max(retrieved);
    let tx = c.transaction().map_err(err)?;
    tx.execute(
        "INSERT INTO documents VALUES(?1,?2,?3,?4,?5,?6)",
        params![key, url, hash, retrieved, parsed, raw],
    )
    .map_err(err)?;
    crate::archive_schema::upsert_document_meta(&tx, key, &hash, retrieved, parsed, &url)?;
    tx.execute("DELETE FROM downloads WHERE k=?1", [key])
        .map_err(err)?;
    tx.commit().map_err(err)
}
fn drain(app: &App, cfg: &Settings) -> R<usize> {
    let keys = {
        let db = app.db()?;
        let mut q = db
            .conn
            .prepare(
                "SELECT k FROM downloads WHERE retry<=?1 ORDER BY filed DESC,attempts,k LIMIT 40",
            )
            .map_err(err)?;
        let rows = q
            .query_map([now()], |r| r.get(0))
            .map_err(err)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(err)?;
        rows
    };
    let mut saved = 0;
    for k in keys {
        if !app.db()?.config()?.archive {
            break;
        }
        if !cfg.ciks.iter().any(|id| k.starts_with(id)) {
            continue;
        }
        let result = sec_bytes(&filing_url(&k)?, cfg)
            .and_then(|raw| store_document(&mut app.db()?.conn, &k, &raw, now()));
        match result {
            Ok(()) => saved += 1,
            Err(e) => {
                app.db()?.conn.execute("UPDATE downloads SET attempts=attempts+1,retry=?2+min(86400,300*(1<<min(attempts,8))),error=?3 WHERE k=?1",params![k,now(),e]).map_err(err)?;
                if e.contains("429") || e.contains("403") {
                    return Err("SEC document downloads throttled".into());
                }
            }
        }
    }
    Ok(saved)
}
pub fn poll(app: &App) -> R<String> {
    let cfg = app.db()?.config()?;
    if !cfg.edgar || app.demo {
        return Err("Enable SEC monitoring first".into());
    }
    let mut n = 0;
    let mut failures = 0;
    if cfg.follow_watchlist {
        let result = crate::universe::refresh(app, &cfg);
        mark(
            &app.db()?.conn,
            "Forecast CIKs",
            now(),
            result.as_ref().err().map(String::as_str),
        )?;
        if result.is_err() {
            failures += 1;
        }
    }
    let mut cfg = app.db()?.config()?;
    let book = crate::archive_schema::book_at(&app.db()?.conn, now())?;
    cfg.ciks = crate::archive_schema::issuer_ciks(
        &cfg,
        &book,
        &get(&app.db()?.conn, "universe_report", Value::Null)?,
    );
    if cfg.ciks.is_empty() {
        return Err("No resolved issuers yet. Check Forecast CIKs in SEC filings.".into());
    }
    for cik in &cfg.ciks {
        if !app.db()?.config()?.edgar {
            break;
        }
        let result = (|| -> R<usize> {
            let raw = sec_bytes(
                &format!("https://data.sec.gov/submissions/CIK{cik}.json"),
                &cfg,
            )?;
            let body: Value = serde_json::from_slice(&raw).map_err(err)?;
            if body["cik"]
                .as_str()
                .is_none_or(|v| format!("{v:0>10}") != *cik)
            {
                return Err("SEC CIK mismatch".into());
            }
            let rows = ops::parse_sec(&body, cik)?;
            save_page(&mut app.db()?.conn, &cfg, "EDGAR", &rows, now())
        })();
        mark(
            &app.db()?.conn,
            &format!("SEC {cik}"),
            now(),
            result.as_ref().err().map(String::as_str),
        )?;
        match result {
            Ok(m) => n += m,
            Err(_) => failures += 1,
        }
    }
    if cfg.massive_filings {
        for cik in &cfg.ciks {
            if !app.db()?.config()?.massive_filings {
                break;
            }
            match reconcile(app, &cfg, cik, now()) {
                Ok(m) => n += m,
                Err(e) => {
                    failures += 1;
                    // Completed issuers are checkpointed. Resume the first
                    // unfinished issuer on a later pass after a rate limit.
                    if e.contains("429") {
                        break;
                    }
                }
            }
        }
    }
    let docs = if cfg.archive { drain(app, &cfg)? } else { 0 };
    if cfg.archive {
        let _ = refresh_company_facts(app, &cfg);
    }
    if failures > 0 {
        return Err(format!(
            "{failures} source failures. Check coverage. Saved {n} filings and {docs} documents."
        ));
    }
    put(&app.db()?.conn, "last_sec", &now())?;
    Ok(format!("{n} new filings · {docs} archived submissions"))
}

fn refresh_company_facts(app: &App, cfg: &Settings) -> R<usize> {
    let t_now = now();
    let cutoff = t_now - 7 * 86400;
    let retry_cutoff = t_now - 86400;
    let mut candidates: Vec<(i64, String)> = Vec::new();
    {
        let db = app.db()?;
        let uniq: BTreeSet<String> = cfg.ciks.iter().map(|c| format!("{c:0>10}")).collect();
        for norm in uniq {
            let prev: Option<i64> = db
                .conn
                .query_row(
                    "SELECT retrieved FROM company_facts WHERE cik=?1",
                    [&norm],
                    |r| r.get(0),
                )
                .ok();
            if prev.is_some_and(|t| t >= cutoff) {
                continue;
            }
            let src = format!("Facts {norm}");
            let last_attempt: Option<i64> = db
                .conn
                .query_row(
                    "SELECT attempt FROM coverage WHERE source=?1",
                    [&src],
                    |r| r.get(0),
                )
                .ok();
            if last_attempt.is_some_and(|a| a >= retry_cutoff) {
                continue;
            }
            candidates.push((last_attempt.unwrap_or(0), norm));
        }
    }
    candidates.sort();
    candidates.truncate(5);

    let mut updated = 0usize;
    for (_, cik) in candidates {
        if !app.db()?.config()?.archive {
            break;
        }
        let src = format!("Facts {cik}");
        let res = sec_bytes(
            &format!("https://data.sec.gov/api/xbrl/companyfacts/CIK{cik}.json"),
            cfg,
        )
        .and_then(|raw| {
            let body = serde_json::from_slice::<Value>(&raw).map_err(err)?;
            crate::archive_schema::upsert_company_facts(&app.db()?.conn, &cik, now(), &body)
        });
        let _ = mark(&app.db()?.conn, &src, now(), res.as_ref().err().map(String::as_str));
        match res {
            Ok(()) => updated += 1,
            Err(e) if e.contains("429") || e.contains("403") => break,
            Err(_) => {}
        }
    }
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        archive, archive_schema,
        backtest::{self, BacktestConfig},
    };
    const CIK: &str = "0000320193";
    const ID: &str = "0001140361-26-047716";
    fn fixture() -> Value {
        json!({"status":"OK","results":[{"accession_number":ID,"cik":CIK,"filing_date":et_date(now()).to_string(),
            "issuer_name":"Independent Test Co","form_type":"8-K","ticker":"EXM","filing_url":"https://example.org"}],
            "next_url":"https://api.massive.com/stocks/filings/vX/index?cursor=a_b%3D"})
    }
    #[test]
    fn cursor_is_confined_and_identity_is_checked() {
        let mut data = fixture();
        let (rows, next) = massive_page(CIK, &data).unwrap();
        assert_eq!(next.unwrap(), "/stocks/filings/vX/index?cursor=a_b%3D");
        assert!(rows[0]["link"]
            .as_str()
            .unwrap()
            .starts_with("https://www.sec.gov/Archives/"));
        for url in [
            "https://example.org/?cursor=abc",
            "https://api.massive.com/stocks/filings/vX/index?cursor=a&apiKey=x",
            "https://api.massive.com/stocks/filings/vX/index?cursor=\n",
        ] {
            data["next_url"] = json!(url);
            assert!(massive_page(CIK, &data).is_err());
        }
        assert!(massive_page("0000000001", &fixture()).is_err());
        assert!(!accession("--------------------"));
    }
    #[test]
    fn discovery_review_and_revision_survive_restart() -> R<()> {
        let tmp = std::env::temp_dir().join(format!("dg-archive-{}-{}", std::process::id(), now()));
        fs::create_dir_all(&tmp).map_err(err)?;
        let path = tmp.join("deepgreen.sqlite3");
        let cfg = Settings {
            edgar: true,
            archive: true,
            ciks: vec![CIK.into()],
            contact: "Test user test@example.org".into(),
            issuer_book: "320193 | EXM | Services | Large | A | Former name | Subsidiary".into(),
            ..Settings::initial()
        };
        let t = now();
        let key = format!("{CIK}/{ID}");
        {
            let mut db = Store::open(&path, false)?;
            archive_schema::save_settings(&mut db.conn, &cfg, t - 250)?;
            let (rows, _) = massive_page(CIK, &fixture())?;
            assert_eq!(save_page(&mut db.conn, &cfg, "Massive", &rows, t - 90)?, 1);
            let edgar = json!({"name":"Independent Test Co","filings":{"recent":{"form":["8-K"],"accessionNumber":[ID],
                "filingDate":[et_date(t).to_string()],"acceptanceDateTime":[chrono::DateTime::from_timestamp(t-150,0).unwrap().to_rfc3339()]}}});
            assert_eq!(
                save_page(
                    &mut db.conn,
                    &cfg,
                    "EDGAR",
                    &ops::parse_sec(&edgar, CIK)?,
                    t - 60
                )?,
                0
            );
            assert_eq!(archive_schema::status(&db.conn)?["pending"], 1);
        }
        let mut db = Store::open(&path, false)?;
        assert!(store_document(&mut db.conn, &key, b"error", t).is_err());
        let raw=format!("<SEC-DOCUMENT>{ID}.txt\n<DOCUMENT>Reserve increased</DOCUMENT>\n<DOCUMENT>Exhibit</DOCUMENT></SEC-DOCUMENT>");
        store_document(&mut db.conn, &key, raw.as_bytes(), t)?;
        let doc = archive::document(&db.conn, &key)?;
        assert!(
            db.conn
                .query_row("SELECT count(*) FROM orders", [], |r| r.get::<_, i64>(0))
                .unwrap()
                == 0
        );
        assert_eq!(doc["text"], raw);
        assert_eq!(archive::queue(&db.conn, 0, false)?[0]["seen"], t - 90);
        let mut review = json!({"key":key,"hash":doc["hash"],"ticker":"EXM","family":"legal","label":"changed",
            "passage":"unsupported","note":"Reserve analysis","signal":-0.5,"matter":"Example","parent":""});
        assert!(archive::review(&mut db, &review, t + 5).is_err());
        review["passage"] = json!("Reserve increased");
        archive::review(&mut db, &review, t + 5)?;
        assert!(archive::active(&db.conn, t + 4)?.is_empty());
        assert_eq!(archive::active(&db.conn, t + 5)?[0].signal, Some(-0.5));
        let event = archive::active(&db.conn, t+5)?.remove(0);
        let decision = crate::engine::Row {
            ticker: event.ticker, at:t+5,event_at:t+5,evidence:event.evidence,verified:true,
            signals:[event.signal,None,None,None,None,None], option:None,stock:None,
            review:Some((event.event_id,event.revision)),
        };
        assert!(archive::still_active(&db.conn, &decision, t+5)?);
        let old = db.workspace_backtest_dataset(t + 5)?;
        let before = backtest::verify_chronology(&old, &BacktestConfig::default(), Some(t + 5))?;
        review["label"] = json!("ambiguous");
        archive::review(&mut db, &review, t + 8)?;
        assert!(archive::still_active(&db.conn, &decision, t + 7)?);
        assert!(!archive::still_active(&db.conn, &decision, t + 8)?);
        review["label"] = json!("withdrawn");
        archive::review(&mut db, &review, t + 12)?;
        assert_eq!(archive::active(&db.conn, t + 5)?.len(), 1);
        assert!(archive::active(&db.conn, t + 12)?.is_empty());
        assert!(!archive::still_active(&db.conn, &decision, t+12)?);
        assert_eq!(archive::queue(&db.conn, 0, false)?, json!([]));
        let after = backtest::verify_chronology(
            &db.workspace_backtest_dataset(t + 12)?,
            &BacktestConfig::default(),
            Some(t + 5),
        )?;
        assert!(after.passed && before.prefix_hash == after.full_prefix_hash);
        drop(db);
        let app = App::new(tmp.clone(), false)?;
        archive::backup(&app, false)?;
        let file = fs::read_dir(tmp.join("backups"))
            .map_err(err)?
            .next()
            .unwrap()
            .map_err(err)?
            .path();
        let restored = Store::open(&file, false)?;
        assert_eq!(archive::document(&restored.conn, &key)?["text"], raw);
        assert_eq!(archive_schema::status(&restored.conn)?["reviews"], 3);
        drop(restored);
        drop(app);
        fs::remove_dir_all(tmp).map_err(err)?;
        Ok(())
    }

    #[test]
    fn section3_document_and_event_metadata_persist_amendments_and_replay() -> R<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        let t = now();
        let id_orig = "0001140361-26-047717";
        let id_amd = "0001140361-26-047718";
        let key_orig = format!("{CIK}/{id_orig}");
        let key_amd = format!("{CIK}/{id_amd}");
        let cfg = Settings {
            edgar: true,
            archive: true,
            ciks: vec![CIK.into()],
            contact: "Test user test@example.org".into(),
            issuer_book: "320193 | EXM | Services | Large | A | Old Name | Sub LLC".into(),
            ..Settings::initial()
        };
        archive_schema::save_settings(&mut db.conn, &cfg, t - 200)?;
        let accepted = chrono::DateTime::from_timestamp(t - 120, 0)
            .unwrap()
            .to_rfc3339();
        let page = vec![
            json!({"id":id_orig,"cik":CIK,"issuer":"Independent Test Co","type":"8-K","ticker":"EXM","filed":et_date(t).to_string(),"accepted":accepted,"link":filing_url(&key_orig)?}),
            json!({"id":id_amd,"cik":CIK,"issuer":"Independent Test Co","type":"8-K/A","ticker":"EXM","filed":et_date(t).to_string(),"accepted":accepted,"link":filing_url(&key_amd)?}),
        ];
        save_page(&mut db.conn, &cfg, "EDGAR", &page, t - 60)?;

        let raw_orig = format!("<SEC-DOCUMENT>{id_orig}.txt\n<DOCUMENT>Litigation reserve increased from $3M to $11M.</DOCUMENT></SEC-DOCUMENT>");
        let raw_amd = format!("<SEC-DOCUMENT>{id_amd}.txt\n<DOCUMENT>Litigation   reserve   increased   from   $3M   to   $11M.</DOCUMENT></SEC-DOCUMENT>");
        store_document(&mut db.conn, &key_orig, raw_orig.as_bytes(), t - 10)?;
        store_document(&mut db.conn, &key_amd, raw_amd.as_bytes(), t - 5)?;

        let doc_orig = archive::document(&db.conn, &key_orig)?;
        assert_eq!(doc_orig["metadata"]["accession_or_docket"], id_orig);
        assert_eq!(doc_orig["metadata"]["archive_path"], format!("sqlite://documents/{key_orig}"));
        assert_eq!(doc_orig["metadata"]["first_seen_at"], t - 60);

        // Invalid amount bounds and invalid currency must be rejected.
        let bad_bounds = json!({
            "key": key_orig, "hash": doc_orig["hash"], "ticker": "EXM", "family": "legal",
            "label": "changed", "passage": "Litigation reserve increased from $3M to $11M.",
            "note": "Bad bounds", "signal": -0.5, "matter": "MAT-1", "parent": "",
            "amount_min": 15_000_000.0, "amount_max": 10_000_000.0, "currency": "USD"
        });
        assert!(archive::review(&mut db, &bad_bounds, t).is_err());

        let bad_ccy = json!({
            "key": key_orig, "hash": doc_orig["hash"], "ticker": "EXM", "family": "legal",
            "label": "changed", "passage": "Litigation reserve increased from $3M to $11M.",
            "note": "Bad ccy", "signal": -0.5, "matter": "MAT-1", "parent": "",
            "currency": "$$"
        });
        assert!(archive::review(&mut db, &bad_ccy, t).is_err());

        let rev_orig = json!({
            "key": key_orig, "hash": doc_orig["hash"], "ticker": "EXM", "family": "legal",
            "label": "changed", "passage": "Litigation reserve increased from $3M to $11M.",
            "note": "Reserve update", "signal": -0.5, "matter": "MAT-1", "parent": "",
            "issuer_role": "defendant", "event_type": "litigation_reserve", "stage": "disclosed",
            "amount_min": 3_000_000.0, "amount_max": 11_000_000.0, "currency": "usd"
        });
        archive::review(&mut db, &rev_orig, t)?;

        let doc_amd = archive::document(&db.conn, &key_amd)?;
        let rev_amd = json!({
            "key": key_amd, "hash": doc_amd["hash"], "ticker": "EXM", "family": "legal",
            "label": "unchanged", "passage": "Litigation   reserve   increased   from   $3M   to   $11M.",
            "note": "Amendment repeats normalized passage", "signal": 0.0, "matter": "MAT-1",
            "parent": key_orig, "issuer_role": "defendant", "event_type": "litigation_reserve",
            "stage": "amended", "amount_min": 3_000_000.0, "amount_max": 11_000_000.0, "currency": "USD"
        });
        archive::review(&mut db, &rev_amd, t + 5)?;

        let doc_amd_after = archive::document(&db.conn, &key_amd)?;
        assert_eq!(doc_amd_after["metadata"]["amendment_parent"], key_orig);

        let ds = db.workspace_backtest_dataset(t + 10)?;
        assert_eq!(ds.event_versions.len(), 2);
        assert_eq!(ds.event_versions[0].issuer_role.as_deref(), Some("defendant"));
        assert_eq!(ds.event_versions[0].event_type.as_deref(), Some("litigation_reserve"));
        assert_eq!(ds.event_versions[0].currency.as_deref(), Some("USD"));
        assert_eq!(ds.event_versions[0].amount_max, Some(11_000_000.0));
        assert!(ds.event_versions[0].source_span.is_some());
        // Normalized passage comparator hash matches across whitespace changes on the same matter.
        assert_eq!(
            ds.event_versions[0].comparator_hash,
            ds.event_versions[1].comparator_hash
        );
        assert!(backtest::verify_chronology(&ds, &BacktestConfig::default(), Some(t))?.passed);
        Ok(())
    }
    use std::fs;
}
