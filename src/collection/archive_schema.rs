use crate::{
    backtest,
    engine::{symbol, Row, R},
    store::*,
};
use chrono::DateTime;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn init(c: &Connection) -> R<()> {
    c.execute_batch("
    CREATE TABLE IF NOT EXISTS issuer_books(known INTEGER PRIMARY KEY, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS issuer_map(
        security_id TEXT NOT NULL,
        issuer_id TEXT NOT NULL,
        cik TEXT NOT NULL,
        class TEXT NOT NULL,
        ticker TEXT NOT NULL,
        sector TEXT NOT NULL DEFAULT '',
        size_group TEXT NOT NULL DEFAULT '',
        aliases TEXT NOT NULL DEFAULT '',
        subsidiaries TEXT NOT NULL DEFAULT '',
        effective_from INTEGER NOT NULL,
        effective_to INTEGER,
        known_at INTEGER NOT NULL,
        mapping_source TEXT NOT NULL,
        PRIMARY KEY(security_id, known_at)
    );
    CREATE INDEX IF NOT EXISTS issuer_map_ticker ON issuer_map(ticker, known_at);
    CREATE TABLE IF NOT EXISTS discoveries(k TEXT NOT NULL,source TEXT NOT NULL,seen INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(k,source));
    CREATE TABLE IF NOT EXISTS documents(k TEXT PRIMARY KEY, url TEXT NOT NULL,hash TEXT NOT NULL, retrieved INTEGER NOT NULL,parsed INTEGER NOT NULL,raw BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS document_meta(
        k TEXT PRIMARY KEY,
        source_id TEXT NOT NULL,
        version_hash TEXT NOT NULL,
        accession_or_docket TEXT NOT NULL,
        event_date TEXT,
        public_at INTEGER,
        first_seen_at INTEGER NOT NULL,
        retrieved_at INTEGER NOT NULL,
        parsed_at INTEGER NOT NULL,
        url TEXT NOT NULL,
        archive_path TEXT NOT NULL,
        amendment_parent TEXT
    );
    CREATE TABLE IF NOT EXISTS downloads(k TEXT PRIMARY KEY, filed TEXT NOT NULL, attempts INTEGER DEFAULT 0, retry INTEGER DEFAULT 0, error TEXT);
    CREATE TABLE IF NOT EXISTS reviews(k TEXT NOT NULL, event_id TEXT NOT NULL,revision INTEGER NOT NULL,validated INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(event_id,revision));
    CREATE INDEX IF NOT EXISTS review_document ON reviews(k);
    CREATE TABLE IF NOT EXISTS events(
        event_id TEXT NOT NULL,
        revision INTEGER NOT NULL,
        matter_id TEXT,
        issuer_id TEXT NOT NULL,
        security_id TEXT NOT NULL,
        ticker TEXT NOT NULL,
        family TEXT NOT NULL,
        issuer_role TEXT,
        event_type TEXT,
        stage TEXT,
        amount_min REAL,
        amount_max REAL,
        currency TEXT,
        comparator_hash TEXT,
        source_key TEXT,
        span_start INTEGER,
        span_end INTEGER,
        validation_status TEXT NOT NULL,
        usable_at INTEGER NOT NULL,
        signal REAL,
        PRIMARY KEY(event_id, revision)
    );
    CREATE INDEX IF NOT EXISTS events_usable ON events(issuer_id, usable_at DESC, revision DESC);
    CREATE TABLE IF NOT EXISTS paper_reviews(k TEXT PRIMARY KEY, ticker TEXT NOT NULL, at INTEGER NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS credit_snapshots(
        id INTEGER PRIMARY KEY,
        source TEXT NOT NULL,
        known_at INTEGER NOT NULL,
        status TEXT NOT NULL,
        body TEXT
    );
    CREATE INDEX IF NOT EXISTS credit_asof ON credit_snapshots(source, known_at DESC, id DESC);
    CREATE TABLE IF NOT EXISTS coverage(source TEXT PRIMARY KEY,attempt INTEGER NOT NULL,success INTEGER,error TEXT);
    CREATE TABLE IF NOT EXISTS panels(at INTEGER PRIMARY KEY, session TEXT UNIQUE NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS samples(kind TEXT NOT NULL,symbol TEXT NOT NULL,observed INTEGER NOT NULL,received INTEGER NOT NULL,feed TEXT NOT NULL,raw TEXT NOT NULL,normalized TEXT,PRIMARY KEY(kind,symbol,feed,received,observed));
    CREATE INDEX IF NOT EXISTS sampled_time ON samples(kind,observed);
    CREATE TABLE IF NOT EXISTS measurement(k TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS actions(id TEXT PRIMARY KEY, known INTEGER NOT NULL,body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS missed_sessions(session TEXT PRIMARY KEY,detected INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS signal_history(at INTEGER PRIMARY KEY,body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS features(
        security_id TEXT NOT NULL,
        ticker TEXT NOT NULL,
        decision_at INTEGER NOT NULL,
        horizon INTEGER NOT NULL,
        family TEXT NOT NULL,
        model_version TEXT NOT NULL,
        last_input_at INTEGER NOT NULL,
        values_json TEXT NOT NULL,
        missing_json TEXT NOT NULL,
        PRIMARY KEY(security_id, decision_at, horizon, family, model_version)
    );
    CREATE INDEX IF NOT EXISTS features_decision ON features(decision_at, ticker);
    CREATE TABLE IF NOT EXISTS company_facts(cik TEXT PRIMARY KEY, retrieved INTEGER NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS company_facts_versions(cik TEXT NOT NULL, retrieved INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY(cik, retrieved));
    CREATE INDEX IF NOT EXISTS company_facts_ver_idx ON company_facts_versions(cik, retrieved DESC);
    CREATE INDEX IF NOT EXISTS filing_order ON filings(t DESC,k DESC);
    ").map_err(err)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Member {
    pub cik: String,
    pub ticker: String,
    pub sector: String,
    pub size: String,
    pub class: String,
    pub aliases: String,
    pub subsidiaries: String,
}
impl Member {
    pub fn id(&self) -> String {
        format!("{}:{}", self.cik, self.class)
    }
}
pub fn members(cfg: &Settings) -> R<Vec<Member>> {
    let mut out = Vec::new();
    let mut tickers = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for line in cfg
        .issuer_book
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let fields: Vec<_> = line.split('|').map(str::trim).collect();
        if !(2..=7).contains(&fields.len()) || fields.iter().any(|s| s.len() > 240) {
            return Err("Use CIK | ticker | sector | size group | share class | aliases | subsidiaries per line".into());
        }
        let field = |i: usize| fields.get(i).copied().unwrap_or("").to_string();
        let m = Member {
            cik: format!("{:0>10}", fields[0]),
            ticker: fields[1].to_ascii_uppercase(),
            sector: field(2),
            size: field(3),
            class: if field(4).is_empty() {
                "common".into()
            } else {
                field(4)
            },
            aliases: field(5),
            subsidiaries: field(6),
        };
        if m.cik.len() != 10
            || !m.cik.bytes().all(|b| b.is_ascii_digit())
            || m.cik == "0000000000"
            || !symbol(&m.ticker)
            || !m.ticker.starts_with(|c: char| c.is_ascii_uppercase())
            || m.ticker.contains("..")
            || !tickers.insert(m.ticker.clone())
            || !ids.insert(m.id())
            || out.len() >= 1500
        {
            return Err(
                "Map up to 1,500 unique symbols to valid CIKs and distinct share classes".into(),
            );
        }
        out.push(m);
    }
    Ok(out)
}
pub fn validate_settings(cfg: &Settings) -> R<()> {
    if cfg.auto_verify_events {
        return Err("Automatic evidence approval is disabled".into());
    }
    if !(1..=3650).contains(&cfg.history_days) {
        return Err("Choose 1–3650 history days".into());
    }
    if (cfg.archive && !cfg.edgar) || (cfg.massive_filings && !cfg.archive) {
        return Err(
            "Enable SEC monitoring for the archive, and the archive for Massive reconciliation"
                .into(),
        );
    }
    let book = members(cfg)?;
    if cfg.capture_quotes && ((!cfg.follow_watchlist && book.is_empty()) || !cfg.archive) {
        return Err("Enable the archive and follow the signal watchlist or map an issuer before recording quotes".into());
    }
    Ok(())
}
pub fn book_at(c: &Connection, t: i64) -> R<Vec<Member>> {
    let body: Option<String> = c
        .query_row(
            "SELECT body FROM issuer_books WHERE known<=?1 ORDER BY known DESC LIMIT 1",
            [t],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    body.map(|s| serde_json::from_str(&s).map_err(err))
        .transpose()
        .map(Option::unwrap_or_default)
}

pub fn issuer_ciks(cfg: &Settings, book: &[Member], report: &Value) -> Vec<String> {
    let historical = report["filing_only"]
        .as_object()
        .filter(|_| cfg.follow_watchlist && cfg.massive_filings)
        .into_iter()
        .flat_map(|m| m.iter())
        .filter(|(ticker, _)| !book.iter().any(|m| &m.ticker == *ticker))
        .filter_map(|(_, cik)| cik.as_str());

    cfg.ciks
        .iter()
        .chain(book.iter().map(|m| &m.cik))
        .map(String::as_str)
        .chain(historical)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn sync_issuer_map(
    c: &Connection,
    book: &[Member],
    manual_tickers: &BTreeSet<String>,
    auto_source: &str,
    t: i64,
) -> R<()> {
    #[derive(PartialEq, Eq)]
    struct RowKey {
        issuer_id: String,
        cik: String,
        class: String,
        ticker: String,
        sector: String,
        size_group: String,
        aliases: String,
        subsidiaries: String,
        mapping_source: String,
    }
    let desired: BTreeMap<String, RowKey> = book
        .iter()
        .map(|m| {
            let src = if manual_tickers.contains(&m.ticker) {
                "manual_override".to_string()
            } else {
                auto_source.to_string()
            };
            (
                m.id(),
                RowKey {
                    issuer_id: m.cik.clone(),
                    cik: m.cik.clone(),
                    class: m.class.clone(),
                    ticker: m.ticker.clone(),
                    sector: m.sector.clone(),
                    size_group: m.size.clone(),
                    aliases: m.aliases.clone(),
                    subsidiaries: m.subsidiaries.clone(),
                    mapping_source: src,
                },
            )
        })
        .collect();

    let mut q = c
        .prepare(
            "SELECT security_id,issuer_id,cik,class,ticker,sector,size_group,aliases,subsidiaries,known_at,mapping_source
             FROM issuer_map WHERE effective_to IS NULL",
        )
        .map_err(err)?;
    let existing = q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                RowKey {
                    issuer_id: r.get(1)?,
                    cik: r.get(2)?,
                    class: r.get(3)?,
                    ticker: r.get(4)?,
                    sector: r.get(5)?,
                    size_group: r.get(6)?,
                    aliases: r.get(7)?,
                    subsidiaries: r.get(8)?,
                    mapping_source: r.get(10)?,
                },
                r.get::<_, i64>(9)?,
            ))
        })
        .map_err(err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(err)?;
    drop(q);

    let mut unchanged = BTreeSet::new();
    for (sec_id, old_key, known_at) in existing {
        if desired.get(&sec_id).is_some_and(|new_key| new_key == &old_key) {
            unchanged.insert(sec_id);
        } else if known_at < t {
            c.execute(
                "UPDATE issuer_map SET effective_to=?1 WHERE security_id=?2 AND known_at=?3",
                params![t, sec_id, known_at],
            )
            .map_err(err)?;
        } else {
            c.execute(
                "DELETE FROM issuer_map WHERE security_id=?1 AND known_at=?2",
                params![sec_id, known_at],
            )
            .map_err(err)?;
        }
    }

    for (sec_id, k) in desired {
        if unchanged.contains(&sec_id) {
            continue;
        }
        c.execute(
            "INSERT OR REPLACE INTO issuer_map(
                security_id,issuer_id,cik,class,ticker,sector,size_group,aliases,subsidiaries,
                effective_from,effective_to,known_at,mapping_source
            ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL,?10,?11)",
            params![
                sec_id,
                k.issuer_id,
                k.cik,
                k.class,
                k.ticker,
                k.sector,
                k.size_group,
                k.aliases,
                k.subsidiaries,
                t,
                k.mapping_source,
            ],
        )
        .map_err(err)?;
    }
    Ok(())
}

// Only publish a new version when the effective mapping changes. The caller
// commits the resolution report and the dated book in the same transaction.
pub fn publish(c: &Connection, cfg: &Settings, t: i64) -> R<()> {
    let mut book = members(cfg)?;
    let manual: BTreeSet<_> = book.iter().map(|m| m.ticker.clone()).collect();
    if cfg.follow_watchlist {
        let auto: Vec<Member> = get(c, "auto_members", vec![])?;
        book.extend(auto.into_iter().filter(|m| !manual.contains(&m.ticker)));
    }
    book.sort_by(|a, b| a.ticker.cmp(&b.ticker));
    let mut ids = BTreeSet::new();
    if book.iter().any(|m| !ids.insert(m.id())) {
        return Err("Duplicate security class. Check the manual issuer overrides.".into());
    }
    let changed = book != book_at(c, t)?;
    if changed {
        c.execute(
            "INSERT INTO issuer_books VALUES(?1,?2)",
            params![t, serde_json::to_string(&book).map_err(err)?],
        )
        .map_err(err)?;
    }
    let active_count: i64 = c
        .query_row(
            "SELECT count(*) FROM issuer_map WHERE effective_to IS NULL",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    if changed || (!book.is_empty() && active_count == 0) {
        let dir_src = get::<Value>(c, "universe_report", Value::Null)?["source"]
            .as_str()
            .map(|s| format!("auto_{}", s.to_ascii_lowercase()))
            .unwrap_or_else(|| "auto".to_string());
        sync_issuer_map(c, &book, &manual, &dir_src, t)?;
    }
    let ciks = issuer_ciks(cfg, &book, &get(c, "universe_report", Value::Null)?);
    c.execute(
        "DELETE FROM downloads WHERE substr(k,1,10) NOT IN (SELECT value FROM json_each(?1))",
        [json!(ciks).to_string()],
    )
    .map_err(err)?;
    Ok(())
}

pub fn upsert_document_meta(
    c: &Connection,
    key: &str,
    version_hash: &str,
    retrieved_at: i64,
    parsed_at: i64,
    url: &str,
) -> R<()> {
    let accession = key.split_once('/').map_or(key, |(_, acc)| acc);
    let filing: Option<(i64, String)> = c
        .query_row("SELECT t,v FROM filings WHERE k=?1", [key], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(err)?;
    let (first_seen_at, event_date, public_at, source_id) = if let Some((seen, body)) = filing {
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let filed = v["filed"].as_str().map(String::from);
        let accepted = v["accepted"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp())
            .filter(|&a| a > 0 && a <= retrieved_at);
        let src = v["source"]
            .as_str()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "sec_edgar".into());
        (seen.max(0), filed, accepted.or(Some(retrieved_at)), src)
    } else {
        (retrieved_at, None, Some(retrieved_at), "sec_edgar".into())
    };
    let archive_path = format!("sqlite://documents/{key}");
    c.execute(
        "INSERT INTO document_meta(
            k,source_id,version_hash,accession_or_docket,event_date,public_at,
            first_seen_at,retrieved_at,parsed_at,url,archive_path,amendment_parent
        ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,NULL)
        ON CONFLICT(k) DO UPDATE SET
            source_id=excluded.source_id,
            version_hash=excluded.version_hash,
            accession_or_docket=excluded.accession_or_docket,
            event_date=coalesce(excluded.event_date,document_meta.event_date),
            public_at=coalesce(excluded.public_at,document_meta.public_at),
            first_seen_at=excluded.first_seen_at,
            retrieved_at=excluded.retrieved_at,
            parsed_at=excluded.parsed_at,
            url=excluded.url,
            archive_path=excluded.archive_path",
        params![
            key,
            source_id,
            version_hash,
            accession,
            event_date,
            public_at,
            first_seen_at,
            retrieved_at,
            parsed_at,
            url,
            archive_path,
        ],
    )
    .map_err(err)?;
    Ok(())
}

pub fn set_document_parent(c: &Connection, key: &str, parent: &str) -> R<()> {
    let parent = parent.trim();
    if parent.is_empty() {
        return Ok(());
    }
    c.execute(
        "UPDATE document_meta SET amendment_parent=?2 WHERE k=?1 AND (amendment_parent IS NULL OR amendment_parent='')",
        params![key, parent],
    )
    .map_err(err)?;
    Ok(())
}

pub fn document_meta(c: &Connection, key: &str) -> R<Value> {
    let row: Option<Value> = c
        .query_row(
            "SELECT json_object(
                'source_id',source_id,'version_hash',version_hash,
                'accession_or_docket',accession_or_docket,'event_date',event_date,
                'public_at',public_at,'first_seen_at',first_seen_at,
                'retrieved_at',retrieved_at,'parsed_at',parsed_at,
                'url',url,'archive_path',archive_path,'amendment_parent',amendment_parent
            ) FROM document_meta WHERE k=?1",
            [key],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(err)?
        .map(|s| serde_json::from_str(&s).map_err(err))
        .transpose()?;
    if let Some(v) = row {
        return Ok(v);
    }
    let fallback: Option<(String, String, i64, i64)> = c
        .query_row(
            "SELECT url,hash,retrieved,parsed FROM documents WHERE k=?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(err)?;
    let Some((url, hash, retrieved, parsed)) = fallback else {
        return Ok(Value::Null);
    };
    let filing: Option<(i64, String)> = c
        .query_row("SELECT t,v FROM filings WHERE k=?1", [key], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()
        .map_err(err)?;
    let accession = key.split_once('/').map_or(key, |(_, acc)| acc);
    let (first_seen_at, event_date, public_at) = if let Some((seen, body)) = filing {
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        (
            seen,
            v["filed"].as_str().map(String::from),
            v["accepted"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp())
                .or(Some(retrieved)),
        )
    } else {
        (retrieved, None, Some(retrieved))
    };
    Ok(json!({
        "source_id": "sec_edgar",
        "version_hash": hash,
        "accession_or_docket": accession,
        "event_date": event_date,
        "public_at": public_at,
        "first_seen_at": first_seen_at,
        "retrieved_at": retrieved,
        "parsed_at": parsed,
        "url": url,
        "archive_path": format!("sqlite://documents/{key}"),
        "amendment_parent": Value::Null,
    }))
}

pub fn upsert_event_record(c: &Connection, ev: &backtest::EventVersion) -> R<()> {
    let usable = ev.usable_at.unwrap_or(
        ev.validated_at
            .max(ev.parsed_at)
            .max(ev.first_seen_at)
            .max(ev.public_at),
    );
    let security_id = ev.security_id.as_deref().unwrap_or(&ev.issuer_id);
    let source_key = ev.source_span.as_ref().map(|s| s.key.as_str());
    let span_start = ev.source_span.as_ref().map(|s| s.start as i64);
    let span_end = ev.source_span.as_ref().map(|s| s.end as i64);
    c.execute(
        "INSERT OR REPLACE INTO events(
            event_id,revision,matter_id,issuer_id,security_id,ticker,family,
            issuer_role,event_type,stage,amount_min,amount_max,currency,comparator_hash,
            source_key,span_start,span_end,validation_status,usable_at,signal
        ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
        params![
            ev.event_id,
            ev.revision,
            ev.matter_id,
            ev.issuer_id,
            security_id,
            ev.ticker,
            ev.family,
            ev.issuer_role,
            ev.event_type,
            ev.stage,
            ev.amount_min,
            ev.amount_max,
            ev.currency,
            ev.comparator_hash,
            source_key,
            span_start,
            span_end,
            ev.status,
            usable,
            ev.signal,
        ],
    )
    .map_err(err)?;
    Ok(())
}

pub fn upsert_feature(
    c: &Connection,
    security_id: &str,
    ticker: &str,
    decision_at: i64,
    horizon: i64,
    family: &str,
    model_version: &str,
    last_input_at: i64,
    values: &Value,
    missing: &Value,
) -> R<()> {
    let clamped_input = last_input_at.min(decision_at);
    c.execute(
        "INSERT OR IGNORE INTO features(
            security_id,ticker,decision_at,horizon,family,model_version,
            last_input_at,values_json,missing_json
        ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            security_id,
            ticker,
            decision_at,
            horizon,
            family,
            model_version,
            clamped_input,
            values.to_string(),
            missing.to_string(),
        ],
    )
    .map_err(err)?;
    Ok(())
}

pub fn upsert_company_facts(c: &Connection, cik: &str, retrieved: i64, body: &Value) -> R<()> {
    let norm = format!("{cik:0>10}");
    let raw = body.to_string();
    c.execute(
        "INSERT OR REPLACE INTO company_facts(cik, retrieved, body) VALUES(?1, ?2, ?3)",
        params![norm, retrieved, raw],
    )
    .map_err(err)?;
    c.execute(
        "INSERT OR REPLACE INTO company_facts_versions(cik, retrieved, body) VALUES(?1, ?2, ?3)",
        params![norm, retrieved, raw],
    )
    .map_err(err)?;
    Ok(())
}

pub fn company_facts_at(c: &Connection, cik: &str, as_of: i64) -> Option<Value> {
    let norm = format!("{cik:0>10}");
    let body: Option<String> = c
        .query_row(
            "SELECT body FROM company_facts_versions WHERE cik=?1 AND retrieved<=?2 ORDER BY retrieved DESC LIMIT 1",
            params![norm, as_of],
            |r| r.get(0),
        )
        .ok()
        .or_else(|| {
            c.query_row(
                "SELECT body FROM company_facts WHERE cik=?1 AND retrieved<=?2",
                params![norm, as_of],
                |r| r.get(0),
            )
            .ok()
        });
    body.and_then(|s| serde_json::from_str(&s).ok())
}

pub fn security_id_at(c: &Connection, ticker: &str, t: i64) -> R<String> {
    let from_map: Option<String> = c
        .query_row(
            "SELECT security_id FROM issuer_map
             WHERE ticker=?1 AND known_at<=?2 AND effective_from<=?2 AND (effective_to IS NULL OR ?2<effective_to)
             ORDER BY known_at DESC LIMIT 1",
            params![ticker, t],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if let Some(id) = from_map {
        return Ok(id);
    }
    let book = book_at(c, t)?;
    Ok(book
        .into_iter()
        .find(|m| m.ticker == ticker)
        .map_or_else(|| ticker.to_string(), |m| m.id()))
}

pub fn save_row_features(
    c: &Connection,
    row: &Row,
    security_id: Option<&str>,
    model_version: &str,
) -> R<()> {
    let resolved;
    let sec_id = match security_id {
        Some(s) => s,
        None => {
            resolved = security_id_at(c, &row.ticker, row.at)?;
            &resolved
        }
    };
    let names = ["legal", "earnings", "footnotes", "insiders", "bdc", "forecast"];
    let mut vals = serde_json::Map::new();
    let mut missing = serde_json::Map::new();
    for (idx, name) in names.iter().enumerate() {
        vals.insert((*name).to_string(), json!(row.signals[idx]));
        missing.insert((*name).to_string(), json!(row.signals[idx].is_none()));
    }
    upsert_feature(
        c,
        sec_id,
        &row.ticker,
        row.at,
        3,
        "signals",
        model_version,
        row.event_at.min(row.at),
        &Value::Object(vals),
        &Value::Object(missing),
    )
}
#[cfg(test)]
pub fn save_settings(c: &mut Connection, cfg: &Settings, t: i64) -> R<()> {
    save_confirmed(c, cfg, t, &Value::Null)
}
pub fn save_confirmed(c: &mut Connection, cfg: &Settings, t: i64, confirmation:&Value) -> R<()> {
    cfg.risk.validate()?;
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(err)?;
    let old = get(&tx, "config", Settings::initial())?;
    if cfg.risk.increases_from(old.risk)
        && confirmation != &json!({"before":old.risk,"after":cfg.risk}) {
        return Err("Confirm the increased paper risk limits against the latest settings".into());
    }
    if old.risk != cfg.risk {
        audit(&tx,t,"Risk",&format!("Paper limits updated from {:?} to {:?}",old.risk.fields(),cfg.risk.fields()))?;
    }
    if old.alpha_fallback != cfg.alpha_fallback
        || old.local_filing_review != cfg.local_filing_review
    {
        audit(
            &tx,
            t,
            "Paper evidence",
            &format!(
                "Local filing review {} · offline alpha fallback {}",
                cfg.local_filing_review, cfg.alpha_fallback
            ),
        )?;
    }
    put(&tx, "paper_basis", &Value::Null)?;
    if old.max_positions!=cfg.max_positions || old.risk_aversion!=cfg.risk_aversion {
        put(&tx,"optimizer_changed",&t)?;
    }
    if old.indicative!=cfg.indicative {
        put(&tx,"paper_feed_error",&false)?;
    }
    if old.follow_watchlist != cfg.follow_watchlist || old.watchlist != cfg.watchlist {
        tx.execute(
            "DELETE FROM kv WHERE k IN ('auto_members','universe_report','forecast_selection')",
            [],
        )
        .map_err(err)?;
    }
    if cfg.edgar
        && (!old.edgar
            || old.watchlist != cfg.watchlist
            || old.follow_watchlist != cfg.follow_watchlist
            || old.issuer_book != cfg.issuer_book
            || old.massive_filings != cfg.massive_filings
            || old.archive != cfg.archive
            || old.ciks != cfg.ciks)
    {
        put(&tx, "last_attempt", &0i64)?;
    }
    publish(&tx, cfg, t)?;
    if cfg.capture_quotes && !old.capture_quotes {
        put(&tx, "coverage_since", &t)?;
    }
    put(&tx, "config", cfg)?;
    audit(&tx, t, "Settings", "Local preferences updated")?;
    tx.commit().map_err(err)
}
pub fn mark(c: &Connection, source: &str, t: i64, error: Option<&str>) -> R<()> {
    c.execute("INSERT INTO coverage VALUES(?1,?2,CASE WHEN ?3 IS NULL THEN ?2 END,?3)
        ON CONFLICT(source) DO UPDATE SET attempt=?2,success=coalesce(excluded.success,success),error=?3",
        params![source,t,error]).map_err(err)?;
    Ok(())
}
pub fn status(c: &Connection) -> R<Value> {
    let counts:String=c.query_row("SELECT json_object(
        'filings',(SELECT count(*) FROM filings),'pending',(SELECT count(*) FROM downloads),
        'retrying',(SELECT count(*) FROM downloads WHERE attempts>0),
        'documents',(SELECT count(*) FROM documents),'reviews',(SELECT count(*) FROM reviews),
        'events',(SELECT count(*) FROM events),'features',(SELECT count(*) FROM features),
        'issuer_map',(SELECT count(*) FROM issuer_map),
        'panels',(SELECT count(*) FROM panels),'measurements',(SELECT count(*) FROM measurement WHERE state='complete'),
        'gaps',(SELECT count(*) FROM measurement WHERE state='missing'),
        'waiting',(SELECT count(*) FROM measurement WHERE state='pending'))",[],|r|r.get(0)).map_err(err)?;
    let mut state: Value = serde_json::from_str(&counts).map_err(err)?;
    state["sources"]=json!(load::<Value>(c,"SELECT json_object('source',source,'attempt',attempt,'success',success,'error',error) FROM coverage ORDER BY source")?);
    state["missed"] = json!(load::<String>(
        c,
        "SELECT json_quote(session) FROM missed_sessions ORDER BY session DESC LIMIT 10"
    )?);
    state["retries"]=json!(load::<Value>(c,"SELECT json_object('key',k,'error',error,'retry',retry) FROM downloads WHERE attempts>0 ORDER BY retry LIMIT 10")?);
    state["universe"] = get(c, "universe_report", Value::Null)?;
    let book = book_at(c, crate::now())?;
    let cfg = get(c, "config", Settings::initial())?;
    state["issuers"] = json!(issuer_ciks(&cfg, &book, &state["universe"]));
    state["mapped"] = json!(book.iter().map(|m| (&m.ticker, &m.cik)).collect::<Vec<_>>());
    state["last_capture"] = get(c, "last_capture", Value::Null)?;
    state["latest_review"] = json!(c
        .query_row("SELECT max(validated) FROM reviews", [], |r| r
            .get::<_, Option<i64>>(0))
        .map_err(err)?);
    Ok(state)
}
