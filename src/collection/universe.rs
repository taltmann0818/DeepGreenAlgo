//! Resolve the forecast screen independently of model availability and paper orders.
use crate::{
    archive_schema::{self, Member},
    calendar::et_date,
    engine::R,
    environment, ingest, now,
    signals::{self, Selection},
    store::*,
    App,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize, Deserialize)]
struct Directory {
    source: String,
    at: i64,
    entries: BTreeMap<String, BTreeSet<String>>,
    #[serde(default)]
    history: BTreeMap<String, BTreeSet<String>>,
}

fn canonical(ticker: &str) -> String {
    ticker.trim().to_ascii_uppercase().replace('.', "-")
}

impl Directory {
    fn add(&mut self, symbol: &Value, cik: &Value) {
        let Some(ticker) = symbol.as_str() else {
            return;
        };
        let Some(number) = cik.as_u64().or_else(|| {
            let s = cik.as_str()?;
            (s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
        }) else {
            return;
        };
        if !(1..=9_999_999_999).contains(&number) || ticker.trim().is_empty() {
            return;
        }
        self.entries
            .entry(canonical(ticker))
            .or_default()
            .insert(format!("{number:010}"));
    }

    fn finish(mut self, source: &str) -> R<Self> {
        if self.entries.is_empty() {
            return Err(format!("{source} returned no ticker associations"));
        }
        self.source = source.to_string();
        self.at = now();
        Ok(self)
    }
}

fn sec_directory(data: &Value) -> R<Directory> {
    let mut dir = Directory::default();
    for row in data
        .as_object()
        .ok_or("Invalid SEC ticker directory")?
        .values()
    {
        dir.add(&row["ticker"], &row["cik_str"]);
    }
    dir.finish("SEC")
}

fn massive_directory(mut fetch: impl FnMut(&str) -> R<Value>) -> R<Directory> {
    let mut dir = Directory::default();
    let endpoint = "/v3/reference/tickers";
    let mut path = format!("{endpoint}?market=stocks&active=true&limit=1000&sort=ticker&order=asc");
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(path.clone()) || seen.len() > 100 {
            return Err("Massive ticker pagination did not terminate".into());
        }
        let data = fetch(&path)?;
        for row in data["results"]
            .as_array()
            .ok_or("Missing Massive ticker results")?
        {
            dir.add(&row["ticker"], &row["cik"]);
        }
        match ingest::next_page(&data, endpoint)? {
            None => break,
            Some(next) => path = next,
        }
    }
    dir.finish("Massive")
}

fn download_directory(cfg: &Settings) -> R<Directory> {
    if environment::get(environment::SEC).is_some() || cfg.contact.contains('@') {
        let result = ingest::sec_bytes("https://www.sec.gov/files/company_tickers.json", cfg)
            .and_then(|raw| sec_directory(&serde_json::from_slice(&raw).map_err(err)?));
        if result.is_ok() || !cfg.massive_filings {
            return result;
        }
    }
    if cfg.massive_filings {
        // Space the public directory pages within the Basic allowance. No
        // SQLite lock is held while fetching or waiting for the next page.
        let mut last: Option<std::time::Instant> = None;
        return massive_directory(|path| {
            if let Some(start) = last {
                std::thread::sleep(
                    std::time::Duration::from_millis(12_200).saturating_sub(start.elapsed()),
                );
            }
            last = Some(std::time::Instant::now());
            match signals::massive_get(path) {
                Err(e) if e.contains("429") => {
                    std::thread::sleep(std::time::Duration::from_secs(91));
                    last = Some(std::time::Instant::now());
                    signals::massive_get(path)
                }
                other => other,
            }
        });
    }
    Err("Provide an SEC contact or a Massive key to resolve forecast symbols".into())
}

