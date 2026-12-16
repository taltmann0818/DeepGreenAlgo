//! Offline integration tests shared by research and paper execution.
pub(crate) mod paper;
mod studies;

use super::*;
use crate::alpaca::{occ, plan, sync, Api};
use chrono::DateTime;
use std::cell::RefCell;

fn run_order(
    a: &App,
    b: &impl Api,
    s: &Value,
    action: &str,
    key: &str,
    automatic: bool,
) -> R<String> {
    let approval = if automatic {
        None
    } else {
        Some(alpaca::preview(&a.db()?.snapshot(now())?, action, key)?)
    };
    alpaca::run_order(a, b, s, action, key, approval.as_ref())
}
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
pub(crate) fn desk(t: i64) -> App {
    let mut app = App::new(PathBuf::new(), true).unwrap();
    app.demo = false;
    let mut db = Store::open(std::path::Path::new(":memory:"), false).unwrap();
    put(
        &db.conn,
        "config",
        &Settings {
            alpaca: true,
            indicative: true,
            scheduled_long_orders: true,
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
    let risk = risk::Risk::default();
    assert_eq!(risk.budget(&b), 1000);
    assert_eq!(gate(&row, &b, t, false, true, risk), "Paper eligible");
    assert_eq!(gate(&row, &b, t, false, false, risk), "Check quote");
    assert_eq!(gate(&row, &b, t + 6, false, true, risk), "Check quote");
    row.option.as_mut().unwrap().ask = 10;
    row.option.as_mut().unwrap().bid = 9;
    assert_eq!(gate(&row, &b, t, false, true, risk), "Cost limit");
    b.cash = 47000;
    assert_eq!(gate(&row, &b, t, false, true, risk), "Risk pause");
    b.cash = 50000;
    b.date = day(t).to_string();
    b.daily = -1000;
    assert_eq!(gate(&row, &b, t, false, true, risk), "Risk pause");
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
