use super::*;

#[derive(Default)]
struct Broker {
    sent: RefCell<Vec<Value>>,
    orders: Vec<Value>,
    fills: Vec<Value>,
    positions: Vec<Value>,
    scheduled: bool,
    offline: bool,
    invalid_ack: bool,
    timeout: bool,
    stale: bool,
    whole_only: bool,
    closed: bool,
    dates: Vec<Value>,
    recovery: Option<Value>,
}
impl Api for Broker {
    fn reviewer_offline(&self, _: &str) -> R<bool> {
        Ok(self.offline)
    }
    fn allows_scheduled_orders(&self) -> bool {
        self.scheduled
    }
    fn send(&self, path: &str, body: Option<&Value>) -> R<Value> {
        let t = now();
        let r = candidate(t);
        let sym = occ(&r)?;
        if let Some(o) = body {
            assert_eq!(path, "/v2/orders");
            self.sent.borrow_mut().push(o.clone());
            if self.invalid_ack {
                return Ok(json!({"id":"test","status":"accepted","client_order_id":"mismatched"}));
            }
            if self.timeout {
                return Err("Request timed out".into());
            }
            return Ok(
                json!({"id":"test","status":"accepted","client_order_id":o["client_order_id"]}),
            );
        }
        Ok(match path {
            "/v2/account" => {
                json!({"id":"dedicated","status":"ACTIVE","equity":"500.00","cash":"500.00","last_equity":"500.00","trading_blocked":false,"account_blocked":false,"options_trading_level":2})
            }
            "/v2/positions" => json!(self.positions),
            "/v2/clock" => json!({"is_open":!self.closed,"timestamp":time(t)}),
            x if x.starts_with("/v2/orders?status=open") => json!([]),
            x if x.starts_with("/v2/orders?status=all") => json!(self.orders),
            x if x.starts_with("/v2/orders:by_client_order_id") => {
                self.recovery.clone().ok_or("No broker record")?
            }
            x if x.starts_with("/v2/account/activities/FILL") => json!(self.fills),
            x if x.starts_with("/v2/calendar?") => json!(self.dates),
            x if x.starts_with("/v2/options/contracts/") => {
                json!({"symbol":sym,"tradable":true,"status":"active","root_symbol":"ALDR","underlying_symbol":"ALDR","size":"100","type":"put","style":"american","strike_price":"10","expiration_date":r.option.unwrap().expiry,"open_interest":"231","open_interest_date":day(t).to_string()})
            }
            "/v2/assets/EQTY" => {
                json!({"symbol":"EQTY","status":"active","class":"us_equity","exchange":"NYSE","tradable":true,"fractionable":!self.whole_only})
            }
            "/v2/stocks/quotes/latest?symbols=EQTY&feed=iex" => json!({"quotes":{"EQTY":{
                "bp":99.99,"ap":100.0,"bs":2,"as":2,"t":time(t-if self.stale {12} else {0})
            }}}),
            x if x.starts_with("/v2/stocks/quotes/latest?") => {
                json!({"quotes":{"ALDR":{"bp":10.0,"ap":10.02,"bs":2,"as":2,"t":time(t)}}})
            }
            x if x.starts_with("/v1beta1/options/quotes/latest?") => {
                json!({"quotes":{(sym):{"bp":0.08,"ap":0.09,"bs":2,"as":2,"t":time(t-if self.stale{12}else{0})}}})
            }
            _ => panic!("Unexpected route {path}"),
        })
    }
}
#[test]
fn timeout_blocks_resubmission_until_original_id_is_resolved() {
    let t = now();
    let a = desk(t);
    let mut b = Broker {
        timeout: true,
        ..Default::default()
    };
    let s = sync(&a, &b).unwrap();
    let key = candidate(t).key();
    assert!(run_order(&a, &b, &s, "buy", &key, false)
        .unwrap_err()
        .contains("unknown"));
    let blocked = sync(&a, &b).unwrap();
    assert_eq!(blocked["blocked"], true);
    assert!(run_order(&a, &b, &blocked, "buy", &key, false).is_err());
    let cid = b.sent.borrow()[0]["client_order_id"].clone();
    assert_eq!(blocked["unresolved"][0], cid);
    b.recovery = Some(json!({"id":"1","client_order_id":cid,"status":"canceled"}));
    let s = sync(&a, &b).unwrap();
    assert_eq!(s["blocked"], false);
    assert!(run_order(&a, &b, &s, "buy", &key, false)
        .unwrap_err()
        .contains("reserved"));
    assert_eq!(b.sent.borrow().len(), 1);
}
#[test]
fn broker_records_define_fills_and_positions() {
    let t = now();
    let a = desk(t);
    let mut b = Broker::default();
    let s = sync(&a, &b).unwrap();
    let (action, key) = plan(&a, &b, &s, t).unwrap().unwrap();
    assert_eq!(action, "buy");
    run_order(&a, &b, &s, action, &key, false).unwrap();
    let order = b.sent.borrow()[0].clone();
    assert_eq!(order["position_intent"], "buy_to_open");
    assert_eq!(order["time_in_force"], "day");
    assert_eq!(order["limit_price"], "0.09");
    let sym = order["symbol"].as_str().unwrap();
    assert!(s["fills"].as_array().unwrap().is_empty());
    b.orders.push(json!({"id":"o1","client_order_id":order["client_order_id"],"status":"accepted","symbol":sym}));
    let open = sync(&a, &b).unwrap();
    assert_eq!(open["blocked"], true);
    b.orders[0] = json!({"id":"o1","client_order_id":order["client_order_id"],"status":"filled","side":"buy","symbol":sym,"filled_at":time(t),"filled_qty":"1"});
    b.fills.push(json!({"id":"f1","order_id":"o1","price":"0.09","qty":"1","transaction_time":time(t),"symbol":sym,"side":"buy"}));
    b.positions.push(
        json!({"asset_class":"us_option","symbol":sym,"qty":"1","qty_available":"1","side":"long"}),
    );
    let _ = sync(&a, &b).unwrap();
    let held = sync(&a, &b).unwrap();
    assert_eq!(held["fills"].as_array().unwrap().len(), 1);
    assert_eq!(held["positions"].as_array().unwrap().len(), 1);
    assert!(plan(&a, &b, &held, t).unwrap().is_none());
    b.dates = [0, 1, 2, 5]
        .into_iter()
        .map(|i| json!({"date":day(t+i*86400).to_string()}))
        .collect();
    let future = t + 5 * 86400;
    assert!(plan(&a, &b, &held, future - 1).unwrap().is_none());
    assert_eq!(
        plan(&a, &b, &held, future).unwrap(),
        Some(("sell", sym.into()))
    );
    let mut external = held.clone();
    external["orders"][0]["client_order_id"] = json!("external");
    assert!(plan(&a, &b, &external, future).unwrap().is_none());
    a.db().unwrap().action_pause(t, true).unwrap();
    run_order(&a, &b, &held, "sell", sym, false).unwrap();
    assert_eq!(b.sent.borrow()[1]["position_intent"], "sell_to_close");
    assert_eq!(b.sent.borrow()[1]["limit_price"], "0.08");
}
#[test]
fn stale_closed_paused_and_different_account_are_blocked() {
    let t = now();
    let a = desk(t);
    let key = candidate(t).key();
    let mut b = Broker {
        stale: true,
        ..Default::default()
    };
    let s = sync(&a, &b).unwrap();
    assert!(run_order(&a, &b, &s, "buy", &key, false)
        .unwrap_err()
        .contains("stale"));
    b.stale = false;
    b.closed = true;
    let s = sync(&a, &b).unwrap();
    assert!(run_order(&a, &b, &s, "buy", &key, false).is_err());
    b.closed = false;
    let s = sync(&a, &b).unwrap();
    a.db().unwrap().action_pause(t, true).unwrap();
    assert!(run_order(&a, &b, &s, "buy", &key, false).is_err());
    put(&a.db().unwrap().conn, "binding", &"other").unwrap();
    assert!(sync(&a, &b).unwrap_err().contains("changed"));
    assert!(b.sent.borrow().is_empty());
}

