//! Read-only Alpaca capture. Quotes are archived before scoring or screening.
use crate::{
    alpaca::{Api, Paper},
    archive,
    archive_schema::{self, Member},
    backtest::{self, HistoricalOptionQuote, HistoricalStockQuote},
    calendar::{et_date, et_seconds_since_midnight, utc_from_et, SessionCalendar},
    engine::{id, parse_date, Outcome, Row, R},
    now,
    signals::OptionCandidateInput,
    sources,
    store::*,
    App,
};
use chrono::{DateTime, Duration};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn pages(api: &impl Api, path: &str, mut visit: impl FnMut(&Value) -> R<()>) -> R<()> {
    let mut route = path.to_string();
    let mut seen = BTreeSet::new();
    loop {
        let v = api.send(&route, None)?;
        visit(&v)?;
        if v["next_page_token"].is_null() {
            return Ok(());
        }
        let token = v["next_page_token"].as_str().ok_or("Invalid Alpaca page")?;
        if token.is_empty()
            || token.len() > 4096
            || !seen.insert(token.to_string())
            || seen.len() > 1000
        {
            return Err("Invalid or repeated Alpaca page".into());
        }
        route = format!("{path}&page_token={}", sources::encode(token));
    }
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|x| x.is_finite() && x.abs() < 1e10)
}
fn cents(v: &Value) -> Option<i64> {
    number(v)
        .filter(|p| *p >= 0.)
        .map(|p| (p * 100.).round() as i64)
}
fn stamp(v: &Value, received: i64) -> Option<i64> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.timestamp())
        .filter(|&t| t > 0 && t <= received)
}
fn feed(indicative: bool) -> &'static str {
    if indicative {
        "indicative"
    } else {
        "opra"
    }
}
struct Chain {
    contracts: BTreeMap<String, Value>,
    snapshots: BTreeMap<String, Value>,
    received: i64,
}
fn chain(api: &impl Api, sym: &str, t: i64, indicative: bool, min_days: i64) -> R<Chain> {
    let date = et_date(t);
    let window = format!(
        "expiration_date_gte={}&expiration_date_lte={}&limit=1000",
        date + Duration::days(min_days),
        date + Duration::days(60)
    );
    let mut contracts = BTreeMap::new();
    pages(api,&format!("/v2/options/contracts?underlying_symbols={sym}&status=active&show_deliverables=true&{window}"),|v|{
        for c in v["option_contracts"].as_array().ok_or("Missing contracts")?{
            contracts.insert(c["symbol"].as_str().ok_or("Missing contract symbol")?.to_owned(),c.clone());
        }
        Ok(())
    }).map_err(|e| format!("Contract metadata · {e}"))?;
    let mut snapshots = BTreeMap::new();
    if !contracts.is_empty() {
        pages(
            api,
            &format!(
                "/v1beta1/options/snapshots/{sym}?feed={}&{window}",
                feed(indicative)
            ),
            |v| {
                for (k, s) in v["snapshots"].as_object().ok_or("Missing snapshots")? {
                    snapshots.insert(k.clone(), s.clone());
                }
                Ok(())
            },
        ).map_err(|e| format!("{} snapshots · {e}", feed(indicative)))?;
    }
    Ok(Chain {
        contracts,
        snapshots,
        received: now(),
    })
}
fn normalize(
    sym: &str,
    occ: &str,
    meta: &Value,
    snap: &Value,
    received: i64,
    indicative: bool,
) -> Option<HistoricalOptionQuote> {
    let q = &snap["latestQuote"];
    let expiry = meta["expiration_date"].as_str()?;
    parse_date(expiry).ok()?;
    let strike = cents(&meta["strike_price"]).filter(|x| *x > 0 && *x < 100_000_000)?;
    let right = meta["type"]
        .as_str()
        .filter(|v| matches!(*v, "put" | "call"))?;
    let multiplier = number(&meta["size"]).map(|x| x as i64);
    let standard = meta["tradable"] == true
        && meta["style"] == "american"
        && meta["underlying_symbol"] == sym
        && multiplier == Some(100)
        && backtest::build_occ_symbol(sym, expiry, right, strike)
            .ok()
            .as_deref()
            == Some(occ)
        && meta["deliverables"].as_array().is_none_or(|d| {
            d.is_empty()
                || d.len() == 1 && d[0]["symbol"] == sym && number(&d[0]["amount"]) == Some(100.)
        });
    Some(HistoricalOptionQuote {
        symbol: occ.into(),
        underlying: sym.into(),
        issuer_id: None,
        expiry: expiry.into(),
        strike,
        right: right.into(),
        at: stamp(&q["t"], received)?,
        received_at: Some(received),
        bid: cents(&q["bp"])?,
        ask: cents(&q["ap"])?,
        bid_size: q["bs"].as_i64().unwrap_or(0),
        ask_size: q["as"].as_i64().unwrap_or(0),
        oi: number(&meta["open_interest"]).unwrap_or_default() as i64,
        oi_date: meta["open_interest_date"].as_str().map(String::from),
        delta: number(&snap["greeks"]["delta"]),
        iv: number(&snap["impliedVolatility"]),
        standard,
        feed: if indicative {
            "indicative".into()
        } else {
            "confirmed".into()
        },
        multiplier,
        base_net: None,
        stress_net: None,
    })
}
fn stock(sym: &str, q: &Value, received: i64) -> Option<HistoricalStockQuote> {
    let bid = number(&q["bp"])?;
    let ask = number(&q["ap"])?;
    if bid <= 0. || ask < bid {
        return None;
    }
    Some(HistoricalStockQuote {
        ticker: sym.into(),
        issuer_id: None,
        at: stamp(&q["t"], received)?,
        received_at: Some(received),
        bid,
        ask,
        close: None,
        total_return_factor: None,
    })
}
pub fn iex(q: &Value, received: i64) -> R<crate::equity::Iex> {
    let bid = cents(&q["bp"]).ok_or("Missing IEX bid")?;
    let ask = cents(&q["ap"]).ok_or("Missing IEX ask")?;
    let size = number(&q["bs"]).unwrap_or(0.).min(number(&q["as"]).unwrap_or(0.)) as i64;
    let quote_at = stamp(&q["t"], received).ok_or("Invalid IEX time")?;
    if bid <= 0 || ask <= bid || ask > 1_000_000 || size <= 0 {
        return Err("IEX quote locked, crossed or empty".into());
    }
    Ok(crate::equity::Iex { bid, ask, size, quote_at })
}
pub fn oi_current(q: &HistoricalOptionQuote, t: i64) -> bool {
    q.oi_date
        .as_deref()
        .and_then(|s| parse_date(s).ok())
        .is_some_and(|d| (0..=7).contains(&(et_date(t) - d).num_days()))
}
pub fn live_candidates(
    api: &impl Api,
    scan: &mut crate::screen::Screen,
    indicative: bool,
) -> R<Vec<OptionCandidateInput>> {
    let sym = scan.ticker.clone();
    // Equity coverage remains independent of options entitlements.
    let result = chain(api, &sym, scan.at, indicative, 30);
    if let Ok(chain) = &result {
        scan.listed = chain.contracts.len();
        scan.snapshots = chain.snapshots.len();
    }
    let spot = api.send(
        &format!("/v2/stocks/quotes/latest?symbols={sym}&feed=iex"),
        None,
    ).map_err(|e| format!("IEX quote · {e}"))?;
    // Freeze the symbol at receipt. A closed market may leave a one-sided
    // book. Retain contract coverage rather than counting this as an API failure.
    scan.at = now();
    let raw = &spot["quotes"][&sym];
    scan.spot_age_secs = stamp(&raw["t"], scan.at).map(|at| scan.at - at);
    scan.iex = iex(raw, scan.at).ok();
    let data = result?;
    let Some(underlying) = stock(&sym, raw, scan.at).filter(|q| q.bid < q.ask) else {
        let reason = if raw.is_null() {
            "Missing IEX quote"
        } else if scan.spot_age_secs.is_none() {
            "Invalid IEX time"
        } else {
            "One-sided, locked or crossed IEX"
        };
        if scan.listed > 0 {
            scan.rejected.insert(reason.into(), scan.listed);
        }
        scan.outcome = reason.into();
        return Ok(Vec::new());
    };
    let mut candidates = Vec::new();
    for (k, m) in &data.contracts {
        let Some(snap) = data.snapshots.get(k) else {
            scan.reject("Missing snapshot");
            continue;
        };
        let Some(q) = normalize(&sym, k, m, snap, data.received, indicative) else {
            scan.reject("Missing or invalid quote");
            continue;
        };
        let Some(delta) = q.delta else {
            scan.reject("Missing delta");
            continue;
        };
        scan.with_delta += 1;
        if !oi_current(&q, scan.at) {
            scan.reject("Stale or missing OI date");
            continue;
        }
        candidates.push(OptionCandidateInput {
            expiry: q.expiry,
            strike: q.strike,
            right: q.right,
            bid: q.bid,
            ask: q.ask,
            delta,
            size: q.ask_size.min(q.bid_size),
            oi: q.oi,
            standard: q.standard,
            feed: q.feed,
            quote_at: q.at,
            spot_at: underlying.at,
            spot_mid: Some((underlying.ask + underlying.bid) / 2.),
            iv: q.iv,
        });
    }
    Ok(candidates)
}
pub fn check(sym: &str) -> R<()> {
    let t = now();
    let data = Paper.send(
        &format!("/v2/stocks/quotes/latest?symbols={sym}&feed=iex"),
        None,
    )?;
    stock(sym, &data["quotes"][sym], now()).ok_or("Missing or invalid IEX quote")?;
    let chain = chain(&Paper, sym, t, true, 30)?;
    let quotes = chain
        .contracts
        .iter()
        .filter_map(|(k, m)| normalize(sym, k, m, chain.snapshots.get(k)?, chain.received, true))
        .collect::<Vec<_>>();
    println!(
        "IEX quote received · {} contracts · {} indicative quotes · {} standard with delta",
        chain.contracts.len(),
        quotes.len(),
        quotes
            .iter()
            .filter(|q| q.standard && q.delta.is_some())
            .count()
    );
    let actions = Paper.send(
        &format!(
            "/v1/corporate-actions?symbols={sym}&start={}&end={}&limit=1000",
            et_date(t) - Duration::days(90),
            et_date(t) + Duration::days(30)
        ),
        None,
    )?;
    println!(
        "Action families {}",
        actions["corporate_actions"]
            .as_object()
            .ok_or("Missing action data")?
            .len()
    );
    Ok(())
}
fn record_chain(
    c: &mut Connection,
    m: &Member,
    data: &Chain,
    indicative: bool,
) -> R<(usize, usize)> {
    let tx = c.transaction().map_err(err)?;
    let mut missing = 0;
    for (occ, contract) in &data.contracts {
        let snap = data.snapshots.get(occ).unwrap_or(&Value::Null);
        let mut q = normalize(&m.ticker, occ, contract, snap, data.received, indicative);
        if let Some(ref mut v) = q {
            v.issuer_id = Some(m.id())
        } else {
            missing += 1
        }
        tx.execute(
            "INSERT OR IGNORE INTO samples VALUES('option',?1,?2,?3,?4,?5,?6)",
            params![
                occ,
                q.as_ref().map_or(0, |v| v.at),
                data.received,
                feed(indicative),
                json!({"contract":contract,"snapshot":snap}).to_string(),
                q.map(|v| json!(v).to_string())
            ],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok((data.contracts.len(), missing))
}
fn record_stocks(c: &mut Connection, syms: &[String], quotes: &Value, received: i64) -> R<usize> {
    let tx = c.transaction().map_err(err)?;
    let mut fresh = 0;
    for s in syms {
        let raw = &quotes["quotes"][s];
        let q = stock(s, raw, received);
        if q.as_ref().is_some_and(|v| received - v.at <= 120) {
            fresh += 1
        }
        tx.execute(
            "INSERT OR IGNORE INTO samples VALUES('stock',?1,?2,?3,'iex',?4,?5)",
            params![
                s,
                q.as_ref().map_or(0, |v| v.at),
                received,
                raw.to_string(),
                q.map(|v| json!(v).to_string())
            ],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(fresh)
}

fn freeze(c: &mut Connection, book: &[Member], t: i64) -> R<()> {
    let tx = c.transaction().map_err(err)?;
    let body = json!({"at":t,"book":book,"benchmark":"SPY","sessions":3});
    if tx
        .execute(
            "INSERT OR IGNORE INTO panels VALUES(?1,?2,?3)",
            params![t, et_date(t).to_string(), body.to_string()],
        )
        .map_err(err)?
        == 0
    {
        return Ok(());
    }
    let events = archive::active(&tx, t)?;
    for m in book {
        let mut row = Row {
            ticker: m.ticker.clone(),
            at: t,
            event_at: t,
            evidence: "No verified disclosure at decision".into(),
            verified: false,
            signals: [None; 6],
            option: None,
            stock: None,
            review: None,
        };
        let mut refs = vec![];
        for e in events.iter().filter(|e| e.issuer_id == m.id()) {
            let i = backtest::family_index(&e.family).ok_or("Unknown event family")?;
            if row.signals[i].is_none() {
                if !row.verified {
                    row.event_at = e.event_at;
                    row.review = Some((e.event_id.clone(), e.revision))
                }
                row.signals[i] = e.signal;
                row.verified = true;
                refs.push(format!("{} #{}", e.event_id, e.revision));
            }
        }
        if !refs.is_empty() {
            row.evidence = refs.join(" | ")
        }
        row.validate(t)?;
        insert(&tx, "obs", &row.key(), &row)?;
        archive_schema::save_row_features(&tx, &row, Some(&m.id()), "panel-freeze/v1")?;
        tx.execute(
            "INSERT INTO measurement VALUES(?1,?2,'pending',?3)",
            params![
                row.key(),
                t,
                json!({"ticker":m.ticker,"events":refs}).to_string()
            ],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}
const WINDOW: i64 = 180;
fn price(c: &Connection, s: &str, after: i64, until: i64, t: i64) -> R<Option<(i64, f64)>> {
    c.query_row("SELECT observed,(json_extract(normalized,'$.bid')+json_extract(normalized,'$.ask'))/2
        FROM samples WHERE symbol=?1 AND kind='stock' AND observed>=?2 AND observed<=?3 AND received<=?4
        AND received-observed<=?5 AND normalized IS NOT NULL ORDER BY observed,received LIMIT 1",
        params![s,after,until,t,WINDOW],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)
}
fn measured(c: &Connection, s: &str, at: i64, t: i64) -> R<Option<Value>> {
    let Some((entry, p0)) = price(c, s, at + 1, at + WINDOW, t)? else {
        return Ok(None);
    };
    let day = SessionCalendar::default()
        .nth_trading_day_after(et_date(entry), 3)
        .ok_or("No third session")?;
    let target = utc_from_et(day.date, et_seconds_since_midnight(entry)).min(day.close_utc);
    let Some((exit, p1)) = price(c, s, target, target + WINDOW, t)? else {
        return Ok(None);
    };
    let has_action:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM actions WHERE json_extract(body,'$.issuer_or_ticker')=?1 AND json_extract(body,'$.effective_at') BETWEEN ?2 AND ?3)",params![s,entry,exit],|r|r.get(0)).map_err(err)?;
    if has_action {
        return Ok(None);
    }
    Ok(Some(
        json!({"ticker":s,"entry":entry,"exit":exit,"p0":p0,"p1":p1,"return":p1/p0-1.}),
    ))
}
fn mature(c: &mut Connection, t: i64) -> R<usize> {
    let panels: Vec<Value> = load(
        c,
        "SELECT body FROM panels WHERE at IN (SELECT at FROM measurement WHERE state='pending')",
    )?;
    let mut n = 0;
    for panel in panels {
        let at = panel["at"].as_i64().ok_or("Invalid decision clock")?;
        let exit_day = SessionCalendar::default()
            .nth_trading_day_after(et_date(at), 3)
            .ok_or("No third session")?;
        if t < utc_from_et(exit_day.date, et_seconds_since_midnight(at)) + 2 * WINDOW {
            continue;
        }
        let book: Vec<Member> = serde_json::from_value(panel["book"].clone()).map_err(err)?;
        let tx = c.transaction().map_err(err)?;
        for m in &book {
            let key = id(&m.ticker, at);
            let mut peers = book
                .iter()
                .filter(|p| {
                    p.cik != m.cik
                        && !m.sector.is_empty()
                        && !m.size.is_empty()
                        && p.sector == m.sector
                        && p.size == m.size
                })
                .map(|p| p.ticker.as_str())
                .collect::<Vec<_>>();
            if peers.len() < 2 {
                peers = if m.ticker == "SPY" {
                    vec![]
                } else {
                    vec!["SPY"]
                }
            }
            let own = measured(&tx, &m.ticker, at, t)?;
            let basket = peers
                .iter()
                .map(|s| measured(&tx, s, at, t))
                .collect::<R<Vec<_>>>()?;
            let mut state = "missing";
            if let Some(val) = own
                .as_ref()
                .filter(|_| !basket.is_empty() && basket.iter().all(Option::is_some))
            {
                let avg = basket
                    .iter()
                    .flatten()
                    .map(|p| p["return"].as_f64().unwrap())
                    .sum::<f64>()
                    / basket.len() as f64;
                let outcome = Outcome {
                    ticker: m.ticker.clone(),
                    at,
                    known: t,
                    excess_bps: (val["return"].as_f64().unwrap() - avg) * 10000.,
                };
                n += insert(&tx, "labels", &key, &outcome)?;
                state = "complete";
            }
            tx.execute("UPDATE measurement SET state=?2,body=json_set(body,'$.result',json(?3)) WHERE k=?1",params![key,state,json!({"stock":own,"peers":peers,"basket":basket,"known":t}).to_string()]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
    }
    Ok(n)
}

fn update_actions(app: &App, syms: &[String], t: i64) -> R<()> {
    let last = get(&app.db()?.conn, "action_check", 0i64)?;
    let start = (et_date(t) - Duration::days(90)).min(if last > 0 {
        et_date(last) - Duration::days(7)
    } else {
        et_date(t)
    });
    for chunk in syms.chunks(100) {
        let path = format!(
            "/v1/corporate-actions?symbols={}&start={start}&end={}&limit=1000",
            sources::encode(&chunk.join(",")),
            et_date(t) + Duration::days(30)
        );
        pages(&Paper, &path, |v| {
            let db = app.db()?;
            for (kind, items) in v["corporate_actions"]
                .as_object()
                .ok_or("Missing corporate action response")?
            {
                for x in items.as_array().ok_or("Unknown action format")? {
                    let ticker = x["symbol"]
                        .as_str()
                        .or(x["old_symbol"].as_str())
                        .or(x["initiating_symbol"].as_str())
                        .ok_or("Missing action symbol")?;
                    let date = ["ex_date", "effective_date", "process_date"]
                        .iter()
                        .find_map(|k| parse_date(x[k].as_str()?).ok())
                        .ok_or("Missing action date")?;
                    let a = backtest::CorporateAction {
                        issuer_or_ticker: ticker.into(),
                        effective_at: utc_from_et(date, 0),
                        known_at: Some(now()),
                        kind: kind.clone(),
                        factor: None,
                        note: x.to_string(),
                    };
                    db.conn
                        .execute(
                            "INSERT OR IGNORE INTO actions VALUES(?1,?2,?3)",
                            params![
                                crate::ops::digest(x.to_string().as_bytes()),
                                a.known_at,
                                json!(a).to_string()
                            ],
                        )
                        .map_err(err)?;
                }
            }
            Ok(())
        })?;
    }
    put(&app.db()?.conn, "action_check", &t)
}
const START: i64 = 10 * 3600 + 15 * 60;
// Record unattended or interrupted sessions without manufacturing observations.
pub fn detect_gaps(c: &Connection, t: i64) -> R<()> {
    let since = get(c, "coverage_since", t)?;
    let mut d = et_date(since);
    let calendar = SessionCalendar::default();
    while d <= et_date(t) {
        let deadline = utc_from_et(d, START + 300);
        if deadline > t {
            break;
        }
        if since < deadline && calendar.is_trading_day(d) {
            c.execute("INSERT OR IGNORE INTO missed_sessions SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM panels WHERE session=?1)",params![d.to_string(),t]).map_err(err)?;
        }
        d += Duration::days(1);
    }
    if et_date(since) < d {
        put(c, "coverage_since", &utc_from_et(d, 0))?
    }
    Ok(())
}
pub fn schedule(t: i64) -> Option<(i64, bool)> {
    let win = SessionCalendar::default().session(et_date(t))?;
    if t < win.open_utc || t >= win.close_utc {
        return None;
    }
    let near = (START - 120..START + 900).contains(&et_seconds_since_midnight(t));
    Some((if near { 25 } else { 300 }, near))
}
pub fn stocks(app: &App) -> R<String> {
    let cfg = app.db()?.config()?;
    if !cfg.capture_quotes || app.demo {
        return Err("Enable quote collection first".into());
    }
    let book = archive_schema::book_at(&app.db()?.conn, now())?;
    let mut syms = book
        .iter()
        .map(|m| m.ticker.clone())
        .collect::<BTreeSet<_>>();
    syms.insert("SPY".into());
    let pending: Vec<Value> = load(
        &app.db()?.conn,
        "SELECT body FROM panels WHERE at IN (SELECT at FROM measurement WHERE state='pending')",
    )?;
    for panel in pending {
        for m in serde_json::from_value::<Vec<Member>>(panel["book"].clone()).map_err(err)? {
            syms.insert(m.ticker);
        }
    }
    let syms = syms.into_iter().collect::<Vec<_>>();
    let t = now();
    let session = schedule(t);

    let mut fresh = 0;
    if session.is_some() {
        let mut failure = None;
        for chunk in syms.chunks(100) {
            let data = Paper.send(
                &format!(
                    "/v2/stocks/quotes/latest?symbols={}&feed=iex",
                    sources::encode(&chunk.join(","))
                ),
                None,
            );
            match data {
                Ok(quotes) => fresh += record_stocks(&mut app.db()?.conn, chunk, &quotes, now())?,
                Err(e) => failure = Some(e),
            }
        }
        let received = now();
        // Freeze at the actual decision time, even on an outage. Later samples
        // can supply outcomes but can never become decision inputs.
        if (START..START + 300).contains(&et_seconds_since_midnight(received)) {
            let mut db = app.db()?;
            let current = archive_schema::book_at(&db.conn, received)?;
            if !current.is_empty() && current == book {
                freeze(&mut db.conn, &book, received)?;
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        if book.is_empty() {
            return Err("Waiting for resolved forecast issuers".into());
        }
        put(
            &app.db()?.conn,
            "last_capture",
            &json!({"at":now(),"requested":syms.len(),"fresh":fresh}),
        )?;
    }
    let last = get(&app.db()?.conn, "action_check", 0i64)?;
    let mut labels = 0;
    if t - last >= 3600
        || (et_seconds_since_midnight(t) >= START + 660
            && et_seconds_since_midnight(last) < START + 660)
    {
        update_actions(app, &syms, t)?;
        labels = mature(&mut app.db()?.conn, now())?;
    }
    if session.is_some() && fresh != syms.len() {
        return Err(format!(
            "{} of {} stock quotes missing or stale",
            syms.len() - fresh,
            syms.len()
        ));
    }
    Ok(format!(
        "{fresh} fresh IEX quotes · {labels} matured returns"
    ))
}
fn fetch_pair(
    api: &impl Api,
    sym: &str,
    t: i64,
    indicative: bool,
) -> R<(Chain, Option<(Value, i64)>)> {
    let data = chain(api, sym, t, indicative, 14)?;
    let spot = api
        .send(
            &format!(
                "/v2/stocks/quotes/latest?symbols={}&feed=iex",
                sources::encode(sym)
            ),
            None,
        )
        .ok()
        .map(|v| (v, now()));
    Ok((data, spot))
}
fn record_pair(
    c: &mut Connection,
    m: &Member,
    data: &Chain,
    spot: Option<&(Value, i64)>,
    indicative: bool,
) -> R<(usize, usize)> {
    if let Some((v, rec)) = spot {
        record_stocks(c, std::slice::from_ref(&m.ticker), v, *rec)?;
    }
    record_chain(c, m, data, indicative)
}
pub fn options(app: &App) -> R<String> {
    let cfg = app.db()?.config()?;
    if !cfg.capture_quotes || app.demo {
        return Err("Enable quote collection first".into());
    }
    let mut total = 0;
    let mut missing = 0;
    let mut errors = 0;
    let book = archive_schema::book_at(&app.db()?.conn, now())?;
    if book.is_empty() {
        return Err("Waiting for resolved forecast issuers".into());
    }
    for m in book {
        if !app.db()?.config()?.capture_quotes || !schedule(now()).is_some_and(|(_, near)| near) {
            break;
        }
        // Include shorter remaining tenors for third-session exits alongside paired IEX spot.
        let result = fetch_pair(&Paper, &m.ticker, now(), cfg.indicative).and_then(|(data, spot)| {
            record_pair(
                &mut app.db()?.conn,
                &m,
                &data,
                spot.as_ref(),
                cfg.indicative,
            )
        });
        let issue = match result {
            Ok((n, gaps)) => {
                total += n;
                missing += gaps;
                if n == 0 {
                    Some("No listed contracts in window".to_string())
                } else if gaps > 0 {
                    Some(format!("{gaps} of {n} unavailable"))
                } else {
                    None
                }
            }
            Err(e) => {
                errors += 1;
                Some(e)
            }
        };
        archive_schema::mark(
            &app.db()?.conn,
            &format!("Options {}", m.ticker),
            now(),
            issue.as_deref(),
        )?;
    }
    let msg = format!("{total} contracts · {missing} missing quotes · {errors} failed chains");
    if errors > 0 {
        Err(msg)
    } else {
        Ok(msg)
    }
}

#[derive(Default, serde::Serialize)]
struct AskBuckets {
    le_9c_fits_10: usize,
    c10_to_25: usize,
    c26_to_49: usize,
    c50_to_199: usize,
    ge_200c: usize,
}

#[derive(Default, serde::Serialize)]
struct SymbolCaptureAffordability {
    passes: usize,
    entry_window: usize,
    qualified: usize,
    fits_10: usize,
    selected_passes: usize,
    selected_fits_10: usize,
    min_ask_cents: Option<i64>,
}

#[derive(Default, serde::Serialize)]
struct FeedCaptureSummary {
    feed: String,
    passes: usize,
    symbols: usize,
    total_samples: usize,
    missing_snapshot_or_quote: usize,
    exit_window_14_29_dte: usize,
    entry_window_30_60_dte: usize,
    out_of_window_dte: usize,
    iex_paired_verified: usize,
    unpaired_no_iex: usize,
    timestamp_valid: usize,
    quality_qualified: usize,
    fits_10_dollar_qualified: usize,
    fits_10_dollar_pct: f64,
    fits_10_pairs: BTreeMap<String, usize>,
    selected_symbol_side_passes: usize,
    selected_fits_10_dollar: usize,
    selected_fits_10_pct: f64,
    min_qualified_ask_cents: Option<i64>,
    ask_buckets: AskBuckets,
    rejections: BTreeMap<String, usize>,
    by_symbol: BTreeMap<String, SymbolCaptureAffordability>,
    first_at: Option<i64>,
    last_at: Option<i64>,
}

/// Cached wrapper over `capture_report` for frequent dashboard snapshots.
/// Returns in O(1) when the append-only `samples` row count and max rowid are unchanged.
pub fn cached_capture_report(c: &Connection) -> R<Value> {
    let (count, max_rowid): (i64, i64) = c
        .query_row(
            "SELECT count(*), coalesce(max(rowid), 0) FROM samples",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    if count == 0 {
        return Ok(json!({
            "opening_budget_cents": crate::engine::MAX_BUDGET,
            "reserve_cents": crate::engine::RESERVE,
            "spendable_cents": crate::engine::MAX_BUDGET - crate::engine::RESERVE,
            "max_ask_cents": (crate::engine::MAX_BUDGET - crate::engine::RESERVE) / 100,
            "by_feed": BTreeMap::<String, FeedCaptureSummary>::new(),
        }));
    }
    if let Ok(cached) = get::<Value>(c, "capture_report_cache", Value::Null) {
        if cached["count"].as_i64() == Some(count)
            && cached["max_rowid"].as_i64() == Some(max_rowid)
            && cached["report"].is_object()
        {
            return Ok(cached["report"].clone());
        }
    }
    let report = capture_report(c)?;
    let _ = put(
        c,
        "capture_report_cache",
        &json!({
            "count": count,
            "max_rowid": max_rowid,
            "report": report,
        }),
    );
    Ok(report)
}

/// Quantify prospectively captured option quotes (`samples`) strictly by feed
/// (`opra` vs `indicative`), checking timestamp freshness, 2-second IEX skew,
/// liquidity, and how many contracts fit the $10 budget ($9 spendable, ask <= $0.09).
pub fn capture_report(c: &Connection) -> R<Value> {
    let mut stock_q = c
        .prepare(
            "SELECT symbol, observed, received FROM samples
             WHERE kind='stock' AND feed='iex' AND normalized IS NOT NULL
             ORDER BY symbol, received, observed",
        )
        .map_err(err)?;
    let mut stocks_by_sym: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for row in stock_q
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(err)?
    {
        let (sym, obs, rec) = row.map_err(err)?;
        if obs > 0 && obs <= rec {
            stocks_by_sym.entry(sym).or_default().push((obs, rec));
        }
    }
    drop(stock_q);

    struct FeedAcc {
        summary: FeedCaptureSummary,
        passes: BTreeSet<(String, i64)>,
        symbols: BTreeSet<String>,
        sym_passes: BTreeMap<String, BTreeSet<i64>>,
        // (underlying, received, right) -> ((spread, delta_dist, dte_dist, strike), ask_cents)
        best_by_pass_side: BTreeMap<(String, i64, String), ((i64, i64, i64, i64), i64)>,
    }

    let mut feeds: BTreeMap<String, FeedAcc> = BTreeMap::new();
    let mut opt_q = c
        .prepare(
            "SELECT symbol, observed, received, feed, raw, normalized FROM samples
             WHERE kind='option' ORDER BY feed, received, symbol, observed",
        )
        .map_err(err)?;
    let mut rows = opt_q.query([]).map_err(err)?;

    while let Some(r) = rows.next().map_err(err)? {
        let occ: String = r.get(0).map_err(err)?;
        let observed: i64 = r.get(1).map_err(err)?;
        let received: i64 = r.get(2).map_err(err)?;
        let sample_feed: String = r.get(3).map_err(err)?;
        let raw_str: String = r.get(4).map_err(err)?;
        let norm_opt: Option<String> = r.get(5).map_err(err)?;

        let acc = feeds.entry(sample_feed.clone()).or_insert_with(|| FeedAcc {
            summary: FeedCaptureSummary {
                feed: sample_feed.clone(),
                ..Default::default()
            },
            passes: BTreeSet::new(),
            symbols: BTreeSet::new(),
            sym_passes: BTreeMap::new(),
            best_by_pass_side: BTreeMap::new(),
        });
        acc.summary.total_samples += 1;
        acc.summary.first_at = Some(
            acc.summary
                .first_at
                .map_or(received, |prev| prev.min(received)),
        );
        acc.summary.last_at = Some(
            acc.summary
                .last_at
                .map_or(received, |prev| prev.max(received)),
        );

        let Some(norm_str) = norm_opt else {
            let raw_val: Value = serde_json::from_str(&raw_str).unwrap_or(Value::Null);
            let fallback_sym = raw_val["contract"]["underlying_symbol"]
                .as_str()
                .unwrap_or("")
                .to_string();
            acc.summary.missing_snapshot_or_quote += 1;
            let reason = if raw_val["snapshot"].is_null() {
                "Missing snapshot"
            } else if raw_val["snapshot"]["latestQuote"]["t"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dt| dt.timestamp() > received)
            {
                "Future quote"
            } else {
                "Missing or invalid quote"
            };
            *acc.summary.rejections.entry(reason.into()).or_default() += 1;
            if !fallback_sym.is_empty() {
                acc.symbols.insert(fallback_sym.clone());
                acc.passes.insert((fallback_sym.clone(), received));
                acc.sym_passes
                    .entry(fallback_sym)
                    .or_default()
                    .insert(received);
            }
            continue;
        };

        let q: HistoricalOptionQuote = serde_json::from_str(&norm_str).map_err(err)?;
        acc.symbols.insert(q.underlying.clone());
        acc.passes.insert((q.underlying.clone(), received));
        acc.sym_passes
            .entry(q.underlying.clone())
            .or_default()
            .insert(received);

        let Ok(exp) = parse_date(&q.expiry) else {
            *acc.summary
                .rejections
                .entry("Invalid expiry".into())
                .or_default() += 1;
            continue;
        };
        let dte = (exp - et_date(received)).num_days();
        if (14..=29).contains(&dte) {
            acc.summary.exit_window_14_29_dte += 1;
            continue;
        }
        if !(30..=60).contains(&dte) {
            acc.summary.out_of_window_dte += 1;
            *acc.summary
                .rejections
                .entry("Maturity".into())
                .or_default() += 1;
            continue;
        }
        acc.summary.entry_window_30_60_dte += 1;
        let sym_entry = acc
            .summary
            .by_symbol
            .entry(q.underlying.clone())
            .or_default();
        sym_entry.entry_window += 1;

        let expected_norm_feed = if sample_feed == "indicative" {
            "indicative"
        } else {
            "confirmed"
        };
        if q.feed != expected_norm_feed {
            *acc.summary
                .rejections
                .entry("Feed mismatch".into())
                .or_default() += 1;
            continue;
        }
        if observed <= 0 || q.at <= 0 || q.at > received {
            *acc.summary
                .rejections
                .entry("Future quote".into())
                .or_default() += 1;
            continue;
        }
        if received - q.at > 5 {
            *acc.summary
                .rejections
                .entry("Stale option".into())
                .or_default() += 1;
            continue;
        }

        let Some(stock_samples) = stocks_by_sym.get(&q.underlying) else {
            acc.summary.unpaired_no_iex += 1;
            *acc.summary
                .rejections
                .entry("Missing IEX".into())
                .or_default() += 1;
            continue;
        };
        let fresh_stocks: Vec<(i64, i64)> = stock_samples
            .iter()
            .copied()
            .filter(|&(s_obs, s_rec)| {
                s_rec - s_obs <= 5
                    && s_rec.abs_diff(received) <= 5
                    && s_obs <= received + 2
                    && received - s_obs <= 5
            })
            .collect();
        let Some(&(s_obs, _s_rec)) = fresh_stocks
            .iter()
            .min_by_key(|&&(s_obs, s_rec)| (s_obs.abs_diff(q.at), s_rec.abs_diff(received)))
        else {
            *acc.summary
                .rejections
                .entry("Stale or missing IEX".into())
                .or_default() += 1;
            continue;
        };
        if q.at.abs_diff(s_obs) > 2 {
            *acc.summary
                .rejections
                .entry("Quote skew".into())
                .or_default() += 1;
            continue;
        }
        acc.summary.iex_paired_verified += 1;
        acc.summary.timestamp_valid += 1;

        if !q.standard || q.multiplier != Some(100) {
            *acc.summary
                .rejections
                .entry("Nonstandard".into())
                .or_default() += 1;
            continue;
        }
        if !oi_current(&q, received) || q.oi < 100 {
            *acc.summary
                .rejections
                .entry("Open interest".into())
                .or_default() += 1;
            continue;
        }
        let Some(delta) = q.delta else {
            *acc.summary
                .rejections
                .entry("Missing delta".into())
                .or_default() += 1;
            continue;
        };
        if !(0.30..=0.60).contains(&delta.abs()) || (q.right == "put") != (delta < 0.0) {
            *acc.summary.rejections.entry("Delta".into()).or_default() += 1;
            continue;
        }
        if q.bid <= 0 || q.ask <= q.bid || q.bid_size <= 0 || q.ask_size <= 0 {
            *acc.summary
                .rejections
                .entry("Empty or crossed".into())
                .or_default() += 1;
            continue;
        }
        if !crate::engine::spread_ok(q.bid, q.ask) {
            *acc.summary.rejections.entry("Spread".into()).or_default() += 1;
            continue;
        }

        acc.summary.quality_qualified += 1;
        sym_entry.qualified += 1;
        sym_entry.min_ask_cents = Some(sym_entry.min_ask_cents.map_or(q.ask, |p| p.min(q.ask)));
        acc.summary.min_qualified_ask_cents = Some(
            acc.summary
                .min_qualified_ask_cents
                .map_or(q.ask, |p| p.min(q.ask)),
        );

        match q.ask {
            a if crate::engine::fits_budget(a, crate::engine::MAX_BUDGET) => {
                acc.summary.ask_buckets.le_9c_fits_10 += 1;
                acc.summary.fits_10_dollar_qualified += 1;
                sym_entry.fits_10 += 1;
                let pair_key = format!("${:.2}/${:.2}", q.bid as f64 / 100.0, q.ask as f64 / 100.0);
                *acc.summary.fits_10_pairs.entry(pair_key).or_default() += 1;
            }
            10..=25 => acc.summary.ask_buckets.c10_to_25 += 1,
            26..=49 => acc.summary.ask_buckets.c26_to_49 += 1,
            50..=199 => acc.summary.ask_buckets.c50_to_199 += 1,
            _ => acc.summary.ask_buckets.ge_200c += 1,
        }

        // Pre-affordability deterministic ranking per (underlying, received, right)
        let delta_key = ((delta.abs() - 0.45).abs() * 10_000.0).round() as i64;
        let rank_key = (q.ask - q.bid, delta_key, (dte - 45).abs(), q.strike);
        let _ = occ;
        let pass_side = (q.underlying.clone(), received, q.right.clone());
        match acc.best_by_pass_side.get(&pass_side) {
            Some(&(prev_rank, _)) if prev_rank <= rank_key => {}
            _ => {
                acc.best_by_pass_side.insert(pass_side, (rank_key, q.ask));
            }
        }
    }

    let mut out_feeds = BTreeMap::new();
    for (feed_name, mut acc) in feeds {
        acc.summary.passes = acc.passes.len();
        acc.summary.symbols = acc.symbols.len();
        for (sym, set) in &acc.sym_passes {
            acc.summary
                .by_symbol
                .entry(sym.clone())
                .or_default()
                .passes = set.len();
        }
        for ((sym, _, _), (_, ask)) in acc.best_by_pass_side {
            acc.summary.selected_symbol_side_passes += 1;
            let sym_entry = acc.summary.by_symbol.entry(sym).or_default();
            sym_entry.selected_passes += 1;
            if crate::engine::fits_budget(ask, crate::engine::MAX_BUDGET) {
                acc.summary.selected_fits_10_dollar += 1;
                sym_entry.selected_fits_10 += 1;
            } else {
                *acc.summary
                    .rejections
                    .entry("Selected over $10 budget".into())
                    .or_default() += 1;
            }
        }
        if acc.summary.quality_qualified > 0 {
            acc.summary.fits_10_dollar_pct = (acc.summary.fits_10_dollar_qualified as f64
                / acc.summary.quality_qualified as f64)
                * 100.0;
        }
        if acc.summary.selected_symbol_side_passes > 0 {
            acc.summary.selected_fits_10_pct = (acc.summary.selected_fits_10_dollar as f64
                / acc.summary.selected_symbol_side_passes as f64)
                * 100.0;
        }
        out_feeds.insert(feed_name, acc.summary);
    }

    Ok(json!({
        "opening_budget_cents": crate::engine::MAX_BUDGET,
        "reserve_cents": crate::engine::RESERVE,
        "spendable_cents": crate::engine::MAX_BUDGET - crate::engine::RESERVE,
        "max_ask_cents": (crate::engine::MAX_BUDGET - crate::engine::RESERVE) / 100,
        "by_feed": out_feeds,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn book() -> Vec<Member> {
        archive_schema::members(&Settings {
            ciks: vec!["0000000001".into()],
            issuer_book: "1|EXM|Energy|Small".into(),
            ..Settings::initial()
        })
        .unwrap()
    }
    fn trade_time(date: &str) -> i64 {
        utc_from_et(parse_date(date).unwrap(), START)
    }
    fn iso(t: i64) -> String {
        DateTime::from_timestamp(t, 0).unwrap().to_rfc3339()
    }
    #[test]
    fn third_session_after_dst_uses_frozen_peers_and_is_idempotent() -> R<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        let t = trade_time("2027-03-12");
        let exit = trade_time("2027-03-17");
        assert_ne!((exit - t) % 86400, 0);
        assert!(schedule(trade_time("2027-01-01")).is_none());
        assert_eq!(schedule(t), Some((25, true)));
        freeze(&mut db.conn, &book(), t)?;
        freeze(&mut db.conn, &book(), t + 30)?;
        let syms = vec!["EXM".into(), "SPY".into()];
        for (at, p, b) in [(t, 999., 1.), (t + 10, 100., 200.), (exit + 10, 103., 202.)] {
            record_stocks(
                &mut db.conn,
                &syms,
                &json!({"quotes":{"EXM":{"bp":p,"ap":p,"t":iso(at)},"SPY":{"bp":b,"ap":b,"t":iso(at)}}}),
                at + 1,
            )?;
        }
        assert_eq!(mature(&mut db.conn, exit + 9)?, 0);
        assert_eq!(mature(&mut db.conn, exit + 400)?, 1);
        assert_eq!(mature(&mut db.conn, exit + 401)?, 0);
        let data = db.data()?;
        assert_eq!(data.rows.len(), 1);
        assert_eq!(data.outcomes[0].known, exit + 400);
        assert!((data.outcomes[0].excess_bps - 200.).abs() < 0.001);
        let ds = db.workspace_backtest_dataset(exit + 400)?;
        assert_eq!(ds.stock_quotes.len(), 6);
        assert_eq!(ds.outcomes.len(), 1);
        assert!(backtest::verify_chronology(&ds, &Default::default(), Some(t))?.passed);
        for table in ["orders", "fills", "intents", "equity_history"] {
            assert_eq!(
                db.conn
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                        .get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        Ok(())
    }
    #[test]
    fn absent_quote_stays_missing() -> R<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        let t = trade_time("2027-01-04");
        freeze(&mut db.conn, &book(), t)?;
        assert_eq!(mature(&mut db.conn, t + 7 * 86400)?, 0);
        assert_eq!(archive_schema::status(&db.conn)?["gaps"], 1);
        assert!(db.data()?.outcomes.is_empty());
        Ok(())
    }
    struct Mock(Cell<usize>);
    impl Api for Mock {
        fn send(&self, route: &str, body: Option<&Value>) -> R<Value> {
            assert!(body.is_none());
            self.0.set(self.0.get() + 1);
            let sym = "EXM270219C00100000";
            let c = json!({"symbol":sym,"expiration_date":"2027-02-19","strike_price":"100","type":"call","style":"american","tradable":true,"size":"100","underlying_symbol":"EXM","open_interest":"232","open_interest_date":"2027-01-04"});
            if route.starts_with("/v2/options/contracts?") {
                if route.contains("page_token=") {
                    return Ok(json!({"option_contracts":[{"symbol":"MISSING"}]}));
                }
                Ok(json!({"option_contracts":[c],"next_page_token":"a=b"}))
            } else {
                assert!(route.starts_with("/v1beta1/options/snapshots/EXM?feed=indicative"));
                Ok(
                    json!({"snapshots":{(sym):{"latestQuote":{"bp":1.5,"ap":1.51,"bs":0,"as":4,"t":iso(trade_time("2027-01-04"))},"greeks":{"delta":0.456}}}}),
                )
            }
        }
    }
    #[test]
    fn pages_preserve_unaffordable_missing_and_late_quotes() -> R<()> {
        let api = Mock(Cell::new(0));
        let t = trade_time("2027-01-04");
        let mut data = chain(&api, "EXM", t, true, 30)?;
        data.received = t + 3;
        assert_eq!(api.0.get(), 3);
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        freeze(&mut db.conn, &book(), t)?;
        assert_eq!(record_chain(&mut db.conn, &book()[0], &data, true)?, (2, 1));
        record_chain(&mut db.conn, &book()[0], &data, true)?;
        let ds = db.workspace_backtest_dataset(t + 3)?;
        assert_eq!(ds.option_quotes.len(), 1);
        let q = &ds.option_quotes[0];
        assert!(q.standard);
        assert_eq!(
            (q.at, q.received_at, q.ask, q.delta, q.bid_size),
            (t, Some(t + 3), 151, Some(0.456), 0)
        );
        assert!(stamp(&Value::Null, t).is_none() && stamp(&json!(iso(t + 1)), t).is_none());
        Ok(())
    }

    #[test]
    fn capture_report_quantifies_ten_dollar_contracts_strictly_by_feed_and_enforces_timestamps() -> R<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        let t = trade_time("2027-02-02");
        let exp_entry = "2027-03-19"; // 45 DTE
        let exp_exit = "2027-02-26"; // 24 DTE (exit-only window)
        let m = book()[0].clone();

        // Record fresh IEX stock quote at t
        record_stocks(
            &mut db.conn,
            &["EXM".into()],
            &json!({"quotes":{"EXM":{"bp":10.0,"ap":10.02,"bs":5,"as":5,"t":iso(t)}}}),
            t + 1,
        )?;

        let make_contract = |occ: &str, exp: &str, strike: &str, oi_date: &str| {
            json!({
                "symbol": occ,
                "expiration_date": exp,
                "strike_price": strike,
                "type": "put",
                "style": "american",
                "tradable": true,
                "size": "100",
                "underlying_symbol": "EXM",
                "open_interest": "250",
                "open_interest_date": oi_date
            })
        };
        let make_snap = |bid: f64, ask: f64, qt: i64, delta: f64| {
            json!({
                "latestQuote": {"bp": bid, "ap": ask, "bs": 5, "as": 5, "t": iso(qt)},
                "greeks": {"delta": delta}
            })
        };

        let mut contracts = BTreeMap::new();
        let mut snapshots = BTreeMap::new();
        // 1. Fits $10 ($0.08/$0.09, 1c spread, 11.8% <= 15%, delta -0.40) with exact timestamp sync
        let occ_fit = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 900)?;
        contracts.insert(occ_fit.clone(), make_contract(&occ_fit, exp_entry, "9", "2027-02-02"));
        snapshots.insert(occ_fit, make_snap(0.08, 0.09, t, -0.40));

        // 2. Qualified but over $10 ($0.48/$0.49, 1c spread, delta -0.45 -> selected BEFORE affordability)
        let occ_over = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 1000)?;
        contracts.insert(occ_over.clone(), make_contract(&occ_over, exp_entry, "10", "2027-02-02"));
        snapshots.insert(occ_over, make_snap(0.48, 0.49, t, -0.45));

        // 3. Skewed > 2s vs IEX (t - 3) -> must be rejected as Quote skew
        let occ_skew = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 800)?;
        contracts.insert(occ_skew.clone(), make_contract(&occ_skew, exp_entry, "8", "2027-02-02"));
        snapshots.insert(occ_skew, make_snap(0.07, 0.08, t - 3, -0.35));

        // 4. Stale option (> 5s from received t+1 -> t-6) -> rejected as Stale option
        let occ_stale = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 700)?;
        contracts.insert(occ_stale.clone(), make_contract(&occ_stale, exp_entry, "7", "2027-02-02"));
        snapshots.insert(occ_stale, make_snap(0.07, 0.08, t - 6, -0.35));

        // 5. Future option timestamp (> received t+1 -> t+2) -> rejected at ingestion as Future quote
        let occ_fut = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 600)?;
        contracts.insert(occ_fut.clone(), make_contract(&occ_fut, exp_entry, "6", "2027-02-02"));
        snapshots.insert(occ_fut, make_snap(0.07, 0.08, t + 2, -0.35));

        // 6. Exit-window contract (24 DTE) -> counted in exit_window_14_29_dte, not entry
        let occ_exit = crate::backtest::build_occ_symbol("EXM", exp_exit, "put", 1000)?;
        contracts.insert(occ_exit.clone(), make_contract(&occ_exit, exp_exit, "10", "2027-02-02"));
        snapshots.insert(occ_exit, make_snap(0.08, 0.09, t, -0.42));

        let ind_chain = Chain {
            contracts,
            snapshots,
            received: t + 1,
        };
        record_chain(&mut db.conn, &m, &ind_chain, true)?;

        // Also record an OPRA pass with a single $0.07/$0.08 contract so feeds stay strictly separate
        let mut opra_c = BTreeMap::new();
        let mut opra_s = BTreeMap::new();
        let occ_opra = crate::backtest::build_occ_symbol("EXM", exp_entry, "put", 950)?;
        opra_c.insert(occ_opra.clone(), make_contract(&occ_opra, exp_entry, "9.5", "2027-02-02"));
        opra_s.insert(occ_opra, make_snap(0.07, 0.08, t, -0.44));
        let opra_chain = Chain {
            contracts: opra_c,
            snapshots: opra_s,
            received: t + 1,
        };
        record_chain(&mut db.conn, &m, &opra_chain, false)?;

        let rep = capture_report(&db.conn)?;
        assert_eq!(rep["max_ask_cents"], 9);
        let ind = &rep["by_feed"]["indicative"];
        assert_eq!(ind["exit_window_14_29_dte"], 1);
        assert_eq!(ind["quality_qualified"], 2);
        assert_eq!(ind["fits_10_dollar_qualified"], 1);
        assert_eq!(ind["selected_symbol_side_passes"], 1);
        // Pre-affordability ranking picked $0.48/$0.49 (1c spread, -0.45 delta), so selected_fits_10_dollar == 0
        assert_eq!(ind["selected_fits_10_dollar"], 0);
        assert_eq!(ind["rejections"]["Selected over $10 budget"], 1);
        assert_eq!(ind["rejections"]["Quote skew"], 1);
        assert_eq!(ind["rejections"]["Stale option"], 1);
        assert_eq!(ind["rejections"]["Future quote"], 1);

        let opra = &rep["by_feed"]["opra"];
        assert_eq!(opra["quality_qualified"], 1);
        assert_eq!(opra["fits_10_dollar_qualified"], 1);
        assert_eq!(opra["fits_10_pairs"]["$0.07/$0.08"], 1);

        // Unpaired option (no IEX samples for underlying) MUST be rejected as Missing IEX
        let mut unp_c = BTreeMap::new();
        let mut unp_s = BTreeMap::new();
        let occ_unp = crate::backtest::build_occ_symbol("NOIEX", exp_entry, "put", 1000)?;
        let mut unp_meta = make_contract(&occ_unp, exp_entry, "10", "2027-02-02");
        unp_meta["underlying_symbol"] = json!("NOIEX");
        unp_c.insert(occ_unp.clone(), unp_meta);
        unp_s.insert(occ_unp, make_snap(0.08, 0.09, t, -0.44));
        let unp_member = Member {
            cik: "0000000002".into(),
            ticker: "NOIEX".into(),
            sector: "Energy".into(),
            size: "Small".into(),
            class: "common".into(),
            aliases: String::new(),
            subsidiaries: String::new(),
        };
        record_chain(
            &mut db.conn,
            &unp_member,
            &Chain {
                contracts: unp_c,
                snapshots: unp_s,
                received: t + 1,
            },
            true,
        )?;
        let rep2 = cached_capture_report(&db.conn)?;
        assert_eq!(rep2["by_feed"]["indicative"]["unpaired_no_iex"], 1);
        assert_eq!(rep2["by_feed"]["indicative"]["rejections"]["Missing IEX"], 1);
        assert_eq!(rep2["by_feed"]["indicative"]["quality_qualified"], 2);
        // Second call hits cache with identical result
        assert_eq!(cached_capture_report(&db.conn)?, rep2);

        // Sequential IEX quote fetched 1-2s after chain() still pairs without being shadowed by older stale quote
        record_stocks(
            &mut db.conn,
            &["SEQ".into()],
            &json!({"quotes":{"SEQ":{"bp":10.0,"ap":10.02,"bs":5,"as":5,"t":iso(t - 8)}}}),
            t + 1, // stale IEX received at exact same ts as option chain
        )?;
        record_stocks(
            &mut db.conn,
            &["SEQ".into()],
            &json!({"quotes":{"SEQ":{"bp":10.0,"ap":10.02,"bs":5,"as":5,"t":iso(t + 2)}}}),
            t + 2, // fresh IEX collected 1s after chain() (s_obs = received + 1)
        )?;
        let mut seq_c = BTreeMap::new();
        let mut seq_s = BTreeMap::new();
        let occ_seq = crate::backtest::build_occ_symbol("SEQ", exp_entry, "put", 1000)?;
        let mut seq_meta = make_contract(&occ_seq, exp_entry, "10", "2027-02-02");
        seq_meta["underlying_symbol"] = json!("SEQ");
        seq_c.insert(occ_seq.clone(), seq_meta);
        seq_s.insert(occ_seq, make_snap(0.08, 0.09, t, -0.44));
        let seq_member = Member {
            cik: "0000000003".into(),
            ticker: "SEQ".into(),
            sector: "Energy".into(),
            size: "Small".into(),
            class: "common".into(),
            aliases: String::new(),
            subsidiaries: String::new(),
        };
        record_chain(
            &mut db.conn,
            &seq_member,
            &Chain {
                contracts: seq_c,
                snapshots: seq_s,
                received: t + 1,
            },
            true,
        )?;
        let rep3 = cached_capture_report(&db.conn)?;
        assert_eq!(rep3["by_feed"]["indicative"]["quality_qualified"], 3);
        assert_eq!(rep3["by_feed"]["indicative"]["fits_10_dollar_qualified"], 2);
        Ok(())
    }

    #[test]
    fn early_close_and_fallback_dst_outcomes_preserve_exact_et_clock() -> R<()> {
        let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
        // Tue 2026-11-24 14:30 ET -> +3 trading sessions is Mon 2026-11-30 (Thu 11-26 closed, Fri 11-27 early close 13:00 ET)
        // Enter Tue 2026-11-24 at 14:30 ET: +2 sessions = Fri 2026-11-27 (early close 13:00 ET -> target capped at close_utc!)
        // Wait: mature() always uses 3 trading days. Let's test Tue 2026-11-24 -> Mon 2026-11-30 AND Thu 2026-11-19 -> Tue 2026-11-24,
        // plus Wed 2026-11-25 14:30 ET -> +3 is Tue 2026-12-01 (skips Thanksgiving holiday + weekend).
        let t_entry = utc_from_et(parse_date("2026-11-24").unwrap(), 14 * 3600 + 30 * 60);
        let t_exit = utc_from_et(parse_date("2026-11-30").unwrap(), 14 * 3600 + 30 * 60);
        freeze(&mut db.conn, &book(), t_entry)?;
        let syms = vec!["EXM".into(), "SPY".into()];
        for (at, p, b) in [(t_entry + 10, 100., 200.), (t_exit + 10, 105., 204.)] {
            record_stocks(
                &mut db.conn,
                &syms,
                &json!({"quotes":{"EXM":{"bp":p,"ap":p,"t":iso(at)},"SPY":{"bp":b,"ap":b,"t":iso(at)}}}),
                at + 1,
            )?;
        }
        assert_eq!(mature(&mut db.conn, t_exit + 400)?, 1);
        let data = db.data()?;
        assert!((data.outcomes[0].excess_bps - 300.).abs() < 0.01);

        // Across Nov 2026 DST fall-back (Sun Nov 1, 2026): Thu 2026-10-29 10:15 EDT -> +3 is Tue 2026-11-03 10:15 EST (diff != 5*86400)
        let dst_entry = utc_from_et(parse_date("2026-10-29").unwrap(), START);
        let dst_exit = utc_from_et(parse_date("2026-11-03").unwrap(), START);
        assert_ne!((dst_exit - dst_entry) % 86400, 0);
        freeze(&mut db.conn, &book(), dst_entry)?;
        for (at, p, b) in [(dst_entry + 5, 50., 100.), (dst_exit + 5, 51., 100.)] {
            record_stocks(
                &mut db.conn,
                &syms,
                &json!({"quotes":{"EXM":{"bp":p,"ap":p,"t":iso(at)},"SPY":{"bp":b,"ap":b,"t":iso(at)}}}),
                at + 1,
            )?;
        }
        assert_eq!(mature(&mut db.conn, dst_exit + 400)?, 1);
        Ok(())
    }
}