// An old symbol can identify a filing stream without identifying a current
// security. Never let this fallback enter a trading book or the market panel.
fn supplement(
    dir: &mut Directory,
    selected: &Selection,
    cfg: &Settings,
    mut fetch: impl FnMut(&str) -> R<Value>,
) -> R<()> {
    if !cfg.massive_filings {
        return Ok(());
    }
    let manual = archive_schema::members(cfg)?;
    let end = et_date(dir.at);
    let start = end - chrono::Duration::days(365);
    let mut attempted = 0;
    for ticker in &selected.syms {
        let key = canonical(ticker);
        if dir.entries.contains_key(&key)
            || dir.history.contains_key(&key)
            || manual.iter().any(|m| &m.ticker == ticker)
        {
            continue;
        }
        // Bound requests per pass. Remaining misses resume on the next check.
        if attempted >= 4 {
            break;
        }
        attempted += 1;
        let path=format!("/stocks/filings/vX/index?ticker={ticker}&filing_date.gte={start}&filing_date.lte={end}&limit=1000&sort=filing_date.desc");
        let page = fetch(&path)?;
        let mut matches = Directory::default();
        // An incomplete page cannot establish a unique issuer.
        if page["next_url"].is_null() {
            for item in page["results"].as_array().ok_or("Missing filing results")? {
                if item["ticker"] == *ticker
                    && item["accession_number"]
                        .as_str()
                        .is_some_and(ingest::accession)
                {
                    matches.add(&item["ticker"], &item["cik"]);
                }
            }
        }
        dir.history.insert(
            key.clone(),
            matches.entries.remove(&key).unwrap_or_default(),
        );
    }
    Ok(())
}

fn refresh_history(dir: &mut Directory, selected: &Selection, cfg: &Settings) -> R<()> {
    let mut previous = if dir.source == "Massive" { dir.at } else { 0 };
    supplement(dir, selected, cfg, |path| {
        let wait = (previous + 13 - now()).clamp(0, 13);
        std::thread::sleep(std::time::Duration::from_secs(wait as u64));
        previous = now();
        signals::massive_get(path)
    })
}

fn resolve(
    selection: &Selection,
    directory: &Directory,
    cfg: &Settings,
) -> R<(Vec<Member>, Value)> {
    let overrides = archive_schema::members(cfg)?;
    let mut matched = Vec::new();
    let mut missing = Vec::new();
    let mut ambiguous = Vec::new();
    let mut manual = Vec::new();
    let mut filing_only = BTreeMap::new();
    for ticker in &selection.syms {
        let key = canonical(ticker);
        let entry = directory.entries.get(&key);
        let reviewed = overrides.iter().any(|m| m.ticker == *ticker);
        if reviewed {
            manual.push(ticker);
        }
        // Keep the automatic match even when manually overridden so removing
        // the override restores the public identifier without another download.
        match entry {
            Some(ids) if ids.len() == 1 => {
                matched.push(Member {
                    ticker: ticker.clone(),
                    cik: ids.first().unwrap().clone(),
                    class: format!("auto-{ticker}"),
                    sector: signals::sector_for_symbol(
                        ticker,
                        selection.asset_names.get(ticker).map(String::as_str),
                    ),
                    size: String::new(),
                    aliases: String::new(),
                    subsidiaries: String::new(),
                });
            }
            _ if reviewed => (),
            Some(_) => ambiguous.push(ticker),
            None if !cfg.massive_filings => missing.push(ticker),
            None => match directory.history.get(&key) {
                Some(ids) if ids.len() == 1 => {
                    filing_only.insert(ticker, ids.first().unwrap());
                }
                Some(ids) if !ids.is_empty() => ambiguous.push(ticker),
                _ => missing.push(ticker),
            },
        }
    }
    matched.sort_by(|a, b| a.ticker.cmp(&b.ticker));
    let report = json!({"selected":selection.syms.len(), "selected_at":selection.at,
        "resolved":selection.syms.len()-missing.len()-ambiguous.len(),"source":directory.source,
        "directory_at":directory.at,"filing_only":filing_only,"missing":missing,"ambiguous":ambiguous,"overrides":manual});
    Ok((matched, report))
}

fn install(
    c: &mut Connection,
    cfg: &Settings,
    selected: &Selection,
    directory: &Directory,
    t: i64,
) -> R<()> {
    let (members, report) = resolve(selected, directory, cfg)?;
    let tx = c.transaction().map_err(err)?;
    let current = get(&tx, "config", Settings::initial())?;
    if !current.edgar
        || !current.follow_watchlist
        || selected.watchlist != current.watchlist
        || current.massive_filings != cfg.massive_filings
        || current.issuer_book != cfg.issuer_book
    {
        return Err(
            "Collection settings changed during issuer discovery. Retrying on the next check."
                .into(),
        );
    }
    put(&tx, "auto_members", &members)?;
    put(&tx, "universe_report", &report)?;
    archive_schema::publish(&tx, &current, t)?;
    tx.commit().map_err(err)
}

