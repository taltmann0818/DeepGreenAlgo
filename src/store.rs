use crate::engine::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;

pub fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub model: String,
    pub contact: String,
    pub ciks: Vec<String>,
    pub edgar: bool,
    pub agent: bool,
    pub inbox: bool,
    pub alpaca: bool,
    pub indicative: bool,
    #[serde(default)]
    pub automation: bool,
}
impl Settings {
    pub fn initial() -> Self {
        Self {
            model: "qwen3:4b".into(),
            ..Self::default()
        }
    }
    pub fn validate(&self) -> R<()> {
        if self.automation && !self.alpaca {
            return Err("Turn on Alpaca sync to allow scheduled paper orders".into());
        }
        if self.model.is_empty()
            || self.model.len() > 96
            || self.model.to_lowercase().contains("cloud")
            || !self
                .model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b":_.-/".contains(&c))
        {
            return Err("Choose a local Ollama model tag".into());
        }
        if self.ciks.len() > 20
            || self
                .ciks
                .iter()
                .any(|s| s.len() != 10 || !s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err("Use up to 20 ten-digit SEC CIKs".into());
        }
        if self.contact.len() > 120
            || !self
                .contact
                .bytes()
                .all(|b| b.is_ascii_graphic() || b == b' ')
            || (self.edgar
                && ((!self.contact.contains('@')
                    && crate::environment::get(crate::environment::SEC).is_none())
                    || self.ciks.is_empty()))
        {
            return Err(
                "SEC polling needs an identifying contact email and at least one CIK".into(),
            );
        }
        Ok(())
    }
}
pub struct Store {
    pub conn: Connection,
    pub demo: bool,
}
pub fn audit(c: &Connection, t: i64, k: &str, s: &str) -> R<()> {
    c.execute(
        "INSERT INTO log(t,kind,detail) VALUES(?1,?2,?3)",
        params![t, k, s],
    )
    .map_err(err)?;
    Ok(())
}
pub fn put(c: &Connection, k: &str, v: &impl Serialize) -> R<()> {
    c.execute(
        "INSERT OR REPLACE INTO kv(k,v) VALUES (?1,?2)",
        params![k, serde_json::to_string(v).map_err(err)?],
    )
    .map_err(err)?;
    Ok(())
}
pub fn get<T: serde::de::DeserializeOwned>(c: &Connection, k: &str, fallback: T) -> R<T> {
    let s: Option<String> = c
        .query_row("SELECT v FROM kv WHERE k=?1", [k], |r| r.get(0))
        .optional()
        .map_err(err)?;
    match s {
        Some(x) => serde_json::from_str(&x).map_err(err),
        None => Ok(fallback),
    }
}
pub fn load<T: serde::de::DeserializeOwned>(c: &Connection, sql: &str) -> R<Vec<T>> {
    let mut q = c.prepare(sql).map_err(err)?;
    let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
    rows.map(|s| serde_json::from_str(&s.map_err(err)?).map_err(err))
        .collect()
}
fn insert(c: &Connection, table: &str, key: &str, v: &impl Serialize) -> R<usize> {
    let s = serde_json::to_string(v).map_err(err)?;
    let old: Option<String> = c
        .query_row(&format!("SELECT v FROM {table} WHERE k=?1"), [key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)?;
    if let Some(prev) = old {
        if s == prev {
            return Ok(0);
        }
        return Err(format!("Conflicting immutable record {key}"));
    }
    c.execute(
        &format!("INSERT INTO {table}(k,v) VALUES(?1,?2)"),
        params![key, s],
    )
    .map_err(err)
}
impl Store {
    pub fn open(file: &Path, demo: bool) -> R<Self> {
        let conn = Connection::open(file).map_err(err)?;
        conn.busy_timeout(std::time::Duration::from_secs(6))
            .map_err(err)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
 CREATE TABLE IF NOT EXISTS kv(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS equity_history(t INTEGER PRIMARY KEY,cash INTEGER NOT NULL,equity INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS orders(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS fills(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS intents(cid TEXT PRIMARY KEY,at INTEGER NOT NULL,body TEXT NOT NULL,terminal INTEGER NOT NULL);
 CREATE TABLE IF NOT EXISTS obs(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS labels(k TEXT PRIMARY KEY,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS log(id INTEGER PRIMARY KEY,t INTEGER NOT NULL,kind TEXT NOT NULL,detail TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS filings(k TEXT PRIMARY KEY,t INTEGER NOT NULL,v TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS briefs(id INTEGER PRIMARY KEY,t INTEGER NOT NULL,v TEXT NOT NULL);").map_err(err)?;
        Ok(Self { conn, demo })
    }
    pub fn config(&self) -> R<Settings> {
        let c: Settings = get(&self.conn, "config", Settings::initial())?;
        c.validate()?;
        Ok(c)
    }
    pub fn data(&self) -> R<Batch> {
        Ok(Batch {
            rows: load(&self.conn, "SELECT v FROM obs")?,
            outcomes: load(&self.conn, "SELECT v FROM labels")?,
        })
    }
    pub fn filings(&self) -> R<Vec<Value>> {
        load(
            &self.conn,
            "SELECT v FROM filings ORDER BY t DESC,k DESC LIMIT 60",
        )
    }
    pub fn save_batch(&mut self, data: Batch, t: i64) -> R<usize> {
        if data.rows.len() + data.outcomes.len() > 15_000
            || data.rows.is_empty() && data.outcomes.is_empty()
        {
            return Err("Import 1 to 15,000 observations or outcomes".into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        let mut n = 0;
        for row in data.rows {
            row.validate(t)?;
            if !self.demo && row.option.as_ref().is_some_and(|q| q.feed == "synthetic") {
                return Err("Use the sample workspace for synthetic options".into());
            }
            n += insert(&tx, "obs", &row.key(), &row)?;
        }
        for y in data.outcomes {
            let key = id(&y.ticker, y.at);
            let found: bool = tx
                .query_row("SELECT EXISTS(SELECT 1 FROM obs WHERE k=?1)", [&key], |r| {
                    r.get(0)
                })
                .map_err(err)?;
            if !found
                || y.known <= y.at
                || y.known > t
                || !y.excess_bps.is_finite()
                || y.excess_bps.abs() > 1e7
            {
                return Err(format!("Unmatched or invalid realized outcome {key}"));
            }
            n += insert(&tx, "labels", &key, &y)?;
        }
        if n > 0 {
            audit(&tx, t, "Import", &format!("Added {n} records"))?;
        }
        tx.commit().map_err(err)?;
        Ok(n)
    }
    pub fn book(&self) -> R<Book> {
        get(&self.conn, "book", Book::default())
    }
    pub fn action_pause(&mut self, t: i64, halt: bool) -> R<()> {
        let tx = self.conn.transaction().map_err(err)?;
        let mut b: Book = get(&tx, "book", Book::default())?;
        b.halted = halt;
        put(&tx, "book", &b)?;
        audit(
            &tx,
            t,
            "Risk",
            if halt {
                "Manual pause"
            } else {
                "Manual pause released. Loss limits remain active."
            },
        )?;
        tx.commit().map_err(err)
    }
    pub fn logs(&self) -> R<Vec<Value>> {
        let mut q = self
            .conn
            .prepare("SELECT t,kind,detail FROM log ORDER BY id DESC LIMIT 60")
            .map_err(err)?;
        let it=q.query_map([],|r|Ok(json!({"at":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,"detail":r.get::<_,String>(2)?}))).map_err(err)?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(err)
    }
    pub fn snapshot(&self, t: i64) -> R<Value> {
        let data = self.data()?;
        let book = self.book()?;
        let config = self.config()?;
        let mut rankings = vec![];
        for row in current(&data.rows, t).values() {
            rankings.push(json!({"row":row,"key":row.key(),"score":row.score(),"gate":gate(row,&book,t,self.demo,config.indicative)}));
        }
        rankings.sort_by(|a, b| {
            b["score"]
                .as_f64()
                .unwrap()
                .total_cmp(&a["score"].as_f64().unwrap())
        });
        let briefs: Vec<Value> =
            load(&self.conn, "SELECT v FROM briefs ORDER BY id DESC LIMIT 14")?;
        Ok(json!({
            "at":t,
            "demo":self.demo,
            "book":book,
            "budget":budget(&book),
            "paper":get(&self.conn,"paper",Value::Null)?,
            "paper_error":get(&self.conn,"paper_error",String::new())?,
            "rankings":rankings,
            "research":research(&data,t),
            "filings":self.filings()?,
            "briefs":briefs,
            "log":self.logs()?,
            "config":config,
            "last_sec":get(&self.conn,"last_sec",0i64)?,
            "last_scan":get(&self.conn,"last_scan",0i64)?
        }))
    }
}