#[test]
fn paper_risk_increase_is_bound_to_both_versions() {
    let a = Arc::new(desk(now()));
    let mut cfg = a.db().unwrap().config().unwrap();
    let old = cfg.risk;
    cfg.risk.entry_bps = 300;
    let mut request = json!({"action":"settings","config":cfg});
    assert!(dispatch(&a, &request).unwrap_err().contains("Confirm"));
    request["confirmed_risk"] = json!({"before":old,"after":cfg.risk});
    dispatch(&a, &request).unwrap();
    assert_eq!(
        dispatch(&a, &json!({"action":"state"})).unwrap()["budget"],
        1500
    );
    request["config"]["risk"]["entry_bps"] = json!(400);
    assert!(dispatch(&a, &request).is_err());
    request["config"]["risk"]["entry_bps"] = json!(100);
    dispatch(&a, &request).unwrap();
    assert_eq!(a.db().unwrap().config().unwrap().risk.entry_bps, 100);
}

#[test]
fn review_preserves_age_and_only_refreshes_current_evidence() {
    let t = DEMO_START;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    let mut r = candidate(t);
    r.verified = false;
    db.save_batch(
        Batch {
            rows: vec![r.clone()],
            ..Default::default()
        },
        t,
    )
    .unwrap();
    db.verify_row(&r.key(), t + 40).unwrap();
    let key = id(&r.ticker, t + 40);
    let reviewed = ops::reviewed_row(&db, &key, t + 41).unwrap();
    assert_eq!(reviewed.event_at, r.event_at);
    assert!(reviewed.option.is_none() && reviewed.stock.is_none());
    assert!(ops::reviewed_row(&db, &r.key(), t + 41).is_err());
    assert!(ops::reviewed_row(&db, &key, t + 172801).is_err());
}

