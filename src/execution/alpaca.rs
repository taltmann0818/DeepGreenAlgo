//! Alpaca Paper is the sole source of orders, fills, balances and positions.
//! No configurable broker URLs, live credential fallbacks or local fill path.
use crate::{engine::*, environment, equity, now, ops::digest, store::*, App};
use chrono::{DateTime, Datelike};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    io::Write,
    process::Stdio,
    sync::{atomic::Ordering, Arc},
    thread,
};
const PAPER: &str = "https://paper-api.alpaca.markets";
const DATA: &str = "https://data.alpaca.markets";
pub fn enabled() -> bool {
    environment::pair(false).is_some()
}
pub fn writes() -> bool {
    environment::get("DG_PAPER_ORDERS") == Some("1")
}
pub trait Api {
    fn send(&self, route: &str, body: Option<&Value>) -> R<Value>;
    fn reviewer_offline(&self, model: &str) -> R<bool> {
        Ok(crate::ops::local_model(model)?.is_none())
    }

    fn allows_scheduled_orders(&self) -> bool {
        automation_enabled()
    }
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
        let data = route.starts_with("/v1/corporate-actions?")
            || route.starts_with("/v1beta1/")
            || route.starts_with("/v2/stocks/");
        let dest = if data { DATA } else { PAPER };
        let (id, secret) =
            environment::pair(data).ok_or("Missing Alpaca credentials for this request")?;
        let mut headers = String::new();
        for (name, v) in [("APCA-API-KEY-ID", id), ("APCA-API-SECRET-KEY", secret)] {
            if v.len() < 8
                || v.len() > 256
                || !v
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return Err("Check Alpaca key format".into());
            }
            headers.push_str(&format!("{name}: {v}\n"));
        }
        let mut cmd = crate::ops::system_curl()?;
        cmd.args([
            "--disable",
            "--proto",
            "=https",
            "--silent",
            "--show-error",
            "--noproxy",
            "*",
            "--globoff",
            "--write-out",
            "\n%{http_code}",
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
            return Err(format!(
                "Alpaca transport failed ({}). Check connectivity and order status.",
                out.status
            ));
        }
        parse_response(&out.stdout)
    }
}
// curl's status trailer lets us distinguish a denied feed from a valid empty
// chain. Never log the server's response body, request headers or URL.
fn parse_response(bytes: &[u8]) -> R<Value> {
    let split = bytes
        .iter()
        .rposition(|b| *b == b'\n')
        .ok_or("Missing HTTP status")?;
    let status = std::str::from_utf8(&bytes[split + 1..])
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .ok_or("Invalid HTTP status")?;
    let reason = match status {
        200..=299 => {
            return serde_json::from_slice(&bytes[..split])
                .map_err(|_| "Unexpected broker response".into())
        }
        401 => "check the configured credentials",
        403 => "access denied, check account and feed permissions",
        404 => "record unavailable",
        429 => "rate limit reached",
        400 | 422 => "request failed validation",
        500..=599 => "provider unavailable",
        _ => "request failed",
    };
    Err(format!("Alpaca HTTP {status} · {reason}"))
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
pub(crate) fn terminal(state: &str) -> bool {
    matches!(
        state,
        "filled" | "canceled" | "expired" | "rejected" | "replaced"
    )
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
        if !safe_id(&cid) {
            return Err("Invalid pending client ID".into());
        }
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
    let tx = db
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    if get(&tx, "binding", account.clone())? != account {
        return Err("Paper account changed during reconciliation".into());
    }
    // Establish the first baseline without replaying historic notifications.
    let established = tx
        .query_row("SELECT EXISTS(SELECT 1 FROM kv WHERE k='paper')", [], |r| {
            r.get::<_, bool>(0)
        })
        .map_err(err)?;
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
        // An order can show a fill before it appears on the activity feed.
        if let Some(at) = o["filled_at"].as_str() {
            b.last_trade = b.last_trade.max(stamp(at)?);
        }
        let finished = terminal(state);
        let notice = match state {
            "canceled" => Some(crate::health::Notice::Canceled),
            "expired" => Some(crate::health::Notice::Expired),
            "rejected" => Some(crate::health::Notice::Rejected),
            _ => None,
        };
        if let Some(n) = notice.filter(|_| established) {
            let unchanged:bool=tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM orders WHERE k=?1 AND json_extract(v,'$.status')=?2)",
                params![key,state],|r|r.get(0)).map_err(err)?;
            if !unchanged {
                crate::health::record(&tx, t, n, Some(&format!("order/{key}/{state}")))?;
            }
        }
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
        let id = field(&f, "id")?;
        let added = tx
            .execute(
                "INSERT OR IGNORE INTO fills(k,v) VALUES(?1,?2)",
                params![id, f.to_string()],
            )
            .map_err(err)?;
        if established && added == 1 {
            crate::health::record(
                &tx,
                t,
                crate::health::Notice::Fill,
                Some(&format!("fill/{id}")),
            )?;
        }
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
                    "qty_available",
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

