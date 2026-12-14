//! Alpaca Paper is the sole source of orders, fills, balances and positions.
//! No configurable broker URLs, live credential fallbacks or local fill path.
use crate::{engine::*, now, ops::digest, store::*, App};
use chrono::{DateTime, Datelike};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::{atomic::Ordering, Arc},
    thread,
};
const PAPER: &str = "https://paper-api.alpaca.markets";
const DATA: &str = "https://data.alpaca.markets";
pub fn enabled() -> bool {
    ["DG_ALPACA_PAPER_KEY", "DG_ALPACA_PAPER_SECRET"]
        .iter()
        .all(|k| std::env::var(k).is_ok_and(|s| !s.is_empty()))
}
pub fn writes() -> bool {
    std::env::var("DG_PAPER_ORDERS").as_deref() == Ok("1")
}
pub fn strip_env(cmd: &mut Command) {
    cmd.env_remove("DG_ALPACA_PAPER_KEY")
        .env_remove("DG_ALPACA_PAPER_SECRET");
}
pub trait Api {
    fn send(&self, route: &str, body: Option<&Value>) -> R<Value>;
}
pub struct Paper;
impl Api for Paper {
    fn send(&self, route: &str, body: Option<&Value>) -> R<Value> {
        if !route.starts_with('/')
            || route.contains("..")
            || route.contains("//")
            || route.contains('\\')
            || !route.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("Bad route".into());
        }
        if body.is_some() && (route != "/v2/orders" || !writes()) {
            return Err("Paper submissions disabled".into());
        }
        let dest =
            if route.starts_with("/v1beta1/options/quotes/") || route.starts_with("/v2/stocks/") {
                DATA
            } else {
                PAPER
            };
        let mut headers = String::new();
        for (name, k) in [
            ("APCA-API-KEY-ID", "DG_ALPACA_PAPER_KEY"),
            ("APCA-API-SECRET-KEY", "DG_ALPACA_PAPER_SECRET"),
        ] {
            let v = std::env::var(k).map_err(|_| "Missing Alpaca paper keys")?;
            if v.len() < 8
                || v.len() > 256
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return Err("Check paper key format".into());
            }
            headers.push_str(&format!("{name}: {v}\n"));
        }
        #[cfg(windows)]
        let bin = std::path::PathBuf::from(
            std::env::var_os("SystemRoot").ok_or("Missing Windows folder")?,
        )
        .join("System32")
        .join("curl.exe");
        #[cfg(not(windows))]
        let bin = "/usr/bin/curl";
        let mut cmd = Command::new(bin);
        strip_env(&mut cmd);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.args([
            "--disable",
            "--proto",
            "=https",
            "--silent",
            "--show-error",
            "--noproxy",
            "*",
            "--fail",
            "--max-time",
            "12",
            "--connect-timeout",
            "5",
            "--max-filesize",
            "8000000",
            "--header",
            "@-",
        ]);
        if let Some(v) = body {
            cmd.args([
                "--header",
                "Content-Type: application/json",
                "--data-raw",
                &v.to_string(),
            ]);
        }
        let mut p = cmd
            .arg(format!("{dest}{route}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(err)?;
        if p.stdin
            .take()
            .ok_or("Header pipe missing")?
            .write_all(headers.as_bytes())
            .is_err()
        {
            let _ = p.kill();
            let _ = p.wait();
            return Err("Could not pass paper credentials".into());
        }
        let out = p.wait_with_output().map_err(err)?;
        if !out.status.success() {
            return Err(format!("Alpaca request failed ({}). Check paper keys, entitlements, connectivity and order status.",String::from_utf8_lossy(&out.stderr).chars().take(150).collect::<String>()));
        }
        serde_json::from_slice(&out.stdout).map_err(|_| "Unexpected broker response".into())
    }
}
fn field<'a>(v: &'a Value, k: &str) -> R<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Missing broker field {k}"))
}
fn number(v: &Value, k: &str) -> R<f64> {
    v[k].as_f64()
        .or_else(|| v[k].as_str()?.parse().ok())
        .filter(|n| n.is_finite() && n.abs() < 1e11)
        .ok_or_else(|| format!("Invalid {k}"))
}
fn cents(v: &Value, k: &str) -> R<i64> {
    Ok((number(v, k)? * 100.).round() as i64)
}
fn list(v: &Value) -> R<&Vec<Value>> {
    v.as_array().ok_or("Expected an array from Alpaca".into())
}
fn compact(v: &Value, keys: &[&str]) -> Value {
    let mut r = json!({});
    for &k in keys {
        r[k] = v[k].clone();
    }
    r
}
fn stamp(s: &str) -> R<i64> {
    Ok(DateTime::parse_from_rfc3339(s).map_err(err)?.timestamp())
}
pub fn occ(r: &Row) -> R<String> {
    let q = r.option.as_ref().ok_or("No contract")?;
    if !r.ticker.bytes().all(|b| b.is_ascii_uppercase())
        || r.ticker.len() > 6
        || q.strike > 9_999_999
    {
        return Err("Only simple standard US option roots supported".into());
    }
    let exp = parse_date(&q.expiry)?;
    if !(2000..2100).contains(&exp.year()) {
        return Err("Invalid expiry".into());
    }
    Ok(format!(
        "{}{}{}{:08}",
        r.ticker,
        exp.format("%y%m%d"),
        if q.right == "put" { "P" } else { "C" },
        q.strike * 10
    ))
}
fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 180
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b))
}
pub(crate) fn sync(app: &App, api: &impl Api) -> R<Value> {
    let a = api.send("/v2/account", None)?;
    let account = digest(field(&a, "id")?.as_bytes());
    let bound = get(&app.db()?.conn, "binding", account.clone())?;
    if bound != account {
        return Err("Paper account changed. Use a separate --data folder.".into());
    }
    let open = api.send("/v2/orders?status=open&limit=500", None)?;
    let recent = api.send("/v2/orders?status=all&limit=100&direction=desc", None)?;
    let keys = [
        "id",
        "client_order_id",
        "submitted_at",
        "symbol",
        "qty",
        "side",
        "status",
        "filled_qty",
        "filled_avg_price",
        "filled_at",
        "limit_price",
        "position_intent",
    ];
    let mut orders = list(&recent)?
        .iter()
        .map(|v| compact(v, &keys))
        .collect::<Vec<_>>();
    for v in list(&open)? {
        if !orders.iter().any(|o| o["id"] == v["id"]) {
            orders.push(compact(v, &keys));
        }
    }
    let mut pending = vec![];
    {
        let db = app.db()?;
        let mut q = db
            .conn
            .prepare("SELECT cid FROM intents WHERE terminal=0")
            .map_err(err)?;
        for x in q.query_map([], |r| r.get::<_, String>(0)).map_err(err)? {
            pending.push(x.map_err(err)?);
        }
    }
    let mut unresolved = vec![];
    for cid in pending {
        if !orders.iter().any(|v| v["client_order_id"] == cid) {
            match api.send(
                &format!("/v2/orders:by_client_order_id?client_order_id={cid}"),
                None,
            ) {
                Ok(v) if v["client_order_id"] == cid => orders.push(compact(&v, &keys)),
                _ => unresolved.push(cid),
            }
        }
    }
    let mut fills = vec![];
    let mut token = String::new();
    let mut backlog = false;
    for _ in 0..10 {
        let page = api.send(
            &format!("/v2/account/activities/FILL?direction=desc&page_size=100{token}"),
            None,
        )?;
        let rows = list(&page)?;
        let mut known = false;
        for r in rows {
            let key = field(r, "id")?;
            if !safe_id(key) {
                return Err("Unexpected activity ID".into());
            }
            known |= app
                .db()?
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM fills WHERE k=?1)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(err)?;
            fills.push(compact(
                r,
                &[
                    "id",
                    "order_id",
                    "transaction_time",
                    "symbol",
                    "price",
                    "qty",
                    "side",
                    "type",
                ],
            ));
        }
        if rows.len() < 100 || known {
            backlog = false;
            break;
        }
        token = format!("&page_token={}", field(rows.last().unwrap(), "id")?);
        backlog = true;
    }
    if backlog {
        return Err(
            "More than 1,000 untracked fills. Reconcile the dedicated paper account before use."
                .into(),
        );
    }
    let positions = api.send("/v2/positions", None)?;
    let clock = api.send("/v2/clock", None)?;
    let t = now();
    let equity = cents(&a, "equity")?;
    let mut db = app.db()?;
    let tx = db.conn.transaction().map_err(err)?;
    let mut b: Book = get(&tx, "book", Book::default())?;
    b.cash = cents(&a, "cash")?.max(0).min(equity.max(0));
    b.daily = equity - cents(&a, "last_equity")?;
    b.date = day(t).to_string();
    b.high = get(&tx, "peak", equity)?.max(equity);
    put(&tx, "peak", &b.high)?;
    let mut blocked = !list(&open)?.is_empty() || !unresolved.is_empty();
    for o in &orders {
        let key = field(o, "id")?;
        let state = field(o, "status")?;
        let finished = matches!(
            state,
            "filled" | "canceled" | "expired" | "rejected" | "replaced"
        );
        if !finished {
            blocked = true;
        }
        tx.execute(
            "INSERT OR REPLACE INTO orders(k,v) VALUES(?1,?2)",
            params![key, o.to_string()],
        )
        .map_err(err)?;
        if let Some(cid) = o["client_order_id"].as_str() {
            tx.execute(
                "UPDATE intents SET terminal=?2 WHERE cid=?1",
                params![cid, finished],
            )
            .map_err(err)?;
        }
    }
    for f in fills {
        b.last_trade = b.last_trade.max(stamp(field(&f, "transaction_time")?)?);
        tx.execute(
            "INSERT OR IGNORE INTO fills(k,v) VALUES(?1,?2)",
            params![field(&f, "id")?, f.to_string()],
        )
        .map_err(err)?;
    }
    let active = list(&positions)?
        .iter()
        .map(|p| {
            compact(
                p,
                &[
                    "symbol",
                    "asset_class",
                    "qty",
                    "side",
                    "avg_entry_price",
                    "market_value",
                    "unrealized_pl",
                    "current_price",
                ],
            )
        })
        .collect::<Vec<_>>();
    let saved_fills = load::<Value>(
        &tx,
        "SELECT v FROM fills ORDER BY json_extract(v,'$.transaction_time') DESC LIMIT 100",
    )?;
    b.busy = blocked || !active.is_empty();
    let snap = json!({
        "synced":t,
        "account":compact(&a,&[
            "status","cash","equity","buying_power","last_equity","trading_blocked",
            "account_blocked","options_trading_level","options_approved_level"
        ]),
        "orders":orders,
        "positions":active,
        "fills":saved_fills,
        "unresolved":unresolved,
        "blocked":blocked,
        "clock":clock
    });
    // Retain one equity observation per UTC minute.
    tx.execute(
        "INSERT OR REPLACE INTO equity_history VALUES(?1,?2,?3)",
        params![t - t % 60, cents(&a, "cash")?, equity],
    )
    .map_err(err)?;
    put(&tx, "binding", &account)?;
    put(&tx, "paper", &snap)?;
    put(&tx, "book", &b)?;
    tx.commit().map_err(err)?;
    Ok(snap)
}
fn fill_quote(api: &impl Api, sym: &str, feed: &str) -> R<(i64, i64, i64, i64)> {
    let x = api.send(
        &format!("/v1beta1/options/quotes/latest?symbols={sym}&feed={feed}"),
        None,
    )?;
    let q = &x["quotes"][sym];
    let (bp, ap) = (cents(q, "bp")?, cents(q, "ap")?);
    let ts = stamp(field(q, "t")?)?;
    if bp <= 0 || ap <= bp || ap > 1_000_000 || !(0..=5).contains(&(now() - ts)) {
        return Err("Option quote stale, locked, crossed or empty".into());
    }
    Ok((bp, ap, ts, number(q, "bs")?.min(number(q, "as")?) as i64))
}
/// Automation needs both process settings plus explicit local opt-in.
/// It only operates on verified rows and positions we can link to a known intent.
pub fn automation_enabled() -> bool {
    writes() && std::env::var("DG_PAPER_AUTOMATION").as_deref() == Ok("1")
}