pub(crate) fn stock_row(t: i64) -> Row {
    let mut r = candidate(t);
    r.ticker = "EQTY".into();
    r.option = None;
    r.signals = [Some(0.4), None, None, None, None, Some(0.8)];
    r.stock = Some(equity::Stock {
        iex: equity::Iex {
            bid: 9999,
            ask: 10_000,
            size: 2,
            quote_at: t,
        },
        fractionable: true,
        alpha_pure: 1.2,
        opt_weight: 0.1,
        reserve_fraction: 0.02,
        base_exit_bid: 10500,
        stress_exit_bid: 10300,
    });
    r
}

#[test]
fn equity_orders_use_optimizer_and_reconcile_the_exact_available_position() -> R<()> {
    let t = now();
    let a = desk(t);
    let r = stock_row(t);
    let key = r.key();
    a.db()?.save_batch(
        Batch {
            rows: vec![r.clone()],
            ..Default::default()
        },
        t,
    )?;
    let mut broker = Broker::default();
    let s = sync(&a, &broker)?;
    let state = a.db()?.snapshot(t)?;
    let mut preview = alpaca::preview(&state, "buy_stock", &key)?;
    assert_eq!(preview.qty, "0.09");
    assert_eq!(preview.debit, Some(900));
    assert_eq!(preview.ask, Some(10000));
    assert_eq!(preview.bid, Some(9999));
    assert_eq!(plan(&a, &broker, &s, t)?, Some(("buy_stock", key.clone())));
    preview.qty = "1".into();
    assert!(alpaca::run_order(&a, &broker, &s, "buy_stock", &key, Some(&preview)).is_err());
    broker.whole_only = true;
    assert!(run_order(&a, &broker, &s, "buy_stock", &key, false).is_err());
    broker.whole_only = false;
    broker.stale = true;
    assert!(run_order(&a, &broker, &s, "buy_stock", &key, false).is_err());
    broker.stale = false;
    assert!(broker.sent.borrow().is_empty());
    run_order(&a, &broker, &s, "buy_stock", &key, false)?;
    let buy = broker.sent.borrow()[0].clone();
    assert_eq!(buy["qty"], "0.09");
    assert_eq!(buy["limit_price"], "100.00");
    assert_eq!(buy["type"], "limit");
    assert_eq!(buy["time_in_force"], "day");
    assert_eq!(buy["position_intent"], "buy_to_open");
    assert!(buy.get("notional").is_none());
    broker.orders.push(
        json!({"id":"eq1","client_order_id":buy["client_order_id"],"status":"filled",
        "symbol":"EQTY","side":"buy","filled_at":time(t),"filled_qty":"0.09000"}),
    );
    broker.positions.push(json!({"asset_class":"us_equity","symbol":"EQTY","side":"long","qty":"0.090000000","qty_available":"0.09"}));
    broker.dates = (0..=3)
        .map(|i| json!({"date":day(t+i*86400).to_string()}))
        .collect();
    let held = sync(&a, &broker)?;
    let exit = t + 3 * 86400;
    assert!(plan(&a, &broker, &held, exit - 1)?.is_none());
    assert_eq!(
        plan(&a, &broker, &held, exit)?,
        Some(("sell", "EQTY".into()))
    );
    let mut mismatched = held.clone();
    mismatched["positions"][0]["qty_available"] = json!("0.08");
    assert!(plan(&a, &broker, &mismatched, exit)?.is_none());
    let approval = alpaca::preview(&a.db()?.snapshot(t)?, "sell", "EQTY")?;
    a.db()?.action_pause(t, true)?;
    alpaca::run_order(&a, &broker, &held, "sell", "EQTY", Some(&approval))?;
    let sell = broker.sent.borrow()[1].clone();
    assert_eq!(sell["position_intent"], "sell_to_close");
    assert_eq!(sell["qty"], "0.09");
    assert_eq!(sell["limit_price"], "99.99");
    Ok(())
}

