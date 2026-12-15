use super::*;
use crate::alpaca::{occ, plan, run_order, sync, Api};
use chrono::DateTime;
use std::cell::RefCell;

fn time(t: i64) -> String {
    DateTime::from_timestamp(t, 0).unwrap().to_rfc3339()
}
fn candidate(t: i64) -> Row {
    let mut row = fixtures(t)
        .rows
        .into_iter()
        .find(|r| r.at == t && r.ticker == "ALDR")
        .unwrap();
    row.signals = [Some(-0.7), None, None, None, None, None];
    let q = row.option.as_mut().unwrap();
    q.right = "put".into();
    q.delta = -0.42;
    q.feed = "indicative".into();
    row
}
fn desk(t: i64) -> App {
    let mut app = App::new(PathBuf::new(), true).unwrap();
    app.demo = false;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    put(
        &db.conn,
        "config",
        &Settings {
            alpaca: true,
            indicative: true,
            automation: true,
            ..Settings::initial()
        },
    )
    .unwrap();
    db.save_batch(
        Batch {
            rows: vec![candidate(t)],
            ..Batch::default()
        },
        t,
    )
    .unwrap();
    app.db = Mutex::new(db);
    app
}
#[test]
fn sample_is_isolated_and_cannot_trade() {
    let a = Arc::new(App::new(PathBuf::new(), true).unwrap());
    assert_eq!(
        dispatch(&a, &json!({"action":"state"})).unwrap()["rankings"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
    for action in ["buy", "sell", "sync", "settings", "import", "scheduled"] {
        assert!(dispatch(&a, &json!({"action":action})).is_err())
    }
    a.tick().unwrap();
    assert_eq!(a.time().unwrap(), DEMO_START + 60);
}
#[test]
fn screens_cost_quote_and_drawdown() {
    let t = DEMO_START;
    let mut row = candidate(t);
    let mut b = Book::default();
    assert_eq!(budget(&b), 1000);
    assert_eq!(gate(&row, &b, t, false, true), "Paper eligible");
    assert_eq!(gate(&row, &b, t, false, false), "Check quote");
    assert_eq!(gate(&row, &b, t + 6, false, true), "Check quote");
    row.option.as_mut().unwrap().ask = 10;
    row.option.as_mut().unwrap().bid = 9;
    assert_eq!(gate(&row, &b, t, false, true), "Cost limit");
    b.cash = 47000;
    assert_eq!(gate(&row, &b, t, false, true), "Risk pause");
    b.cash = 50000;
    b.date = day(t).to_string();
    b.daily = -1000;
    assert_eq!(gate(&row, &b, t, false, true), "Risk pause");
}
#[test]
fn data_is_immutable_and_batches_are_atomic() {
    let t = DEMO_START;
    let a = desk(t);
    let mut db = a.db().unwrap();
    let row = candidate(t);
    let mut batch = Batch {
        rows: vec![row.clone()],
        ..Batch::default()
    };
    assert_eq!(db.save_batch(batch.clone(), t).unwrap(), 0);
    batch.rows[0].at = t + 1;
    assert!(db.save_batch(batch.clone(), t).is_err());
    batch.rows[0].at = t;
    batch.rows[0].verified = false;
    let mut other = row.clone();
    other.ticker = "OTHR".into();
    batch.rows.insert(0, other);
    assert!(db.save_batch(batch, t).is_err());
    assert_eq!(db.data().unwrap().rows.len(), 1);
    assert!(db.save_batch(fixtures(t), t).is_err());
    assert!(db
        .save_batch(
            Batch {
                outcomes: vec![Outcome {
                    ticker: row.ticker,
                    at: t,
                    known: t + 2,
                    excess_bps: 0.
                }],
                ..Default::default()
            },
            t
        )
        .is_err());
}
#[test]
fn rank_study_uses_only_observable_outcomes_and_first_verified_rows() {
    let t = DEMO_START;
    let mut b = Batch::default();
    for (i, name) in ["AAA", "BBB", "CCC", "DDD", "EEE"].iter().enumerate() {
        let mut r = candidate(t);
        r.ticker = name.to_string();
        r.signals[0] = Some((i / 2) as f64 * 0.4);
        b.outcomes.push(Outcome {
            ticker: r.ticker.clone(),
            at: t,
            known: t + 20,
            excess_bps: r.score() * 100.,
        });
        b.rows.push(r.clone());
        r.at += 1;
        r.signals[0] = Some(-1.0);
        b.rows.push(r);
    }
    assert_eq!(research(&b, t + 19)["tests"][0]["n"], 0);
    let s = research(&b, t + 20);
    assert_eq!(s["tests"][0]["n"], 5);
    assert_eq!(s["tests"][0]["ic"], 1.0);
    assert_eq!(s["tests"][0]["spread"], 80.0);
}
#[test]
fn clock_and_filing_filter() {
    let monday = DEMO_START - 15 * 3600 - 900;
    assert_eq!(ops::schedule(monday + 13 * 3600 - 1), None);
    assert_eq!(ops::schedule(monday + 13 * 3600), Some("daily"));
    assert_eq!(
        ops::schedule(monday + 5 * 86400 + 15 * 3600),
        Some("research")
    );
    assert_eq!(ops::schedule(monday + 6 * 86400 + 15 * 3600), None);
    let v = json!({"name":"Example","filings":{"recent":{"form":["10-Q/A","OTHER"],"accessionNumber":["0000000001-26-000002","0000000001-26-000003"]}}});
    let rows = ops::parse_sec(&v, "0000000001").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["link"],"https://www.sec.gov/Archives/edgar/data/1/000000000126000002/0000000001-26-000002-index.html");
}
#[derive(Default)]
struct Broker {
    sent: RefCell<Vec<Value>>,
    orders: Vec<Value>,
    fills: Vec<Value>,
    positions: Vec<Value>,
    timeout: bool,
    stale: bool,
    closed: bool,
    dates: Vec<Value>,
    recovery: Option<Value>,
}
impl Api for Broker {
    fn send(&self, path: &str, body: Option<&Value>) -> R<Value> {
        let t = now();
        let r = candidate(t);
        let sym = occ(&r)?;
        if let Some(o) = body {
            assert_eq!(path, "/v2/orders");
            self.sent.borrow_mut().push(o.clone());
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
            x if x.starts_with("/v2/stocks/quotes/latest?") => {
                json!({"quotes":{"ALDR":{"bp":10.0,"ap":10.02,"t":time(t)}}})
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
    b.positions
        .push(json!({"asset_class":"us_option","symbol":sym,"qty":"1","side":"long"}));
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
fn pricing_example_and_invalid_volatility() {
    use crate::pricing::american;
    for (spot, days, iv, result) in [
        (10., 35, 0.4, 0.4764),
        (9.70, 28, 0.40, 0.5853),
        (9.70, 28, 0.24, 0.4215),
    ] {
        assert!(
            (american("put", spot, 10., days, iv, 0.04, 1200).unwrap() - result).abs() < 0.00005
        );
    }
    assert!(american("put", 10., 10., 30, f64::NAN, 0.04, 1200).is_err());
    assert!(american("call", 12., 10., 20, 0.18, 0.04, 1200).unwrap() >= 2.0);
}

#[test]
fn legacy_tft_bridge_preserves_ties_and_requires_review() {
    let src = include_str!("../examples/tft.json");
    let b = forecast::convert(serde_json::from_str(src).unwrap(), DEMO_START).unwrap();
    assert_eq!(
        b.rows.iter().map(|r| r.score()).collect::<Vec<_>>(),
        vec![-1., 0., 0., 1.]
    );
    assert!(b.rows.iter().all(|r| !r.verified && r.option.is_none()));
    let bad = src.replace("EXMPLA", "EXMPLD");
    assert!(forecast::convert(serde_json::from_str(&bad).unwrap(), DEMO_START).is_err());
}

#[test]
fn implied_vol_and_section6_worked_example_match() {
    use crate::pricing::{evaluate_scenario, implied_vol, ScenarioInput};
    let iv = implied_vol("put", 10.0, 10.0, 35, 0.4764, 0.04, 1200).unwrap();
    assert!((iv - 0.40).abs() < 0.001, "solved iv={iv}");
    assert!(implied_vol("put", 10.0, 10.0, 35, 10.5, 0.04, 1200).is_err());
    let out = evaluate_scenario(&ScenarioInput {
        right: "put".into(),
        entry_spot: 10.0,
        exit_spot: 9.70,
        strike: 10.0,
        entry_days: 35,
        exit_days: 28,
        rate: 0.04,
        entry_bid: 0.46,
        entry_ask: 0.49,
        entry_iv: Some(0.40),
        iv_shock: 0.16,
        spread_multiplier: 2.0,
        contracts: 1,
        multiplier: 100,
        fees_cents: 0,
        steps: 1200,
    })
    .unwrap();
    assert!((out.entry_theo - 0.4764).abs() < 0.0001);
    assert!((out.exit_iv_held_theo - 0.5853).abs() < 0.0001);
    assert!((out.exit_iv_crush_theo - 0.4215).abs() < 0.0001);
    // Entry $0.49, exit bid ~$0.4065 -> loss around $8-9 per contract
    assert!(out.stress_net_cents < -700 && out.stress_net_cents > -1200);
}

#[test]
fn backtest_persists_in_isolated_tables_and_never_touches_alpaca_ledger() {
    let t = DEMO_START;
    let a = Arc::new(desk(t));
    let res = dispatch(
        &a,
        &json!({
            "action": "backtest_run",
            "source": "sample",
            "config": { "random_controls": 20, "bootstrap_iters": 20, "approval_delay_secs": 60 }
        }),
    )
    .unwrap();
    let run_id = res["report"]["id"].as_str().unwrap();
    assert!(res["report"]["chronology"]["passed"] == true);
    assert!(
        res["report"]["uncapped_ledger"]["funnel"]["unfilled_limits"]
            .as_u64()
            .unwrap()
            > 0
    );
    let db = a.db().unwrap();
    assert_eq!(db.list_backtest_runs(10).unwrap().len(), 1);
    assert!(db.get_backtest_run(run_id).unwrap().is_some());
    assert_eq!(db.variants_tried().unwrap(), 1);
    // Alpaca operational tables must remain strictly isolated and untouched by simulated runs
    let count = |table: &str| -> i64 {
        db.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("orders"), 0);
    assert_eq!(count("fills"), 0);
    assert_eq!(count("intents"), 0);
    assert_eq!(count("equity_history"), 0);
}

#[test]
fn backtest_chronology_handles_announced_future_effective_corporate_actions() {
    let mut ds = backtest::BacktestDataset::example();
    // Action announced BEFORE cutoff (session 4) effective AFTER cutoff (session 7)
    let t_s4 = ds.decisions[4 * 12].at;
    let t_s7 = ds.decisions[7 * 12].at;
    ds.corporate_actions.push(backtest::CorporateAction {
        issuer_or_ticker: "ISS-ALDR".into(),
        effective_at: t_s7,
        known_at: Some(t_s4 - 600),
        kind: "split".into(),
        factor: Some(2.0),
        note: "Announced 2-for-1 split effective after cutoff".into(),
    });
    let chk =
        backtest::verify_chronology(&ds, &backtest::BacktestConfig::default(), Some(t_s4)).unwrap();
    assert!(chk.passed, "{:?}", chk.mismatches);
}

#[test]
fn generate_signals_dispatch_updates_alpha_and_keeps_alpaca_isolated() {
    if !std::path::Path::new("Models/chronos-bolt-small.safetensors").is_file()
        && !std::path::Path::new("Models/Kronos-small.safetensors").is_file()
    {
        // Model-free checkouts exercise the review path in the independent archive tests.
        return;
    }
    let a = Arc::new(desk(now()));
    let t = now();
    let study = signals::SignalStudyInput::sample(t);
    let study_val = serde_json::to_value(&study).unwrap();
    let res = dispatch(
        &a,
        &json!({
            "action": "generate_signals",
            "study": study_val
        }),
    )
    .unwrap();
    assert!(res["message"].as_str().unwrap().contains("Signals"));

    let state = dispatch(&a, &json!({"action": "state"})).unwrap();
    let la = &state["latest_alpha"];
    assert!(!la.is_null());
    assert!(la["portfolio"]["alpha_beta_corr"].as_f64().unwrap().abs() < 1e-6);
    assert!(la["portfolio"]["net_beta"].as_f64().unwrap().abs() < 1e-3);
    let rankings = state["rankings"].as_array().unwrap();
    assert!(rankings.len() >= 6);
    let target_row = rankings
        .iter()
        .find(|r| r["row"]["verified"] == false)
        .unwrap();
    let first_key = target_row["key"].as_str().unwrap().to_string();

    // Approval is a new decision. Move the original unverified row into the past.
    let first_key = {
        let mut db = a.db().unwrap();
        let mut row = db
            .data()
            .unwrap()
            .rows
            .into_iter()
            .find(|r| r.key() == first_key)
            .unwrap();
        row.at = t - 30;
        row.event_at = row.event_at.min(row.at);
        row.option = None;
        let k = row.key();
        db.save_batch(
            Batch {
                rows: vec![row],
                outcomes: vec![],
            },
            t,
        )
        .unwrap();
        k
    };
    dispatch(&a, &json!({"action": "verify_row", "key": first_key})).unwrap();
    let data = a.db().unwrap().data().unwrap();
    assert!(
        !data
            .rows
            .iter()
            .find(|r| r.key() == first_key)
            .unwrap()
            .verified
    );
    assert!(data
        .rows
        .iter()
        .any(|r| r.verified && r.at >= t && first_key.starts_with(&r.ticker)));

    // Autopilot / MVO settings roundtrip safely and keep Alpaca tables clean
    let mut cfg = a.db().unwrap().config().unwrap();
    cfg.watchlist = vec!["AAPL".into(), "MSFT".into(), "SPY".into()];
    cfg.autopilot = true;
    cfg.risk_aversion = 2.5;
    cfg.max_positions = 15;
    dispatch(
        &a,
        &json!({"action": "settings", "config": cfg}),
    )
    .unwrap();
    let saved_cfg = a.db().unwrap().config().unwrap();
    assert!(saved_cfg.autopilot);
    assert_eq!(saved_cfg.watchlist, vec!["AAPL", "MSFT", "SPY"]);
    assert!((saved_cfg.risk_aversion - 2.5).abs() < 1e-9);

    let db = a.db().unwrap();
    let count = |table: &str| -> i64 {
        db.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count("orders"), 0);
    assert_eq!(count("fills"), 0);
    assert_eq!(count("intents"), 0);
    assert_eq!(count("equity_history"), 0);
}

#[test]
fn manual_review_does_not_rewrite_a_frozen_observation() {
    let t = DEMO_START;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    let mut row = candidate(t);
    row.verified = false;
    let key = row.key();
    db.save_batch(
        Batch {
            rows: vec![row],
            outcomes: vec![],
        },
        t,
    )
    .unwrap();
    let before = db.workspace_backtest_dataset(t).unwrap();
    db.verify_row(&key, t + 60).unwrap();
    let after = db.workspace_backtest_dataset(t).unwrap();
    assert_eq!(json!(before), json!(after));
    let later = db.workspace_backtest_dataset(t + 60).unwrap();
    assert_eq!(later.decisions.len(), 2);
    let check = backtest::verify_chronology(&later, &Default::default(), Some(t)).unwrap();
    assert!(check.passed);
    assert_eq!(check.checked_decisions, 1);
}

#[test]
fn missed_session_does_not_create_a_backdated_decision() {
    let c = Store::open(std::path::Path::new(":memory:"), false)
        .unwrap()
        .conn;
    put(&c, "coverage_since", &DEMO_START).unwrap();
    for _ in 0..2 {
        market::detect_gaps(&c, DEMO_START + 86400).unwrap();
    }
    archive_schema::mark(&c, "Test feed", DEMO_START, None).unwrap();
    archive_schema::mark(&c, "Test feed", DEMO_START + 1, Some("Unavailable")).unwrap();
    let status = archive_schema::status(&c).unwrap();
    assert_eq!(status["sources"][0]["success"], DEMO_START);
    assert_eq!(status["sources"][0]["error"], "Unavailable");
    assert_eq!(status["missed"].as_array().unwrap().len(), 1);
    assert_eq!(status["panels"], 0);
}

#[test]
fn legacy_auto_approval_preferences_are_disarmed() {
    let db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    let mut cfg = json!(Settings::initial());
    cfg["auto_verify_events"] = json!(true);
    put(&db.conn, "config", &cfg).unwrap();
    assert!(!db.config().unwrap().auto_verify_events);
    assert!(serde_json::from_value::<Settings>(cfg)
        .unwrap()
        .validate()
        .is_err());
}

#[test]
fn brand_logo_and_window_icon_assets_are_clean_vectors_and_rgba() {
    let svg = std::str::from_utf8(crate::glass::LOGO_SVG_BYTES).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("viewBox=\"0 0 512 512\""));
    assert!(!svg.contains("<image"));
    assert!(!svg.contains("data:image"));

    let rgba = crate::glass::WINDOW_ICON_RGBA;
    assert_eq!(rgba.len(), 64 * 64 * 4);
    assert_eq!(rgba[3], 0, "top-left corner should be transparent outside squircle");
    let center = (32 * 64 + 32) * 4;
    assert_eq!(rgba[center + 3], 255, "center pixel should be opaque");
}