fn attempted_today(app: &App, t: i64, side: &str) -> R<bool> {
    app.db()?
        .conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM intents WHERE at>=?1 AND json_extract(body,'$.side')=?2)",
            params![t - t.rem_euclid(86400), side],
            |r| r.get(0),
        )
        .map_err(err)
}

pub(crate) fn plan(
    app: &App,
    api: &impl Api,
    snap: &Value,
    t: i64,
) -> R<Option<(&'static str, String)>> {
    let cfg = app.db()?.config()?;
    if !cfg.automation
        || !cfg.alpaca
        || app.demo
        || snap["blocked"] != false
        || snap["clock"]["is_open"] != true
    {
        return Ok(None);
    }
    let positions = list(&snap["positions"])?;
    if let [p] = positions.as_slice() {
        if p["asset_class"] != "us_option"
            || p["side"] != "long"
            || number(p, "qty")? != 1.
            || attempted_today(app, t, "sell")?
        {
            return Ok(None);
        }
        let sym = field(p, "symbol")?;
        // Never manage a position entered outside this workspace.
        let Some(order) = list(&snap["orders"])?
            .iter()
            .find(|o| o["symbol"] == sym && o["status"] == "filled")
        else {
            return Ok(None);
        };
        if order["side"] != "buy" || number(order, "filled_qty")? != 1. {
            return Ok(None);
        }
        let cid = field(order, "client_order_id")?;
        let owned:bool=app.db()?.conn.query_row("SELECT EXISTS(SELECT 1 FROM intents WHERE cid=?1 AND json_extract(body,'$.symbol')=?2 AND json_extract(body,'$.side')='buy')",params![cid,sym],|r|r.get(0)).map_err(err)?;
        if !owned {
            return Ok(None);
        }
        let entry = stamp(field(order, "filled_at")?)?;
        let d = day(entry);
        let today = day(t);
        if (today - d).num_days() < 3 {
            return Ok(None);
        }
        let dates = api.send(&format!("/v2/calendar?start={d}&end={today}"), None)?;
        let sessions = list(&dates)?
            .iter()
            .map(|v| parse_date(field(v, "date")?))
            .collect::<R<std::collections::BTreeSet<_>>>()?;
        let Some(third) = sessions.iter().filter(|&&date| date > d).nth(2) else {
            return Ok(None);
        };
        if !sessions.contains(&today)
            || !sessions.contains(&d)
            || today < *third
            || (today == *third && t.rem_euclid(86400) < entry.rem_euclid(86400))
        {
            return Ok(None);
        }
        return Ok(Some(("sell", sym.to_owned())));
    }
    let b = app.db()?.book()?;
    if b.halted
        || b.busy
        || !positions.is_empty()
        || attempted_today(app, t, "buy")?
        || attempted_today(app, t, "sell")?
    {
        return Ok(None);
    }
    let data = app.db()?.data()?;
    // First screen the original quotes at the research time. The submission
    // path then fetches fresh quotes and runs the full screen again.
    let rows = current(&data.rows, t);
    let mut candidates = rows
        .values()
        .filter(|r| t - r.at <= 900 && gate(r, &b, r.at, false, cfg.indicative) == "Paper eligible")
        .collect::<Vec<_>>();
    let efficiency = |r: &Row| {
        let q = r.option.as_ref().unwrap();
        q.stress_net as f64 / q.ask as f64
    };
    candidates.sort_by(|a, b| {
        efficiency(b)
            .total_cmp(&efficiency(a))
            .then_with(|| a.ticker.cmp(&b.ticker))
    });
    Ok(candidates.first().map(|r| ("buy", r.key())))
}