#[test]
fn ranking_compares_actual_stressed_dollars_and_respects_options_permission() -> R<()> {
    let t = now();
    let a = desk(t);
    let broker = Broker::default();
    let mut r = stock_row(t);
    r.stock.as_mut().unwrap().stress_exit_bid = 10100; // 9 cents on $9 vs 15 cents on $9
    a.db()?.save_batch(
        Batch {
            rows: vec![r.clone()],
            ..Default::default()
        },
        t,
    )?;
    let mut s = sync(&a, &broker)?;
    let p = alpaca::preview(&a.db()?.snapshot(t)?, "buy", &candidate(t).key())?;
    assert_eq!(p.ticker, "ALDR");
    assert_eq!(p.symbol, occ(&candidate(t))?);
    assert_eq!((p.bid, p.ask, p.debit), (Some(8), Some(9), Some(900)));
    assert_eq!(plan(&a, &broker, &s, t)?, Some(("buy", candidate(t).key())));
    s["account"]["options_trading_level"] = json!(0);
    assert_eq!(plan(&a, &broker, &s, t)?, Some(("buy_stock", r.key())));
    assert!(plan(&a, &broker, &s, t + 901)?.is_none());
    assert!(broker.sent.borrow().is_empty());
    Ok(())
}

#[test]
fn long_stock_requires_positive_alpha_weight_and_verified_fresh_event() -> R<()> {
    let t = DEMO_START;
    let mut r = stock_row(t);
    let b = Book::default();
    let risk = risk::Risk::default();
    let ticket = |r: &Row| equity::gate(r, &b, t, risk);
    assert_eq!(ticket(&r)?.qty, "0.09");
    r.stock.as_mut().unwrap().opt_weight = 0.01;
    assert_eq!(ticket(&r)?.qty, "0.049");
    r.stock.as_mut().unwrap().opt_weight = -0.1;
    assert!(ticket(&r).is_err());
    r.stock.as_mut().unwrap().opt_weight = 0.05;
    r.stock.as_mut().unwrap().alpha_pure = -0.1;
    assert!(ticket(&r).is_err());
    r.stock.as_mut().unwrap().alpha_pure = 0.2;
    r.verified = false;
    assert!(ticket(&r).is_err());
    r.verified = true;
    r.stock.as_mut().unwrap().iex.quote_at -= 6;
    assert!(ticket(&r).is_err());
    assert!(equity::quantity(&json!("-0.25")).is_err());
    assert!(equity::quantity(&json!("1.0000000001")).is_err());
    assert_eq!(
        equity::quantity_string(equity::quantity(&json!("0.000000001"))?),
        "0.000000001"
    );
    Ok(())
}

