use super::*;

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
    let src = include_str!("../../examples/tft.json");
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
fn backtest_position_variants_remain_separately_retrievable() {
    let ds = backtest::BacktestDataset::example();
    let mut cfg = backtest::BacktestConfig {
        random_controls: 0,
        bootstrap_iters: 0,
        ..Default::default()
    };
    let single = backtest::run_backtest(&ds, &cfg).unwrap();
    cfg.max_open_positions = 3;
    let multiple = backtest::run_backtest(&ds, &cfg).unwrap();
    assert!(single.chronology.passed && multiple.chronology.passed);
    let app = desk(DEMO_START);
    let mut db = app.db().unwrap();
    db.save_backtest_run(&single, DEMO_START).unwrap();
    db.save_backtest_run(&multiple, DEMO_START).unwrap();
    assert_eq!(db.list_backtest_runs(10).unwrap().len(), 2);
    for report in [single, multiple] {
        let saved = db.get_backtest_run(&report.id).unwrap().unwrap();
        assert_eq!(saved.config.max_open_positions, report.config.max_open_positions);
    }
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
    if !crate::tft::ort_available() || !std::path::Path::new("Models").join(crate::kit::MODEL).is_file() {
        // Model-free checkouts exercise the review path in the independent archive tests.
        return;
    }
    let a = Arc::new(desk(now()));
    // A small run can finish in the same second. Reserve now for the
    // separate verification decision so its immutable key cannot collide.
    let t = now() - 2;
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
    assert_eq!(la["models_used"], json!([crate::signals::NEXTGEN, crate::kit::NAME]));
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
    dispatch(&a, &json!({"action": "settings", "config": cfg})).unwrap();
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
    let svg = std::str::from_utf8(crate::desktop::glass::LOGO_SVG_BYTES).unwrap();
    assert!(svg.contains("<svg"));
    assert!(svg.contains("viewBox=\"0 0 512 512\""));
    assert!(!svg.contains("<image"));
    assert!(!svg.contains("data:image"));

    let rgba = crate::desktop::glass::WINDOW_ICON_RGBA;
    assert_eq!(rgba.len(), 64 * 64 * 4);
    assert_eq!(
        rgba[3], 0,
        "top-left corner should be transparent outside squircle"
    );
    let center = (32 * 64 + 32) * 4;
    assert_eq!(rgba[center + 3], 255, "center pixel should be opaque");
}