pub fn run_order(
    app: &App,
    api: &impl Api,
    snap: &Value,
    action: &str,
    key: &str,
    automatic: bool,
) -> R<String> {
    if !matches!(action, "buy" | "sell") {
        return Err("Unknown side".into());
    }
    let t = now();
    let sell = action == "sell";
    let a = &snap["account"];
    let cfg = app.db()?.config()?;
    if !cfg.alpaca
        || app.demo
        || snap["blocked"] != false
        || a["status"] != "ACTIVE"
        || a["trading_blocked"] != false
        || a["account_blocked"] != false
        || snap["clock"]["is_open"] != true
        || (stamp(field(&snap["clock"], "timestamp")?)? - t).abs() > 30
    {
        return Err("Market closed, clock mismatch, restricted account or unresolved order".into());
    }
    let positions = list(&snap["positions"])?;
    let feed = if cfg.indicative { "indicative" } else { "opra" };
    let (sym, px, source, quote_ts) = if sell {
        let p = positions
            .iter()
            .find(|p| p["symbol"] == key)
            .ok_or("Position not found")?;
        if p["asset_class"] != "us_option"
            || p["side"] != "long"
            || number(p, "qty")? != 1.
            || !key.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            return Err("Only one long equity option can be closed".into());
        }
        let (bp, _, ts, size) = fill_quote(api, key, feed)?;
        if size < 1 {
            return Err("No bid size".into());
        }
        (key.to_owned(), bp, format!("close-{key}-{t}"), ts)
    } else {
        if !positions.is_empty() || number(a, "options_trading_level")? < 2.0 {
            return Err("Needs a flat paper account with Level 2 or higher".into());
        }
        let data = app.db()?.data()?;
        let rows = current(&data.rows, t);
        let mut r = rows
            .values()
            .find(|r| r.key() == key)
            .ok_or("No current candidate")?
            .to_owned()
            .clone();
        let sym = occ(&r)?;
        let meta = api.send(&format!("/v2/options/contracts/{sym}"), None)?;
        if meta["symbol"] != sym
            || meta["tradable"] != true
            || meta["status"] != "active"
            || number(&meta, "size")? != 100.
            || meta["underlying_symbol"] != r.ticker
            || meta["root_symbol"] != r.ticker
        {
            return Err("Unverified or adjusted contract".into());
        }
        let q = r.option.as_mut().ok_or("Missing contract")?;
        if q.feed
            != (if cfg.indicative {
                "indicative"
            } else {
                "confirmed"
            })
            || !q.standard
            || t - r.at > 900
            || q.quote_at < r.at - 5
            || q.spot_at < r.at - 5
        {
            return Err("Refresh contract features and scenario values first".into());
        }
        if meta["type"] != q.right
            || meta["expiration_date"] != q.expiry
            || cents(&meta, "strike_price")? != q.strike
            || meta["style"] != "american"
            || !(0..=7)
                .contains(&(day(t) - parse_date(field(&meta, "open_interest_date")?)?).num_days())
        {
            return Err("Contract terms or open-interest date failed verification".into());
        }
        if let Some(v) = meta["deliverables"].as_array() {
            if !v.is_empty()
                && (v.len() != 1 || v[0]["symbol"] != r.ticker || number(&v[0], "amount")? != 100.)
            {
                return Err("Nonstandard deliverable".into());
            }
        }
        q.oi = number(&meta, "open_interest")? as i64;
        let equity = api.send(
            &format!("/v2/stocks/quotes/latest?symbols={}&feed=iex", r.ticker),
            None,
        )?;
        let spot = &equity["quotes"][&r.ticker];
        q.spot_at = stamp(field(spot, "t")?)?;
        if number(spot, "bp")? <= 0. || number(spot, "ap")? < number(spot, "bp")? {
            return Err("Invalid underlying quote".into());
        }
        let (bp, ap, ts, size) = fill_quote(api, &sym, feed)?;
        if ap > q.ask {
            return Err("Price exceeds the researched limit".into());
        }
        q.ask = ap;
        q.bid = bp;
        q.size = size;
        q.quote_at = ts;
        let b = app.db()?.book()?;
        let g = gate(&r, &b, now(), false, cfg.indicative);
        if g != "Paper eligible" {
            return Err(g.into());
        }
        (sym, ap, key.into(), ts)
    };
    let cid = format!("dg-{}", &digest(source.as_bytes())[..30]);
    let body = json!({
        "symbol":sym,
        "qty":"1",
        "side":if sell{"sell"}else{"buy"},
        "type":"limit",
        "time_in_force":"day",
        "position_intent":if sell{"sell_to_close"}else{"buy_to_open"},
        "limit_price":format!("{}.{:02}",px/100,px%100),
        "client_order_id":cid
    });
    {
        let db = app.db()?;
        let updated = db.config()?;
        if !updated.alpaca
            || (automatic && (!updated.automation || !automation_enabled()))
            || updated.indicative != cfg.indicative
            || (stamp(field(&snap["clock"], "timestamp")?)? - now()).abs() > 30
            || (!sell && db.book()?.halted)
            || !(0..=5).contains(&(now() - quote_ts))
        {
            return Err("Configuration changed, entry paused or quote expired".into());
        }
        let changed = db
            .conn
            .execute(
                "INSERT OR IGNORE INTO intents(cid,at,body,terminal) VALUES(?1,?2,?3,0)",
                params![cid, t, body.to_string()],
            )
            .map_err(err)?;
        if changed == 0 {
            return Err("Intent already reserved. Reconcile with Alpaca.".into());
        }
    }
    let sent = api.send("/v2/orders", Some(&body)).map_err(|e| {
        format!("{e} Submission status unknown. Check Alpaca for {cid}. No automatic retry.")
    })?;
    if sent["client_order_id"] != cid {
        return Err("Unmatched submission. Reconcile at Alpaca.".into());
    }
    Ok(format!(
        "Alpaca paper · {sym} · {} · {cid}",
        field(&sent, "status")?
    ))
}

