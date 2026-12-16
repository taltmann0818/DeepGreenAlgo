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
        if !std::path::Path::new("Models/chronos-bolt-small.safetensors").is_file() {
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
                "chronos-bolt-small",
                t - 60,
                &json!({"model_key": "chronos", "score": 0.55}),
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
    assert!(aapl_early.models.contains_key("chronos"));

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