#[test]
fn section3_features_persist_and_replay_without_lookahead() {
    let t1 = 1_796_000_000_i64;
    let t2 = t1 + 86_400;
    let mut app = App::new(PathBuf::new(), true).unwrap();
    app.demo = false;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    let cfg = Settings {
        issuer_book: "320193 | AAPL | Technology | Large | common".into(),
        ..Settings::initial()
    };
    archive_schema::save_settings(&mut db.conn, &cfg, t1 - 100).unwrap();
    app.db = Mutex::new(db);

    for t in [t1, t2] {
        let mut study = signals::SignalStudyInput::sample(t);
        if !crate::tft::ort_available() || !std::path::Path::new("Models").join(crate::kit::MODEL).is_file() {
            // Even in model-free environments, persist batch + explicit features cleanly.
            let row = Row {
                ticker: "AAPL".into(),
                at: t,
                event_at: t - 600,
                evidence: "Test feature persistence".into(),
                verified: true,
                signals: [Some(0.4), None, None, None, None, Some(0.25)],
                option: None,
                stock: None,
                review: None,
            };
            let mut db = app.db().unwrap();
            db.save_batch(
                Batch {
                    rows: vec![row],
                    outcomes: vec![],
                },
                t,
            )
            .unwrap();
            archive_schema::upsert_feature(
                &db.conn,
                "0000320193:common",
                "AAPL",
                t,
                3,
                "market",
                "causal-bars/v1",
                t - 60,
                &json!({"spot_close": 220.0, "mkt_cap_usd": 3.1e12, "adv20": 5e8, "realized_vol": 0.22, "sector": "Technology"}),
                &json!({"spot_close": false, "mkt_cap_usd": false, "adv20": false, "realized_vol": false, "sector": false}),
            )
            .unwrap();
            archive_schema::upsert_feature(
                &db.conn,
                "0000320193:common",
                "AAPL",
                t,
                3,
                "forecast",
                crate::kit::NAME,
                t - 60,
                &json!({"model_key": "kit", "score": 0.55}),
                &json!({"score": false}),
            )
            .unwrap();
        } else {
            // Strip options to avoid needing live broker feeds, keep bars/market_cap/sector
            for tk in &mut study.tickers {
                tk.options.clear();
            }
            ops::run_signals(&app, Some(study), "").unwrap();
        }
    }

    let db = app.db().unwrap();
    let feat_count: i64 = db
        .conn
        .query_row("SELECT count(*) FROM features", [], |r| r.get(0))
        .unwrap();
    assert!(feat_count >= 6);
    if crate::tft::ort_available() && std::path::Path::new("Models").join(crate::kit::MODEL).is_file() {
        let input_at: i64 = db.conn.query_row(
            "SELECT last_input_at FROM features WHERE ticker='AAPL' AND decision_at=?1 AND model_version=?2",
            rusqlite::params![t1, crate::signals::NEXTGEN], |r| r.get(0),
        ).unwrap();
        assert_eq!(input_at, signals::SignalStudyInput::sample(t1).tickers[0].bars.last().unwrap().at + 60);
    }
    assert_eq!(
        archive_schema::status(&db.conn).unwrap()["features"]
            .as_i64()
            .unwrap(),
        feat_count
    );

    let ds_early = db.workspace_backtest_dataset(t1).unwrap();
    let ds_full = db.workspace_backtest_dataset(t2).unwrap();
    assert!(ds_early.decisions.len() < ds_full.decisions.len());

    let aapl_early = ds_early
        .decisions
        .iter()
        .find(|d| d.ticker == "AAPL" && d.at == t1)
        .unwrap();
    assert_eq!(aapl_early.issuer_id.as_deref(), Some("0000320193:common"));
    assert!(aapl_early.mkt_cap_usd.is_some());
    assert!(aapl_early.adv20.is_some());
    assert!(aapl_early.realized_vol.is_some());
    assert!(aapl_early.spot_close.is_some());
    assert!(aapl_early.models.contains_key("kit"));

    // Verify prefix invariance across cutoff t1 when t2 records exist in the workspace.
    let chk = backtest::verify_chronology(&ds_full, &Default::default(), Some(t1)).unwrap();
    assert!(chk.passed, "{:?}", chk.mismatches);

    // Ensure simulated replay/feature persistence never touches Alpaca execution tables.
    for table in ["orders", "fills", "intents", "equity_history"] {
        assert_eq!(
            db.conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn february_baselines_and_prospective_capture_replay_without_auto_verifying_or_touching_paper() {
    use chrono::{DateTime, Duration, NaiveDate};
    use rusqlite::params;

    let t1 = 1_796_134_500_i64;
    let t2 = t1 + 86_400;
    let mut app = App::new(PathBuf::new(), true).unwrap();
    app.demo = false;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    let cfg = Settings {
        issuer_book: "320193 | AAPL | Technology | Large | common".into(),
        ..Settings::initial()
    };
    archive_schema::save_settings(&mut db.conn, &cfg, t1 - 3600).unwrap();
    archive_schema::upsert_feature(
        &db.conn,
        "0000320193:common",
        "AAPL",
        t1 - 400,
        3,
        "market",
        "test-market/v1",
        t1 - 400,
        &json!({"mkt_cap_usd": 100_000_000.0, "spot_close": 100.0}),
        &json!({"mkt_cap_usd": false, "spot_close": false}),
    )
    .unwrap();

    let insert_doc = |conn: &rusqlite::Connection, key: &str, form: &str, items: Value, ts: i64, raw: &str| {
        let iso = DateTime::from_timestamp(ts - 120, 0).unwrap().to_rfc3339();
        let cik = key.split('/').next().unwrap();
        let acc = key.split('/').nth(1).unwrap();
        let filing = json!({"cik": cik, "id": acc, "type": form, "items": items, "accepted": iso});
        conn.execute(
            "INSERT INTO filings VALUES(?1, ?2, ?3)",
            params![key, ts - 60, filing.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO documents VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                key,
                ingest::filing_url(key).unwrap(),
                ops::digest(raw.as_bytes()),
                ts - 30,
                ts - 10,
                raw.as_bytes()
            ],
        )
        .unwrap();
    };

    // 1. 8-K Item 1.01/2.04 adverse judgment + cross-default before t1
    let doc1 = "<SEC-DOCUMENT>0000320193-26-000001\n<DOCUMENT>\n<TYPE>8-K\n<TEXT>\n\
        <p>Item 1.01 Entry into Material Agreement. Item 2.04 Triggering Events.</p>\
        <p>AAPL disclosed a judgment against AAPL of $50 million, triggering a cross-default.</p>\
        </TEXT></DOCUMENT></SEC-DOCUMENT>";
    insert_doc(
        &db.conn,
        "0000320193/0000320193-26-000001",
        "8-K",
        json!(["1.01", "2.04"]),
        t1 - 300,
        doc1,
    );

    // 2. 10-Q Loss Contingencies accrual before t1, then a post-cutoff 10-Q at t2
    let doc2 = "<SEC-DOCUMENT>0000320193-26-000002\n<DOCUMENT>\n<TYPE>10-Q\n<TEXT>\n\
        <p>Note 9. Loss Contingencies</p>\
        <p>AAPL recorded a litigation accrual of $3 million as of the prior quarter.</p>\
        </TEXT></DOCUMENT></SEC-DOCUMENT>";
    insert_doc(
        &db.conn,
        "0000320193/0000320193-26-000002",
        "10-Q",
        json!([]),
        t1 - 200,
        doc2,
    );

    let doc3 = "<SEC-DOCUMENT>0000320193-26-000003\n<DOCUMENT>\n<TYPE>10-Q\n<TEXT>\n\
        <p>Note 9. Loss Contingencies</p>\
        <p>AAPL increased its litigation accrual to $11 million after a probable loss assessment.</p>\
        </TEXT></DOCUMENT></SEC-DOCUMENT>";
    insert_doc(
        &db.conn,
        "0000320193/0000320193-26-000003",
        "10-Q",
        json!([]),
        t2 - 100,
        doc3,
    );

    // 3. Company Facts GAAP EPS series yielding seasonal SUE at t1
    let mut facts_eps = Vec::new();
    for idx in 0..13 {
        let y = 2023 + (idx / 4);
        let (m, d) = match (idx % 4) + 1 {
            1 => (3, 31),
            2 => (6, 30),
            3 => (9, 30),
            _ => (12, 31),
        };
        let end = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let start = end - Duration::days(89);
        let filed = (end + Duration::days(25)).to_string();
        let val = if idx < 12 {
            let jitter = [0.00, 0.01, -0.01, 0.02, 0.02, -0.02, 0.03, -0.01, 0.01, -0.03, 0.02, -0.01][idx as usize];
            1.0 + (idx / 4) as f64 * 0.05 + jitter + if idx % 2 == 0 { 0.02 } else { -0.01 }
        } else {
            1.65
        };
        facts_eps.push(json!({"start": start.to_string(), "end": end.to_string(), "filed": filed, "val": val}));
    }
    archive_schema::upsert_company_facts(
        &db.conn,
        "0000320193",
        t1 - 500,
        &json!({"facts": {"us-gaap": {"EarningsPerShareDiluted": {"units": {"USD/shares": facts_eps}}}}}),
    )
    .unwrap();

    // Unverified observations at t1 and t2
    for t in [t1, t2] {
        db.save_batch(
            Batch {
                rows: vec![Row {
                    ticker: "AAPL".into(),
                    at: t,
                    event_at: t - 300,
                    evidence: "Unverified panel decision".into(),
                    verified: false,
                    signals: [None, None, None, None, None, Some(0.25)],
                    option: None,
                    stock: None,
                    review: None,
                }],
                outcomes: vec![],
            },
            t,
        )
        .unwrap();
    }

    // Prospective quote samples at t1 (indicative $0.08/$0.09 fitting $10 + OPRA $0.45/$0.48 over $10)
    let opt_fit = backtest::HistoricalOptionQuote {
        received_at: Some(t1),
        symbol: "AAPL270115P00100000".into(),
        underlying: "AAPL".into(),
        issuer_id: Some("0000320193:common".into()),
        expiry: engine::day(t1 + 45 * 86400).to_string(),
        strike: 10000,
        right: "put".into(),
        at: t1 - 1,
        bid: 8,
        ask: 9,
        bid_size: 4,
        ask_size: 4,
        oi: 300,
        oi_date: Some(crate::calendar::et_date(t1).to_string()),
        delta: Some(-0.42),
        iv: Some(0.35),
        standard: true,
        feed: "indicative".into(),
        multiplier: Some(100),
        base_net: None,
        stress_net: None,
    };
    db.conn
        .execute(
            "INSERT INTO samples VALUES('stock','AAPL',?1,?2,'iex','{}',?3)",
            params![
                t1 - 1,
                t1,
                json!(backtest::HistoricalStockQuote {
                    received_at: Some(t1),
                    ticker: "AAPL".into(),
                    issuer_id: Some("0000320193:common".into()),
                    at: t1 - 1,
                    bid: 99.9,
                    ask: 100.1,
                    close: Some(100.0),
                    total_return_factor: Some(1.0),
                })
                .to_string()
            ],
        )
        .unwrap();
    db.conn
        .execute(
            "INSERT INTO samples VALUES('option',?1,?2,?3,'indicative','{}',?4)",
            params![opt_fit.symbol, opt_fit.at, t1, json!(opt_fit).to_string()],
        )
        .unwrap();

    app.db = Mutex::new(db);
    let a = Arc::new(app);

    let msg = dispatch(&a, &json!({"action": "run_baselines"})).unwrap();
    assert!(msg["message"].as_str().unwrap().contains("Baselines evaluated"));

    {
        let mut db = a.db().unwrap();
        // Unverified rows stay unverified; Alpaca tables remain empty
        assert!(db.data().unwrap().rows.iter().all(|r| !r.verified));
        for table in ["orders", "fills", "intents", "equity_history"] {
            assert_eq!(
                db.conn
                    .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }

        // Refreshing company_facts at t2 + 100 must preserve historical audit at t1 via company_facts_versions
        let eval_t1_before = crate::baselines::evaluate_workspace(&db.conn, t1).unwrap();
        archive_schema::upsert_company_facts(
            &db.conn,
            "0000320193",
            t2 + 100,
            &json!({"facts": {"us-gaap": {"EarningsPerShareDiluted": {"units": {"USD/shares": []}}}}}),
        )
        .unwrap();
        let eval_t1_after = crate::baselines::evaluate_workspace(&db.conn, t1).unwrap();
        assert_eq!(eval_t1_before.findings, eval_t1_after.findings);

        // Ticker rename in issuer_map must still join previously persisted baselines via security_id
        let rename_at = t2 + 200;
        let rename_cfg = Settings {
            issuer_book: "320193 | AAPLX | Technology | Large | common".into(),
            ..Settings::initial()
        };
        archive_schema::save_settings(&mut db.conn, &rename_cfg, rename_at).unwrap();
        db.save_batch(
            Batch {
                rows: vec![Row {
                    ticker: "AAPLX".into(),
                    at: rename_at + 100,
                    event_at: t1 - 200,
                    evidence: "Post-rename observation within 48h baseline window".into(),
                    verified: false,
                    signals: [None, None, None, None, None, Some(0.1)],
                    option: None,
                    stock: None,
                    review: None,
                }],
                outcomes: vec![],
            },
            rename_at + 100,
        )
        .unwrap();
        let ds_renamed = db.workspace_backtest_dataset(rename_at + 100).unwrap();
        let d_ren = ds_renamed
            .decisions
            .iter()
            .find(|d| d.at == rename_at + 100)
            .unwrap();
        assert!(d_ren.models.contains_key("footnotes_baseline"));

        // Hydrate replay at t1 and verify chronology with t2 post-cutoff records present
        let ds_t1 = db.workspace_backtest_dataset(t1).unwrap();
        let d1 = ds_t1.decisions.iter().find(|d| d.at == t1).unwrap();
        assert!(d1.models.contains_key("litigation_baseline"));
        assert!(d1.models.contains_key("footnotes_baseline"));
        assert!(d1.models.contains_key("earnings_sue"));

        let ds_t2 = db.workspace_backtest_dataset(t2).unwrap();
        let chk = backtest::verify_chronology(&ds_t2, &Default::default(), Some(t1)).unwrap();
        assert!(chk.passed, "{:?}", chk.mismatches);

        // Prospective capture report quantifies $10 contracts cleanly
        let scr = screen::report(&db.conn).unwrap();
        assert_eq!(scr["prospective_capture"]["by_feed"]["indicative"]["fits_10_dollar_qualified"], 1);
        assert_eq!(scr["prospective_capture"]["by_feed"]["indicative"]["selected_fits_10_dollar"], 1);
    }
}