/// One private workspace per restart test. The broker is always a test double.
struct Isolated(PathBuf);
impl Isolated {
    fn new() -> R<Self> {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(err)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!("dg-restart-{}-{suffix}", std::process::id()));
        std::fs::create_dir(&root).map_err(err)?;
        Ok(Self(root))
    }
    fn open(&self) -> R<App> {
        App::new(self.0.clone(), false)
    }
}
impl Drop for Isolated {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn restart_and_read_only_check_never_resubmit_or_clear_an_uncertain_order() -> R<()> {
    for timeout in [false, true] {
        let root = Isolated::new()?;
        let t = now();
        let key = candidate(t).key();
        let mut broker = Broker {
            scheduled: true,
            timeout,
            invalid_ack: !timeout,
            ..Default::default()
        };
        {
            let app = root.open()?;
            put(&app.db()?.conn, "config", &desk(t).db()?.config()?)?;
            app.db()?.save_batch(
                Batch {
                    rows: vec![candidate(t)],
                    ..Default::default()
                },
                t,
            )?;
            let s = sync(&app, &broker)?;
            let (action, recommended) = plan(&app, &broker, &s, t)?.unwrap();
            assert_eq!(recommended, key);
            assert!(run_order(&app, &broker, &s, action, &key, true).is_err());
        }
        let sent = broker.sent.borrow()[0].clone();
        let cid = sent["client_order_id"].clone();
        let app = root.open()?;
        let s = sync(&app, &broker)?;
        assert_eq!(s["unresolved"], json!([cid]));
        assert!(plan(&app, &broker, &s, now())?.is_none());
        assert!(run_order(&app, &broker, &s, "buy", &key, false).is_err());
        broker.recovery = Some(
            json!({"id":"r","status":"canceled","client_order_id":cid,"side":"buy","symbol":sent["symbol"]}),
        );
        let preflight = alpaca::check(&root.0, &broker)?;
        assert_eq!(preflight["unresolved"], 0);
        assert_eq!(preflight["workspace_binding_matched"], true);
        let terminal = || -> R<bool> {
            app.db()?
                .conn
                .query_row("SELECT terminal FROM intents", [], |r| r.get(0))
                .map_err(err)
        };
        assert!(!terminal()?);
        let recovered = sync(&app, &broker)?;
        assert!(terminal()?);
        assert_eq!(recovered["blocked"], false);
        assert!(plan(&app, &broker, &recovered, now())?.is_none());
        assert!(run_order(&app, &broker, &recovered, "buy", &key, false).is_err());
        assert_eq!(broker.sent.borrow().len(), 1);
        assert!(recovered["fills"].as_array().unwrap().is_empty());
    }
    Ok(())
}

#[test]
fn scheduled_orders_require_process_and_settings_and_only_exit_owned_quantity() -> R<()> {
    let t = now();
    let a = desk(t);
    let mut broker = Broker::default();
    let s = sync(&a, &broker)?;
    let (action, key) = plan(&a, &broker, &s, t)?.unwrap();
    assert!(run_order(&a, &broker, &s, action, &key, true).is_err());
    broker.scheduled = true;
    let approved = a.db()?.config()?;
    let mut legacy = json!(approved);
    legacy
        .as_object_mut()
        .unwrap()
        .remove("scheduled_long_orders");
    legacy["automation"] = json!(true);
    put(&a.db()?.conn, "config", &legacy)?;
    assert!(!a.db()?.config()?.scheduled_long_orders);
    assert!(plan(&a, &broker, &s, t)?.is_none());
    assert!(run_order(&a, &broker, &s, action, &key, true).is_err());
    assert!(broker.sent.borrow().is_empty());
    put(&a.db()?.conn, "config", &approved)?;
    run_order(&a, &broker, &s, action, &key, true)?;
    let buy = broker.sent.borrow()[0].clone();
    let sym = buy["symbol"].as_str().unwrap();
    let entry = t - 6 * 86400;
    broker.orders.push(json!({"id":"own","client_order_id":buy["client_order_id"],"status":"filled","side":"buy","symbol":sym,"filled_at":time(entry),"filled_qty":"1"}));
    broker.positions.push(
        json!({"symbol":sym,"side":"long","asset_class":"us_option","qty":"1","qty_available":"1"}),
    );
    broker.dates = [0, 1, 2, 3, 6]
        .into_iter()
        .map(|d| json!({"date":day(entry+d*86400).to_string()}))
        .collect();
    a.db()?.action_pause(t, true)?;
    let held = sync(&a, &broker)?;
    let (exit, symbol) = plan(&a, &broker, &held, t)?.unwrap();
    assert_eq!((exit, symbol.as_str()), ("sell", sym));
    broker.stale = true;
    assert!(run_order(&a, &broker, &held, exit, &symbol, true).is_err());
    broker.stale = false;
    run_order(&a, &broker, &held, exit, &symbol, true)?;
    let sale = broker.sent.borrow()[1].clone();
    assert_eq!(sale["side"], "sell");
    assert_eq!(sale["qty"], "1");
    assert_eq!(sale["limit_price"], "0.08");
    broker.orders.insert(0,json!({"id":"sale","status":"expired","client_order_id":sale["client_order_id"],"symbol":sym,"side":"sell","filled_qty":"0"}));
    let expired = sync(&a, &broker)?;
    assert!(plan(&a, &broker, &expired, t)?.is_none());
    assert!(run_order(&a, &broker, &expired, exit, &symbol, true).is_err());
    assert_eq!(broker.sent.borrow().len(), 2);
    Ok(())
}

#[test]
fn passive_health_detects_stopped_scheduler_without_opening_a_writer() -> R<()> {
    use health::Notice;
    let root = Isolated::new()?;
    assert!(health::inspect(&root.0, now()).is_err());
    assert!(!root.0.join("deepgreen.sqlite3").exists());
    let a = root.open()?;
    put(&a.db()?.conn, "config", &desk(now()).db()?.config()?)?;
    let b = Broker::default();
    let synced = sync(&a, &b)?["synced"].as_i64().unwrap();
    put(&a.db()?.conn, "last_scan", &synced)?;
    put(
        &a.db()?.conn,
        "paper_runtime",
        &json!({"sync":true,"armed":true}),
    )?;
    let recent = health::inspect(&root.0, synced + 90)?;
    assert!(recent.healthy && recent.scheduled_orders_armed);
    let stale = health::inspect(&root.0, synced + 91)?;
    assert!(!stale.healthy && !stale.scheduled_orders_armed);
    assert!(stale.issues.contains(&Notice::SchedulerStale));
    assert!(stale.issues.contains(&Notice::SyncStale));
    assert!(health::history(&a.db()?.conn, false)?.is_empty());
    assert!(b.sent.borrow().is_empty());
    put(&a.db()?.conn, "paper_error", &"private failure detail")?;
    put(&a.db()?.conn, "paper_feed_error", &true)?;
    let failed = health::inspect(&root.0, synced + 20)?;
    assert!(failed.issues.contains(&Notice::SyncError));
    assert!(failed.issues.contains(&Notice::FeedFailed));
    assert!(!json!(failed).to_string().contains("private failure detail"));
    assert!(!json!(failed).to_string().contains("500.00"));
    Ok(())
}

#[test]
fn fill_and_status_notifications_are_local_deduplicated_and_retriable() -> R<()> {
    use health::Notice;
    let t = now();
    let a = desk(t);
    put(&a.db()?.conn, "last_scan", &t)?;
    let mut b = Broker::default();
    b.fills.push(json!({"id":"old","transaction_time":time(t-3600),"price":"100.00","qty":"1","symbol":"OLD"}));
    b.orders
        .push(json!({"id":"old-rejection","status":"rejected","symbol":"OLD"}));
    sync(&a, &b)?;
    sync(&a, &b)?;
    assert!(health::history(&a.db()?.conn, false)?.is_empty());
    b.orders
        .insert(0, json!({"id":"new","status":"rejected","symbol":"NEW"}));
    b.fills.push(
        json!({"id":"new","transaction_time":time(t),"symbol":"NEW","price":"42.51","qty":"0.011"}),
    );
    for _ in 0..3 {
        sync(&a, &b)?;
    }
    let mut calls = Vec::new();
    notifications::poll(&a, t + 2, |n| {
        assert!(a.db.try_lock().is_ok());
        calls.push(n);
        if n == Notice::Fill {
            Err("os unavailable".into())
        } else {
            Ok(())
        }
    })?;
    assert_eq!(calls, vec![Notice::Fill, Notice::Rejected]);
    let history = health::history(&a.db()?.conn, false)?;
    assert_eq!(history.len(), 2);
    assert!(!json!(history).to_string().contains("NEW"));
    assert!(health::assess(&a.db()?.conn, t + 3)?
        .issues
        .contains(&Notice::DeliveryFailed));
    notifications::poll(&a, t + 30, |_| panic!("Do not retry yet"))?;
    calls.clear();
    notifications::poll(&a, t + 62, |n| {
        calls.push(n);
        Ok(())
    })?;
    assert_eq!(calls, vec![Notice::Fill]);
    assert!(!health::assess(&a.db()?.conn, t + 63)?
        .issues
        .contains(&Notice::DeliveryFailed));
    let mut cfg = a.db()?.config()?;
    cfg.desktop_alerts = false;
    put(&a.db()?.conn, "config", &cfg)?;
    b.orders.insert(
        0,
        json!({"id":"expired","status":"expired","side":"sell","symbol":"NEW"}),
    );
    sync(&a, &b)?;
    notifications::poll(&a, t + 64, |_| panic!("No delivery while disabled"))?;
    assert_eq!(health::history(&a.db()?.conn, false)?[0]["delivery"], "off");
    cfg.desktop_alerts = true;
    put(&a.db()?.conn, "config", &cfg)?;
    notifications::poll(&a, t + 65, |_| panic!("Do not replay disabled alerts"))?;
    Ok(())
}

#[test]
fn partial_fills_working_exits_and_expiration_require_operator_attention() -> R<()> {
    use health::Notice;
    let t = now();
    let a = desk(t);
    let mut b = Broker::default();
    put(&a.db()?.conn, "last_scan", &t)?;
    let s = sync(&a, &b)?;
    let mut option = candidate(t);
    let key = option.key();
    run_order(&a, &b, &s, "buy", &key, false)?;
    let purchase = b.sent.borrow()[0].clone();
    let sym = purchase["symbol"].as_str().unwrap();
    let entry = t - 20 * 86400;
    b.orders.push(json!({"id":"owned","client_order_id":purchase["client_order_id"],"status":"filled","symbol":sym,"side":"buy","filled_qty":"1","filled_at":time(entry)}));
    b.positions.push(
        json!({"symbol":sym,"side":"long","asset_class":"us_option","qty":"1","qty_available":"1"}),
    );
    sync(&a, &b)?;
    assert!(health::assess(&a.db()?.conn, t + 2)?
        .issues
        .contains(&Notice::ExitMissed));
    option.option.as_mut().unwrap().expiry = (day(t) + chrono::Duration::days(10)).to_string();
    b.positions[0]["symbol"] = json!(occ(&option)?);
    let held = sync(&a, &b)?;
    let warnings = health::assess(&a.db()?.conn, t + 2)?.issues;
    assert!(warnings.contains(&Notice::Expiring) && warnings.contains(&Notice::Unmanaged));
    assert!(plan(&a, &b, &held, t)?.is_none());
    b.positions = vec![
        json!({"symbol":"EQTY","side":"long","asset_class":"us_equity","qty":"0.02","qty_available":"0"}),
    ];
    b.orders.insert(0,json!({"id":"partial","symbol":"EQTY","status":"partially_filled","filled_qty":"0.01","side":"sell"}));
    let working = sync(&a, &b)?;
    assert!(plan(&a, &b, &working, t)?.is_none());
    assert!(run_order(&a, &b, &working, "sell", "EQTY", false).is_err());
    let warnings = health::assess(&a.db()?.conn, t + 2)?.issues;
    assert!(warnings.contains(&Notice::PartialFill));
    assert!(warnings.contains(&Notice::ExitWorking));
    let mut calls = Vec::new();
    for i in 2..7 {
        notifications::poll(&a, t + i, |n| {
            calls.push(n);
            Ok(())
        })?;
    }
    assert_eq!(calls, vec![Notice::PartialFill, Notice::ExitWorking]);
    assert_eq!(b.sent.borrow().len(), 1);
    Ok(())
}

#[test]
fn scheduled_refresh_never_reuses_a_superseded_or_aged_approval() -> R<()> {
    let t = DEMO_START;
    let mut r = stock_row(t);
    r.verified = false;
    let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
    db.save_batch(
        Batch {
            rows: vec![r.clone()],
            ..Default::default()
        },
        t,
    )?;
    assert!(ops::manual_reviews(&db, t)?.is_empty());
    db.verify_row(&r.key(), t + 1)?;
    let approved = ops::manual_reviews(&db, t + 2)?;
    let item = &approved["EQTY"];
    assert!(item.verified && item.option.is_none() && item.stock.is_none());
    assert_eq!(item.event_at, r.event_at);
    assert_eq!(item.at, t + 1);
    assert_eq!(item.signals[..5], r.signals[..5]);
    assert_eq!(item.signals[5], None);
    assert!(ops::manual_reviews(&db, r.event_at + 172801)?.is_empty());
    r.at = t + 3;
    db.save_batch(
        Batch {
            rows: vec![r],
            ..Default::default()
        },
        t + 3,
    )?;
    assert!(ops::manual_reviews(&db, t + 4)?.is_empty());
    Ok(())
}

#[test]
fn rechecks_use_original_quote_quality_and_invalidate_changed_allocations() -> R<()> {
    let t = now();
    let a = desk(t);
    let b = Broker::default();
    let mut r = stock_row(t);
    r.stock.as_mut().unwrap().iex.quote_at = t - 5;
    a.db()?.save_batch(
        Batch {
            rows: vec![r.clone()],
            ..Default::default()
        },
        t,
    )?;
    let s = sync(&a, &b)?;
    let state = a.db()?.snapshot(t + 1)?;
    let stock = state["rankings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["key"] == r.key())
        .unwrap();
    assert_eq!(stock["stock_gate"], "Check quote");
    assert_eq!(stock["stock_requestable"], true);
    let approval = alpaca::preview(&state, "buy_stock", &r.key())?;
    assert!(alpaca::preview(&a.db()?.snapshot(t + 901)?, "buy_stock", &r.key()).is_err());
    let mut cfg = a.db()?.config()?;
    cfg.risk_aversion = 4.0;
    archive_schema::save_settings(&mut a.db()?.conn, &cfg, t)?;
    assert!(alpaca::preview(&a.db()?.snapshot(t)?, "buy_stock", &r.key()).is_err());
    assert_eq!(plan(&a, &b, &s, t)?.unwrap().0, "buy");
    assert!(alpaca::run_order(&a, &b, &s, "buy_stock", &r.key(), Some(&approval)).is_err());
    assert!(b.sent.borrow().is_empty());
    Ok(())
}

#[test]
fn screen_history_keeps_prepared_and_real_feeds_separate() -> R<()> {
    let t = DEMO_START;
    let mut db = Store::open(std::path::Path::new(":memory:"), false)?;
    for (index, feed) in ["indicative", "opra", "prepared", "indicative"]
        .iter()
        .enumerate()
    {
        let at = t + index as i64;
        let mut scan = screen::Screen::new("ALDR", feed, at);
        scan.listed = 3;
        scan.reviewed = true;
        scan.qualified = 2;
        scan.reject("Spread");
        scan.fits_500 = 1;
        scan.fits_budget = 2;
        scan.spendable_cents = 2000;
        scan.selected_ask_cents = Some(12);
        scan.stock_outcome = "No long allocation".into();
        scan.outcome = "Weak edge".into();
        let report = json!({
            "panel":20,"source":if *feed=="prepared" {"prepared"} else {"live"},
            "symbols":[scan],"excluded_before_inference":["SHORT"]
        });
        db.save_screened_batch(
            Batch {
                rows: vec![candidate(at)],
                ..Default::default()
            },
            at,
            Some(&report),
        )?;
    }
    let report = screen::report(&db.conn)?;
    let feed = &report["by_feed"]["indicative"];
    assert_eq!(feed["runs"], 2);
    assert_eq!(feed["excluded_before_inference"], 2);
    assert_eq!(feed["rejected"]["Spread"], 2);
    assert_eq!(feed["stock_outcomes"]["No long allocation"], 2);
    assert_eq!(feed["fits_500"], 2);
    assert_eq!(feed["selected_fits_500"], 0);
    assert_eq!(feed["selected_fits_budget"], 2);
    assert_eq!(report["by_feed"]["opra"]["listed"], 3);
    assert_eq!(report["by_feed"]["prepared"]["listed"], 3);
    assert_eq!(report["local_paper_fills"], 0);
    assert_eq!(report["local_paper_orders_by_status"], json!({}));
    Ok(())
}

#[test]
fn fewer_stressed_cents_can_win_on_return_per_dollar() -> R<()> {
    let t = now();
    let app = desk(t);
    let mut r = stock_row(t);
    let stock = r.stock.as_mut().unwrap();
    stock.opt_weight = 0.01;
    stock.stress_exit_bid = 10200;
    let ticket = stock.ticket(&Book::default(), risk::Risk::default())?;
    assert_eq!((ticket.stress_net, ticket.debit_cents), (9, 490));
    let option = candidate(t).option.unwrap();
    assert_eq!((option.stress_net, option.ask * 100), (15, 900));
    let key = r.key();
    app.db()?.save_batch(
        Batch {
            rows: vec![r],
            ..Default::default()
        },
        t,
    )?;
    let broker = Broker::default();
    let snap = sync(&app, &broker)?;
    assert_eq!(plan(&app, &broker, &snap, t)?, Some(("buy_stock", key)));
    assert!(alpaca::close_quantity(
        &json!({"symbol":"EQTY","asset_class":"us_equity","side":"long","qty":"1"})
    )
    .is_err());
    Ok(())
}

#[test]
fn scheduled_model_only_entries_are_bound_to_one_live_run_and_agent_outage() -> R<()> {
    for stock in [true, false] {
        let t = now();
        let app = desk(t - 10);
        let mut broker = Broker {
            scheduled: true,
            offline: true,
            ..Default::default()
        };
        let mut r = if stock { stock_row(t) } else { candidate(t) };
        let side = if stock { 1. } else { -1. };
        r.signals = [None, None, None, None, None, Some(side * 0.8)];
        r.verified = false;
        r.event_at = t - 60;
        let key = r.key();
        let mut cfg = app.db()?.config()?;
        cfg.alpha_fallback = true;
        {
            let mut db = app.db()?;
            // Isolated mock desk, no other competing reviewed observations.
            db.conn.execute("DELETE FROM obs", []).map_err(err)?;
            put(&db.conn, "config", &cfg)?;
            db.save_batch(
                Batch {
                    rows: vec![r.clone()],
                    ..Default::default()
                },
                t,
            )?;
        }
        let snap = sync(&app, &broker)?;
        assert!(
            plan(&app, &broker, &snap, t)?.is_none(),
            "an import alone must not qualify"
        );
        let proof = evidence::Basis {
            model: cfg.model.clone(),
            alpha: 1.2 * side,
            weight: 0.1 * side,
            filing: None,
        };
        let mut invalid = proof.clone();
        invalid.weight *= -1.;
        put(
            &app.db()?.conn,
            "paper_basis",
            &json!({(key.clone()):invalid}),
        )?;
        assert!(plan(&app, &broker, &snap, t)?.is_none());
        put(
            &app.db()?.conn,
            "paper_basis",
            &json!({(key.clone()):proof}),
        )?;
        let (action, chosen) = plan(&app, &broker, &snap, t)?.unwrap();
        assert_eq!(chosen, key);
        assert_eq!(action, if stock { "buy_stock" } else { "buy" });
        assert!(plan(&app, &broker, &snap, t + 901)?.is_none());
        let view = app.db()?.snapshot(t)?;
        assert_eq!(view["rankings"][0]["scheduled_candidate"], true);
        assert_eq!(view["rankings"][0]["row"]["verified"], false);
        assert!(alpaca::preview(&view, action, &key).is_err());
        broker.offline = false;
        assert!(run_order(&app, &broker, &snap, action, &key, true).is_err());
        broker.offline = true;
        cfg.alpha_fallback = false;
        put(&app.db()?.conn, "config", &cfg)?;
        assert!(run_order(&app, &broker, &snap, action, &key, true).is_err());
        cfg.alpha_fallback = true;
        put(&app.db()?.conn, "config", &cfg)?;
        assert!(broker.sent.borrow().is_empty());
        run_order(&app, &broker, &snap, action, &key, true)?;
        assert_eq!(broker.sent.borrow()[0]["side"], "buy");
        assert_eq!(
            broker.sent.borrow()[0]["qty"],
            if stock { "0.09" } else { "1" }
        );
    }
    Ok(())
}

#[test]
fn model_only_input_uses_exchange_days_without_extending_the_age_of_a_filing() {
    let at = |date: &str| {
        DateTime::parse_from_rfc3339(&format!("{date}T15:00:00Z"))
            .unwrap()
            .timestamp()
    };
    let mut r = stock_row(at("2026-12-14"));
    r.event_at = at("2026-12-11");
    assert!(!r.input_current(r.at));
    r.verified = false;
    r.signals[..5].fill(None);
    assert!(r.input_current(r.at));
    assert!(!r.input_current(at("2026-12-15")));
}