pub fn start(app: &Arc<App>, action: &str, key: &str) -> R<String> {
    if app.demo || !app.db()?.config()?.alpaca || !enabled() {
        return Err("Enable Alpaca Paper and configure paper keys first".into());
    }
    if !matches!(action, "sync" | "buy" | "sell" | "scheduled") {
        return Err("Unknown paper task".into());
    }
    if action != "sync" && !writes() {
        return Err("Paper submissions are disabled in this process".into());
    }
    if app.paper_busy.swap(true, Ordering::AcqRel) {
        return Err("Alpaca sync in progress. Try again shortly.".into());
    }
    let (app, action, key) = (app.clone(), action.to_string(), key.to_owned());
    thread::spawn(move || {
        let task = (|| -> R<()> {
            let snap = sync(&app, &Paper)?;
            if action != "sync" {
                let automatic = action == "scheduled";
                let (side, id) = if automatic {
                    let Some(next) = plan(&app, &Paper, &snap, now())? else {
                        return Ok(());
                    };
                    next
                } else {
                    (action.as_str(), key)
                };
                let note = run_order(&app, &Paper, &snap, side, &id, automatic)?;
                app.event("Alpaca", &note);
                sync(&app, &Paper)?;
            }
            Ok(())
        })();
        let issue = task.err().unwrap_or_default();
        if !issue.is_empty() {
            app.event("Alpaca error", &issue)
        }
        if let Ok(db) = app.db() {
            let _ = put(&db.conn, "paper_error", &issue);
        }
        app.paper_busy.store(false, Ordering::Release);
    });
    Ok("Requested Alpaca Paper update".into())
}