/// The preflight reuses normal reconciliation on a disposable in-memory ledger.
/// Count current reviewed decisions locally. Keep their evidence private.
pub fn check(root: &std::path::Path, api: &impl Api) -> R<Value> {
    let tmp = Store::open(std::path::Path::new(":memory:"), false)?;
    let path = root.join("deepgreen.sqlite3");
    let mut bound = false;
    let mut reviewed_events = 0;
    let mut current_decisions = 0;
    if path.try_exists().map_err(err)? {
        let mut disk =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(err)?;
        let read = disk.transaction().map_err(err)?;
        for k in ["binding", "book", "peak", "config"] {
            let v = get(&read, k, Value::Null)?;
            if !v.is_null() {
                if k == "binding" {
                    bound = true;
                }
                put(&tmp.conn, k, &v)?;
            }
        }
        let cutoff = now();
        reviewed_events = crate::archive::active(&read, cutoff)?.len();
        let mut stmt = read
            .prepare("SELECT v FROM obs WHERE json_extract(v,'$.at') BETWEEN ?1-900 AND ?1")
            .map_err(err)?;
        let rows = stmt
            .query_map([cutoff], |r| r.get::<_, String>(0))
            .map_err(err)?
            .map(|line| serde_json::from_str::<Row>(&line.map_err(err)?).map_err(err))
            .collect::<R<Vec<_>>>()?;
        drop(stmt);
        for row in current(&rows, cutoff).values() {
            if row.verified
                && cutoff - row.event_at <= 172800
                && row.signals[..5].iter().any(Option::is_some)
                && (row.option.is_some() || row.stock.is_some())
                && crate::archive::still_active(&read, row, cutoff)?
            {
                current_decisions += 1;
            }
        }
        let pending = load::<Value>(
            &read,
            "SELECT json_object('cid',cid,'at',at,'body',body) FROM intents WHERE terminal=0",
        )?;
        for v in pending {
            let cid = field(&v, "cid")?;
            if !safe_id(cid) {
                return Err("Invalid pending client ID".into());
            }
            tmp.conn
                .execute(
                    "INSERT INTO intents VALUES(?1,?2,?3,0)",
                    params![cid, v["at"].as_i64(), field(&v, "body")?],
                )
                .map_err(err)?;
        }
        read.commit().map_err(err)?;
    }
    let app = App::with_store(std::path::PathBuf::new(), false, tmp);
    let s = sync(&app, api)?;
    let a = &s["account"];
    let db = app.db()?;
    let book = db.book()?;
    let cfg = db.config()?;
    Ok(json!({
        "read_only":true, "workspace_binding_matched":bound, "synced":s["synced"],
        "sync_preference":cfg.alpaca,
        "submission_switch":writes(),
        "automation_switch":automation_enabled(),
        "scheduled_permission":cfg.scheduled_long_orders,
        "schedule_signals":cfg.autopilot,
        "local_filing_review":cfg.local_filing_review,
        "alpha_fallback":cfg.alpha_fallback,
        "scheduled_switches":cfg.scheduled_long_orders && automation_enabled(),
        "active_filing_reviews":reviewed_events,"current_reviewed_priced_decisions":current_decisions,
        "account_active":a["status"]=="ACTIVE" && a["trading_blocked"]==false && a["account_blocked"]==false,
        "market_open":s["clock"]["is_open"], "clock_ok":(stamp(field(&s["clock"],"timestamp")?)?-now()).abs()<=30,
        "options_level":a["options_trading_level"], "options_allowed":options_allowed(a),
        "positions":list(&s["positions"])?.len(), "recent_orders":list(&s["orders"])?.len(),
        "recent_fills":list(&s["fills"])?.len(), "unresolved":list(&s["unresolved"])?.len(),
        "orders_blocked":s["blocked"], "risk_pause":cfg.risk.block(&book,now()),
        "entry_budget_cents":cfg.risk.budget(&book), "spendable_cents":cfg.risk.spendable(&book),
        "option_feed":if cfg.indicative {"indicative"} else {"opra"},
    }))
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
    writes() && environment::get("DG_PAPER_AUTOMATION") == Some("1")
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

// Only an exact, available broker quantity can be sold. Never round a holding
// up or treat a short, unsupported asset or a working sale as closable.
pub fn close_quantity(p: &Value) -> R<String> {
    let n = equity::quantity(&p["qty"])?;
    let sym = field(p, "symbol")?;
    let allowed = match p["asset_class"].as_str() {
        Some("us_option") => n == equity::ONE && sym.bytes().all(|c| c.is_ascii_alphanumeric()),
        Some("us_equity") => symbol(sym) && !sym.contains(".."),
        _ => false,
    };
    if !allowed || p["side"] != "long" || equity::quantity(&p["qty_available"])? != n {
        return Err("Review the position and available quantity at Alpaca".into());
    }
    Ok(equity::quantity_string(n))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct Approval {
    pub action: String,
    pub key: String,
    pub symbol: String,
    pub ticker: String,
    pub stock: bool,
    pub qty: String,
    pub ask: Option<i64>,
    pub bid: Option<i64>,
    pub debit: Option<i64>,
    pub risk: crate::risk::Risk,
    pub indicative: bool,
}

pub fn preview(state: &Value, action: &str, key: &str) -> R<Approval> {
    let risk = serde_json::from_value(state["config"]["risk"].clone()).map_err(err)?;
    let indicative = state["config"]["indicative"]
        .as_bool()
        .ok_or("Unknown feed")?;
    if action == "sell" {
        let p = list(&state["paper"]["positions"])?
            .iter()
            .find(|p| p["symbol"] == key)
            .ok_or("Position no longer available")?;
        return Ok(Approval {
            action: action.into(),
            key: key.into(),
            symbol: key.into(),
            ticker: key.into(),
            stock: p["asset_class"] == "us_equity",
            qty: close_quantity(p)?,
            ask: None,
            bid: None,
            debit: None,
            risk,
            indicative,
        });
    }
    let o = list(&state["rankings"])?
        .iter()
        .find(|r| r["key"] == key)
        .ok_or("Observation changed")?;
    let row: Row = serde_json::from_value(o["row"].clone()).map_err(err)?;
    if row.key() != key || !row.verified || o["review_active"] != true {
        return Err("Review the current event first".into());
    }
    let requestable = match action {
        "buy" => &o["option_requestable"],
        "buy_stock" => &o["stock_requestable"],
        _ => return Err("Unknown paper action".into()),
    };
    if requestable != true {
        return Err(
            "The observation is no longer eligible. Review the current signal and risk limits."
                .into(),
        );
    }
    let (symbol, qty, ask, bid, debit) = match action {
        "buy" => {
            let q = row.option.as_ref().ok_or("Missing option")?;
            (occ(&row)?, "1".to_owned(), q.ask, q.bid, q.ask * 100)
        }
        "buy_stock" => {
            let s = row.stock.as_ref().ok_or("Missing stock")?;
            let book = serde_json::from_value(state["book"].clone()).map_err(err)?;
            let ticket = s.ticket(&book, risk)?;
            (
                row.ticker.clone(),
                ticket.qty,
                s.iex.ask,
                s.iex.bid,
                ticket.debit_cents,
            )
        }
        _ => return Err("Unknown paper action".into()),
    };
    Ok(Approval {
        action: action.into(),
        key: key.into(),
        symbol,
        ticker: row.ticker,
        stock: action == "buy_stock",
        qty,
        ask: Some(ask),
        bid: Some(bid),
        debit: Some(debit),
        risk,
        indicative,
    })
}

fn stock_quote(api: &impl Api, ticker: &str) -> R<equity::Iex> {
    let quotes = api.send(
        &format!("/v2/stocks/quotes/latest?symbols={ticker}&feed=iex"),
        None,
    )?;
    let q = crate::market::iex(&quotes["quotes"][ticker], now())?;
    if !(0..=5).contains(&(now() - q.quote_at)) {
        return Err("Stale IEX quote".into());
    }
    Ok(q)
}

fn options_allowed(a: &Value) -> bool {
    number(a, "options_trading_level").is_ok_and(|level| level >= 2.)
}

/// A successful original quote can be rechecked for up to 15 minutes. A
/// failed original quote can only be replaced by a new, immutable decision.
pub struct Eligibility {
    pub option: &'static str,
    pub stock: Result<equity::Ticket, &'static str>,
}
pub fn eligibility(
    r: &Row,
    b: &Book,
    cfg: &Settings,
    t: i64,
    demo: bool,
    active: bool,
    optimizer_changed: i64,
) -> Eligibility {
    let reason = if !active {
        Some("Review changed")
    } else if r.at > t || t - r.at > 900 || t - r.event_at > 172800 {
        Some("Old observation")
    } else {
        cfg.risk.block(b, t)
    };
    let option = if r.option.is_none() {
        "Study only"
    } else {
        reason.unwrap_or_else(|| gate(r, b, r.at, demo, cfg.indicative, cfg.risk))
    };
    let stock = if r.stock.is_none() {
        Err("Study only")
    } else if let Some(error) = reason {
        Err(error)
    } else if r.at <= optimizer_changed {
        Err("Refresh allocation")
    } else {
        equity::gate(r, b, r.at, cfg.risk)
    };
    Eligibility { option, stock }
}

fn best_entry(db: &Store, cfg: &Settings, a: &Value, t: i64) -> R<Option<(&'static str, String)>> {
    let b = db.book()?;
    if cfg.risk.block(&b, t).is_some() {
        return Ok(None);
    }
    let data = db.data()?;
    let rows = current(&data.rows, t);
    let mut choices = Vec::new();
    let changed = get(&db.conn, "optimizer_changed", 0i64)?;
    for &r in rows.values() {
        let result = if r.verified {
            let active = crate::archive::still_active(&db.conn, r, t)?;
            eligibility(r, &b, cfg, t, false, active, changed)
        } else if crate::evidence::basis(&db.conn, cfg, r, t)?.is_some() {
            Eligibility {
                option: option_gate(r, &b, r.at, false, cfg.indicative, cfg.risk, true),
                stock: equity::stock_gate(r, &b, r.at, cfg.risk, true),
            }
        } else {
            continue;
        };
        if options_allowed(a) && result.option == "Paper eligible" {
            let q = r.option.as_ref().unwrap();
            choices.push(("buy", r, q.stress_net, q.ask * 100));
        }
        if let Ok(ticket) = result.stock {
            choices.push(("buy_stock", r, ticket.stress_net, ticket.debit_cents));
        }
    }
    // Net cents per committed cent, compared without floating-point rounding.
    choices.sort_by(|a, b| {
        (i128::from(b.2) * i128::from(a.3))
            .cmp(&(i128::from(a.2) * i128::from(b.3)))
            .then_with(|| a.1.ticker.cmp(&b.1.ticker))
            .then_with(|| a.0.cmp(b.0))
    });
    Ok(choices.first().map(|c| (c.0, c.1.key())))
}

/// The latest execution touching this symbol must be the complete, exact
/// purchase reserved by this workspace. A later partial sale invalidates it.
pub(crate) fn linked_entry(c: &rusqlite::Connection, snap: &Value, p: &Value) -> R<Option<i64>> {
    let Ok(qty) = close_quantity(p) else {
        return Ok(None);
    };
    let sym = field(p, "symbol")?;
    let Some(order) = list(&snap["orders"])?.iter().find(|o| {
        o["symbol"] == sym
            && (o["status"] == "filled" || equity::quantity(&o["filled_qty"]).is_ok())
    }) else {
        return Ok(None);
    };
    if order["status"] != "filled"
        || order["side"] != "buy"
        || equity::quantity(&order["filled_qty"])? != equity::quantity(&p["qty"])?
    {
        return Ok(None);
    }
    let Some(cid) = order["client_order_id"].as_str() else {
        return Ok(None);
    };
    let owned: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM intents WHERE cid=?1 AND json_extract(body,'$.symbol')=?2
        AND json_extract(body,'$.side')='buy' AND json_extract(body,'$.qty')=?3)",
            params![cid, sym, qty],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !owned {
        return Ok(None);
    }
    Ok(Some(stamp(field(order, "filled_at")?)?))
}

pub(crate) fn plan(
    app: &App,
    api: &impl Api,
    snap: &Value,
    t: i64,
) -> R<Option<(&'static str, String)>> {
    let cfg = app.db()?.config()?;
    if !cfg.scheduled_long_orders
        || !cfg.alpaca
        || app.demo
        || snap["blocked"] != false
        || snap["clock"]["is_open"] != true
    {
        return Ok(None);
    }
    let positions = list(&snap["positions"])?;
    if let [p] = positions.as_slice() {
        if close_quantity(p).is_err() || attempted_today(app, t, "sell")? {
            return Ok(None);
        }
        let sym = field(p, "symbol")?;
        let Some(entry) = linked_entry(&app.db()?.conn, snap, p)? else {
            return Ok(None);
        };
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
    if !positions.is_empty() || attempted_today(app, t, "buy")? || attempted_today(app, t, "sell")?
    {
        return Ok(None);
    }
    best_entry(&*app.db()?, &cfg, &snap["account"], t)
}

pub(crate) fn run_order(
    app: &App,
    api: &impl Api,
    snap: &Value,
    action: &str,
    key: &str,
    approval: Option<&Approval>,
) -> R<String> {
    if !matches!(action, "buy" | "buy_stock" | "sell") {
        return Err("Unknown side".into());
    }
    let automatic = approval.is_none();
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
    let mut stock = action == "buy_stock";
    let mut qty = "1".to_string();
    let mut observed = None;
    let mut basis = None;
    let mut spot_ts = None;
    let (sym, px, source, quote_ts) = if sell {
        let p = positions
            .iter()
            .find(|p| p["symbol"] == key)
            .ok_or("Position not found")?;
        qty = close_quantity(p)?;
        stock = p["asset_class"] == "us_equity";
        let (bp, ts) = if stock {
            let q = stock_quote(api, key)?;
            (q.bid, q.quote_at)
        } else {
            let (bp, _, ts, size) = fill_quote(api, key, feed)?;
            if size < 1 {
                return Err("No bid size".into());
            }
            (bp, ts)
        };
        (key.to_owned(), bp, format!("close-{key}-{t}"), ts)
    } else {
        if !positions.is_empty() {
            return Err("Entry requires a flat paper account".into());
        }
        let mut r = {
            let db = app.db()?;
            let data = db.data()?;
            let rows = current(&data.rows, t);
            let row = rows
                .values()
                .find(|r| r.key() == key)
                .ok_or("No current candidate")?;
            if automatic && !row.verified {
                basis = Some(
                    crate::evidence::basis(&db.conn, &cfg, row, t)?
                        .ok_or("Automatic evidence unavailable or expired")?,
                );
            }
            if t - row.at > 900
                || !row.input_current(t)
                || !crate::archive::still_active(&db.conn, row, t)?
            {
                return Err(
                    "Decision expired or review changed. Refresh evidence and prices.".into(),
                );
            }
            (**row).clone()
        };
        if basis.as_ref().is_some_and(|b| b.filing.is_none())
            && !api.reviewer_offline(&cfg.model)?
        {
            return Err(
                "The local model is available again. Run signals with filing review.".into(),
            );
        }
        let b = app.db()?.book()?;
        observed = Some(r.clone());
        if stock {
            // Preserve the researched quantity even if the current ask improves.
            let ticket = equity::stock_gate(&r, &b, r.at, cfg.risk, basis.is_some())?;
            let fractionable = equity::asset(api, &r.ticker)?;
            let q = stock_quote(api, &r.ticker)?;
            let s = r.stock.as_ref().ok_or("No stock candidate")?;
            if q.ask > s.iex.ask
                || !spread_ok(q.bid, q.ask)
                || q.size.saturating_mul(equity::ONE) < equity::quantity(&json!(ticket.qty))?
            {
                return Err("Stock quote exceeds researched limit or lacks liquidity".into());
            }
            if !fractionable && ticket.qty.contains('.') {
                return Err("Stock no longer supports fractional shares".into());
            }
            qty = ticket.qty;
            (r.ticker, q.ask, key.to_owned(), q.quote_at)
        } else {
            if !options_allowed(a) {
                return Err("Options trading level 2 or higher required".into());
            }
            let initial = option_gate(
                &r,
                &b,
                r.at,
                false,
                cfg.indicative,
                cfg.risk,
                basis.is_some(),
            );
            if initial != "Paper eligible" {
                return Err(initial.into());
            }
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
                || !(0..=7).contains(
                    &(day(t) - parse_date(field(&meta, "open_interest_date")?)?).num_days(),
                )
            {
                return Err("Contract terms or open-interest date failed verification".into());
            }
            if !meta["deliverables"].is_null() {
                let v = meta["deliverables"]
                    .as_array()
                    .ok_or("Unrecognized option deliverables")?;
                if !v.is_empty()
                    && (v.len() != 1
                        || v[0]["symbol"] != r.ticker
                        || number(&v[0], "amount")? != 100.)
                {
                    return Err("Nonstandard deliverable".into());
                }
            }
            q.oi = number(&meta, "open_interest")? as i64;
            q.spot_at = stock_quote(api, &r.ticker)?.quote_at;
            let (bp, ap, ts, size) = fill_quote(api, &sym, feed)?;
            if ap > q.ask {
                return Err("Price exceeds the researched limit".into());
            }
            q.ask = ap;
            q.bid = bp;
            q.size = size;
            q.quote_at = ts;
            spot_ts = Some(q.spot_at);
            let g = option_gate(
                &r,
                &b,
                now(),
                false,
                cfg.indicative,
                cfg.risk,
                basis.is_some(),
            );
            if g != "Paper eligible" {
                return Err(g.into());
            }
            (sym, ap, key.into(), ts)
        }
    };
    if let Some(review) = approval {
        if review.action != action
            || review.key != key
            || review.symbol != sym
            || review.qty != qty
            || review.stock != stock
            || review.risk != cfg.risk
            || review.indicative != cfg.indicative
            || (!sell && review.ask.is_none_or(|limit| px > limit))
        {
            return Err("Order details changed. Review and confirm again.".into());
        }
    }
    // Both instruments share an immutable observation key. A single decision
    // cannot be used to send a second entry through the other instrument.
    let cid = format!("dg-{}", &digest(source.as_bytes())[..30]);
    let body = json!({
        "symbol":sym,
        "qty":qty,
        "side":if sell{"sell"}else{"buy"},
        "type":"limit",
        "time_in_force":"day",
        "position_intent":if sell{"sell_to_close"}else{"buy_to_open"},
        "limit_price":format!("{}.{:02}",px/100,px%100),
        "client_order_id":cid
    });
    {
        let mut db = app.db()?;
        let tx = db
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let updated: Settings = get(&tx, "config", Settings::initial())?;
        let book: Book = get(&tx, "book", Book::default())?;
        let check = now();
        if !updated.alpaca
            || (automatic && (!updated.scheduled_long_orders || !api.allows_scheduled_orders()))
            || updated.indicative != cfg.indicative
            || updated.risk != cfg.risk
            || get(&tx, "paper", Value::Null)? != *snap
            || (stamp(field(&snap["clock"], "timestamp")?)? - check).abs() > 30
            || !(0..=5).contains(&(check - quote_ts))
            || spot_ts.is_some_and(|ts| !(0..=5).contains(&(check - ts)))
        {
            return Err("Configuration or broker state changed, or quote expired".into());
        }
        if let Some(r) = observed.as_ref() {
            if basis.is_some()
                && (!crate::evidence::same_policy(&cfg, &updated)
                    || crate::evidence::basis(&tx, &updated, r, check)? != basis)
            {
                return Err("Automated evidence changed. Refresh signals.".into());
            }
            let latest: bool = tx
                .query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM obs WHERE json_extract(v,'$.ticker')=?1
                AND json_extract(v,'$.at')>?2 AND json_extract(v,'$.at')<=?3)",
                    params![r.ticker, r.at, check],
                    |x| x.get(0),
                )
                .map_err(err)?;
            if !latest
                || check - r.at > 900
                || !r.input_current(check)
                || r.at <= book.last_trade
                || cfg.risk.block(&book, check).is_some()
                || !crate::archive::still_active(&tx, r, check)?
            {
                return Err("Entry paused, superseded or expired".into());
            }
            if stock {
                if r.at <= get(&tx, "optimizer_changed", 0i64)?
                    || equity::stock_gate(r, &book, r.at, cfg.risk, basis.is_some())?.qty != qty
                {
                    return Err("Stock sizing changed. Refresh first.".into());
                }
            } else if option_gate(
                r,
                &book,
                r.at,
                false,
                cfg.indicative,
                cfg.risk,
                basis.is_some(),
            ) != "Paper eligible"
            {
                return Err("Option no longer eligible".into());
            }
        }
        let pending: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM intents WHERE terminal=0)",
                [],
                |r| r.get(0),
            )
            .map_err(err)?;
        if pending {
            return Err("Pending reservation. Reconcile with Alpaca.".into());
        }
        if automatic {
            let attempted: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM intents WHERE at>=?1 AND
                (?2=0 OR json_extract(body,'$.side')='sell'))",
                    params![check - check.rem_euclid(86400), sell],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if attempted {
                return Err("Scheduled attempt already reserved today".into());
            }
        }
        if now() - quote_ts > 5 || spot_ts.is_some_and(|ts| now() - ts > 5) {
            return Err("Quote expired while checking the reservation".into());
        }
        let changed = tx
            .execute(
                "INSERT OR IGNORE INTO intents(cid,at,body,terminal) VALUES(?1,?2,?3,0)",
                params![cid, check, body.to_string()],
            )
            .map_err(err)?;
        if changed == 0 {
            return Err("Intent already reserved. Reconcile with Alpaca.".into());
        }
        if let Some(b) = basis {
            audit(
                &tx,
                check,
                "Paper evidence",
                &format!(
                    "{cid} · {key} · {} · alpha {:+.6} · weight {:+.6} · {}",
                    b.label(),
                    b.alpha,
                    b.weight,
                    b.filing.as_deref().unwrap_or("no filing")
                ),
            )?;
        }
        tx.commit().map_err(err)?;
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

pub fn start(app: &Arc<App>, action: &str, approval: Option<Approval>) -> R<String> {
    if app.demo || !app.db()?.config()?.alpaca || !enabled() {
        return Err("Enable Alpaca Paper and configure paper keys first".into());
    }
    if !matches!(action, "sync" | "buy" | "buy_stock" | "sell" | "scheduled")
        || matches!(action, "buy" | "buy_stock" | "sell") != approval.is_some()
    {
        return Err("Unknown paper task".into());
    }
    if (action != "sync" && !writes()) || (action == "scheduled" && !automation_enabled()) {
        return Err("Paper submissions are disabled in this process".into());
    }
    if app.paper_busy.swap(true, Ordering::AcqRel) {
        return Err("Alpaca sync in progress. Try again shortly.".into());
    }
    let (app, action) = (app.clone(), action.to_string());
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
                    (
                        action.as_str(),
                        approval
                            .as_ref()
                            .ok_or("Confirm in the desktop first")?
                            .key
                            .clone(),
                    )
                };
                let note = run_order(&app, &Paper, &snap, side, &id, approval.as_ref())?;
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
        crate::azure::trigger_if_active(&app);
    });
    Ok("Requested Alpaca Paper update".into())
}