pub fn refresh(app: &App, cfg: &Settings) -> R<()> {
    let t = now();
    let cache: Option<Directory> = get(&app.db()?.conn, "ticker_directory", None)?;
    let mut dir = match cache.filter(|d| d.at <= t && et_date(d.at) == et_date(t)) {
        Some(dir) => dir,
        None => download_directory(cfg)?,
    };
    // Prefer the actual live run, including names with no bars or scores.
    // With forecasting off, run just the same discovery screen once an hour.
    let cached: Option<Selection> = get(&app.db()?.conn, "forecast_selection", None)?;
    let selection = match cached
        .filter(|s| s.watchlist == cfg.watchlist && s.at <= now() && now() - s.at < 3600)
    {
        Some(s) => s,
        None => {
            let screen = signals::select_watchlist(&cfg.watchlist, &mut |_, _, _, _| {});
            let db = app.db()?;
            let latest: Option<Selection> = get(&db.conn, "forecast_selection", None)?;
            if let Some(s) = latest.filter(|s| s.watchlist == cfg.watchlist && s.at >= t) {
                s
            } else {
                put(&db.conn, "forecast_selection", &screen)?;
                screen
            }
        }
    };
    let history = refresh_history(&mut dir, &selection, cfg);
    // Book versions have second precision. Do not overwrite a manual edit
    // committed in this second when the directory was already cached.
    let same_second: bool = app
        .db()?
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM issuer_books WHERE known=?1)",
            [now()],
            |r| r.get(0),
        )
        .map_err(err)?;
    if same_second {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    let mut db = app.db()?;
    put(&db.conn, "ticker_directory", &dir)?;
    install(&mut db.conn, cfg, &selection, &dir, now())?;
    history
}

