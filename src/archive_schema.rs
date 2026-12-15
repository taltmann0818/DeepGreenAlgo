use crate::{
    engine::{symbol, R},
    store::*,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn init(c: &Connection) -> R<()> {
    c.execute_batch("
    CREATE TABLE IF NOT EXISTS issuer_books(known INTEGER PRIMARY KEY, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS discoveries(k TEXT NOT NULL,source TEXT NOT NULL,seen INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(k,source));
    CREATE TABLE IF NOT EXISTS documents(k TEXT PRIMARY KEY, url TEXT NOT NULL,hash TEXT NOT NULL, retrieved INTEGER NOT NULL,parsed INTEGER NOT NULL,raw BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS downloads(k TEXT PRIMARY KEY, filed TEXT NOT NULL, attempts INTEGER DEFAULT 0, retry INTEGER DEFAULT 0, error TEXT);
    CREATE TABLE IF NOT EXISTS reviews(k TEXT NOT NULL, event_id TEXT NOT NULL,revision INTEGER NOT NULL,validated INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(event_id,revision));
    CREATE INDEX IF NOT EXISTS review_document ON reviews(k);
    CREATE TABLE IF NOT EXISTS coverage(source TEXT PRIMARY KEY,attempt INTEGER NOT NULL,success INTEGER,error TEXT);
    CREATE TABLE IF NOT EXISTS panels(at INTEGER PRIMARY KEY, session TEXT UNIQUE NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS samples(kind TEXT NOT NULL,symbol TEXT NOT NULL,observed INTEGER NOT NULL,received INTEGER NOT NULL,feed TEXT NOT NULL,raw TEXT NOT NULL,normalized TEXT,PRIMARY KEY(kind,symbol,feed,received,observed));
    CREATE INDEX IF NOT EXISTS sampled_time ON samples(kind,observed);
    CREATE TABLE IF NOT EXISTS measurement(k TEXT PRIMARY KEY, at INTEGER NOT NULL, state TEXT NOT NULL, body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS actions(id TEXT PRIMARY KEY, known INTEGER NOT NULL,body TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS missed_sessions(session TEXT PRIMARY KEY,detected INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS signal_history(at INTEGER PRIMARY KEY,body TEXT NOT NULL);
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
        if !cfg.ciks.contains(&m.cik)
            || !symbol(&m.ticker)
            || !m.ticker.starts_with(|c: char| c.is_ascii_uppercase())
            || m.ticker.contains("..")
            || !tickers.insert(m.ticker.clone())
            || !ids.insert(m.id())
            || out.len() >= 20
        {
            return Err(
                "Map up to 20 unique symbols to watched CIKs and distinct share classes".into(),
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
    if cfg.capture_quotes && (book.is_empty() || !cfg.archive) {
        return Err("Enable the archive and map at least one issuer before recording quotes".into());
    }
    Ok(())
}
pub fn save_settings(c: &mut Connection, cfg: &Settings, t: i64) -> R<()> {
    let tx = c.transaction().map_err(err)?;
    let book = members(cfg)?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT body FROM issuer_books ORDER BY known DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    let body = serde_json::to_string(&book).map_err(err)?;
    if previous.as_deref() != Some(&body) {
        tx.execute("INSERT INTO issuer_books VALUES(?1,?2)", params![t, body])
            .map_err(err)?;
    }
    tx.execute(
        "DELETE FROM downloads WHERE substr(k,1,10) NOT IN (SELECT value FROM json_each(?1))",
        [json!(cfg.ciks).to_string()],
    )
    .map_err(err)?;
    if cfg.capture_quotes && !get(&tx, "config", Settings::initial())?.capture_quotes {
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
    state["last_capture"] = get(c, "last_capture", Value::Null)?;
    state["latest_review"] = json!(c
        .query_row("SELECT max(validated) FROM reviews", [], |r| r
            .get::<_, Option<i64>>(0))
        .map_err(err)?);
    Ok(state)
}