/// Read-only smoke test, independent of a workspace and an EDGAR backfill.
pub fn check(list: &str) -> R<()> {
    let mut cfg = Settings {
        watchlist: list
            .split(',')
            .map(|s| s.trim().to_ascii_uppercase())
            .collect(),
        ..Settings::initial()
    };
    cfg.validate()?;
    cfg.massive_filings = environment::get(environment::MASSIVE).is_some();
    let mut directory = download_directory(&cfg)?;
    let selected = signals::select_watchlist(&cfg.watchlist, &mut |_, _, _, _| {});
    refresh_history(&mut directory, &selected, &cfg)?;
    let (members, report) = resolve(&selected, &directory, &cfg)?;
    let ciks = archive_schema::issuer_ciks(&cfg, &members, &report);
    println!(
        "{} · {} of {} forecast symbols · {} unique CIKs · {} mapped securities",
        directory.source,
        report["resolved"],
        selected.syms.len(),
        ciks.len(),
        members.len()
    );
    if report["filing_only"] != json!({}) {
        println!("Filing history only · {}", report["filing_only"]);
    }
    if report["resolved"] != selected.syms.len() {
        println!(
            "Missing {} · ambiguous {}",
            report["missing"], report["ambiguous"]
        );
    }
    if ciks.is_empty() {
        return Err("No forecast symbols resolved".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_schema::{book_at, issuer_ciks, save_settings, status};
    use std::path::Path;

    fn config() -> Settings {
        Settings {
            edgar: true,
            archive: true,
            capture_quotes: true,
            contact: "Test operator test@example.org".into(),
            ..Settings::initial()
        }
    }

    #[test]
    fn automatic_matching_handles_classes_and_ambiguous_tickers() -> R<()> {
        let dir = sec_directory(&json!({
            "0":{"ticker":"BRK-B","cik_str":1067983},
            "1":{"ticker":"GOOG","cik_str":"0001652044"},
            "2":{"ticker":"GOOGL","cik_str":1652044},
            "3":{"ticker":"CONFLICT","cik_str":1},
            "4":{"ticker":"CONFLICT","cik_str":2},
            "5":{"ticker":"UNKNOWN","cik_str":0},
            "6":{"ticker":"MSFT","cik_str":"-1"}
        }))?;
        let list = [
            "GOOG", "BRK.B", "GOOGL", "GOOG", "CONFLICT", "UNKNOWN", "MSFT",
        ]
        .map(String::from);
        let selected = signals::select_watchlist(&list, &mut |_, _, _, _| {});
        let cfg = config();
        let (book, report) = resolve(&selected, &dir, &cfg)?;
        assert_eq!(book[0].ticker, "BRK.B");
        assert_eq!(book[0].cik, "0001067983");
        assert_ne!(book[1].id(), book[2].id());
        assert_eq!(
            issuer_ciks(&cfg, &book, &report),
            ["0001067983", "0001652044"]
        );
        assert_eq!(report["selected"], 6);
        assert_eq!(report["resolved"], 3);
        assert_eq!(report["missing"], json!(["MSFT", "UNKNOWN"]));
        assert_eq!(report["ambiguous"], json!(["CONFLICT"]));
        assert!(sec_directory(&json!({})).is_err());
        Ok(())
    }

    #[test]
    fn unique_recent_filings_resolve_only_for_discovery() -> R<()> {
        let mut dir = sec_directory(&json!({"0":{"ticker":"ABC","cik_str":7}}))?;
        let cfg = Settings {
            watchlist: vec![
                "ABC".into(),
                "OLD".into(),
                "REUSED".into(),
                "PARTIAL".into(),
            ],
            massive_filings: true,
            ..config()
        };
        let selected = signals::select_watchlist(&cfg.watchlist, &mut |_, _, _, _| {});
        let filing = |ticker: &str, cik: &str| json!({"ticker":ticker,"cik":cik,"accession_number":"0000000009-26-000123"});
        supplement(&mut dir, &selected, &cfg, |p| {
            if p.contains("ticker=OLD&") {
                Ok(json!({"results":[filing("OLD","9"),filing("DIFFERENT","1")]}))
            } else if p.contains("ticker=REUSED&") {
                Ok(json!({"results":[filing("REUSED","11"),filing("REUSED","12")]}))
            } else if p.contains("ticker=PARTIAL&") {
                Ok(json!({"next_url":"more","results":[filing("PARTIAL","17")]}))
            } else {
                panic!("Active ticker should not need historical discovery")
            }
        })?;
        supplement(&mut dir, &selected, &cfg, |_| {
            panic!("Use the daily lookup cache")
        })?;
        let mut db = Store::open(Path::new(":memory:"), false)?;
        save_settings(&mut db.conn, &cfg, now() - 1)?;
        install(&mut db.conn, &cfg, &selected, &dir, now())?;
        let state = status(&db.conn)?;
        assert_eq!(state["issuers"], json!(["0000000007", "0000000009"]));
        assert_eq!(state["mapped"], json!([["ABC", "0000000007"]]));
        assert_eq!(
            state["universe"]["filing_only"],
            json!({"OLD":"0000000009"})
        );
        assert_eq!(state["universe"]["ambiguous"], json!(["REUSED"]));
        assert_eq!(state["universe"]["missing"], json!(["PARTIAL"]));
        Ok(())
    }

    #[test]
    fn massive_directory_is_complete_or_rejected() -> R<()> {
        let page = json!({"results":[{"ticker":"ABC","cik":"7"}],"next_url":"https://api.massive.com/v3/reference/tickers?cursor=abc"});
        let dir = massive_directory(|p| {
            if p.ends_with("cursor=abc") {
                Ok(json!({"results":[{"ticker":"DEF","cik":"0000000111"}]}))
            } else {
                Ok(page.clone())
            }
        })?;
        assert_eq!(dir.entries.len(), 2);
        assert!(massive_directory(|_| Ok(page.clone())).is_err());
        assert!(massive_directory(|_| Ok(
            json!({"results":[],"next_url":"https://example.com/v3/reference/tickers?cursor=x"})
        ))
        .is_err());
        Ok(())
    }

    #[test]
    fn entire_saved_forecast_screen_reaches_collection_without_manual_ciks() -> R<()> {
        let cfg = config();
        cfg.validate()?;
        assert!(cfg.follow_watchlist && cfg.ciks.is_empty() && !cfg.autopilot);
        let legacy = serde_json::to_value(&cfg).map_err(err)?;
        let mut legacy = legacy.as_object().unwrap().clone();
        legacy.remove("follow_watchlist");
        assert!(
            serde_json::from_value::<Settings>(Value::Object(legacy))
                .map_err(err)?
                .follow_watchlist
        );
        let root = std::env::temp_dir().join(format!(
            "deepgreen-universe-{}-{}",
            std::process::id(),
            now()
        ));
        std::fs::create_dir_all(&root).map_err(err)?;
        let app = App::new(root.clone(), false)?;
        let mut dir = Directory::default();
        let mut selected = Selection {
            watchlist: cfg.watchlist.clone(),
            at: now(),
            syms: vec![],
            asset_names: BTreeMap::new(),
            use_universe: true,
        };
        for n in 0..150u8 {
            let ticker = format!("X{}{}", (b'A' + n / 26) as char, (b'A' + n % 26) as char);
            dir.add(&json!(ticker), &json!(n + 1));
            selected.syms.push(ticker);
        }
        let dir = dir.finish("SEC")?;
        {
            let mut db = app.db()?;
            save_settings(&mut db.conn, &cfg, now() - 10)?;
            put(&db.conn, "forecast_selection", &selected)?;
            put(&db.conn, "ticker_directory", &dir)?;
        }
        refresh(&app, &cfg)?;
        refresh(&app, &cfg)?;
        drop(app);
        let restored = Store::open(&root.join("deepgreen.sqlite3"), false)?;
        assert!(restored.config()?.ciks.is_empty());
        let s = status(&restored.conn)?;
        assert_eq!(s["universe"]["resolved"], 150);
        assert_eq!(s["issuers"].as_array().unwrap().len(), 150);
        assert_eq!(s["mapped"].as_array().unwrap().len(), 150);
        assert_eq!(
            restored
                .conn
                .query_row("SELECT count(*) FROM issuer_books", [], |r| r
                    .get::<_, i64>(0))
                .map_err(err)?,
            1
        );
        drop(restored);
        std::fs::remove_dir_all(root).map_err(err)?;
        Ok(())
    }

    #[test]
    fn settings_changes_preserve_historical_mapping_and_reject_stale_results() -> R<()> {
        let mut db = Store::open(Path::new(":memory:"), false)?;
        let t = now() - 100;
        let mut cfg = config();
        cfg.watchlist = vec!["AAPL".into(), "MSFT".into()];
        let screen = signals::select_watchlist(&cfg.watchlist, &mut |_, _, _, _| {});
        let dir = sec_directory(
            &json!({"0":{"ticker":"AAPL","cik_str":320193},"1":{"ticker":"MSFT","cik_str":789019}}),
        )?;
        save_settings(&mut db.conn, &cfg, t)?;
        install(&mut db.conn, &cfg, &screen, &dir, t + 1)?;
        let initial = book_at(&db.conn, t + 1)?;
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].sector, "Technology");
        assert!(book_at(&db.conn, t)?.is_empty());
        cfg.issuer_book = "320193 | AAPL | Technology | Large | common".into();
        cfg.validate()?;
        save_settings(&mut db.conn, &cfg, t + 2)?;
        assert_eq!(book_at(&db.conn, t + 2)?[0].size, "Large");
        cfg.issuer_book.clear();
        save_settings(&mut db.conn, &cfg, t + 3)?;
        assert_eq!(book_at(&db.conn, t + 3)?, initial);
        cfg.watchlist = vec!["MSFT".into()];
        save_settings(&mut db.conn, &cfg, t + 4)?;
        assert!(install(&mut db.conn, &cfg, &screen, &dir, t + 5).is_err());
        let screen = signals::select_watchlist(&cfg.watchlist, &mut |_, _, _, _| {});
        install(&mut db.conn, &cfg, &screen, &dir, t + 6)?;
        assert_eq!(book_at(&db.conn, t + 6)?.len(), 1);
        assert_eq!(book_at(&db.conn, t + 1)?, initial);
        cfg.follow_watchlist = false;
        assert!(cfg.validate().is_err());
        cfg.issuer_book = "320193 | AAPL".into();
        cfg.validate()?;
        save_settings(&mut db.conn, &cfg, t + 7)?;
        assert_eq!(book_at(&db.conn, t + 7)?[0].ticker, "AAPL");
        assert!(status(&db.conn)?["universe"].is_null());

        // Section 3 issuer_map records effective intervals and mapping sources without future leakage.
        let mut ds_early = crate::backtest::BacktestDataset {
            decisions: vec![crate::backtest::HistoricalObservation {
                ticker: "AAPL".into(),
                issuer_id: Some("0000320193:common".into()),
                at: t + 2,
                event_at: None,
                evidence: None,
                verified: Some(true),
                signals: Some([Some(0.2), None, None, None, None, None]),
                sector: None,
                mkt_cap_usd: None,
                adv20: None,
                realized_vol: None,
                models: BTreeMap::new(),
                spot_close: None,
                spot_at: None,
                option: None,
                matter_ids: vec![],
            }],
            ..Default::default()
        };
        crate::archive::extend_replay(&db.conn, &mut ds_early, t + 2)?;
        assert!(ds_early.issuer_map.iter().any(|m| {
            m.ticker == "AAPL"
                && m.mapping_source.as_deref() == Some("manual_override")
                && m.size_group.as_deref() == Some("Large")
                && m.effective_to.is_none()
        }));
        Ok(())
    }
}
