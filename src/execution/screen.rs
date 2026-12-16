//! Local option coverage and affordability measurements. This module never submits orders.
use crate::{
    alpaca::{Api, Paper},
    engine::{self, R},
    market, now,
    signals::OptionCandidateInput,
    store::err,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Screen {
    pub ticker: String,
    pub feed: String,
    pub at: i64,
    pub reviewed: bool,
    pub listed: usize,
    pub snapshots: usize,
    pub with_delta: usize,
    pub spot_age_secs: Option<i64>,
    #[serde(skip)]
    pub iex: Option<crate::equity::Iex>,
    pub stock_outcome: String,
    pub rejected: BTreeMap<String, usize>,
    pub qualified: usize,
    pub fits_500: usize,
    pub spendable_cents: i64,
    pub fits_budget: usize,
    pub min_ask_cents: Option<i64>,
    pub selected_ask_cents: Option<i64>,
    pub outcome: String,
    pub error: Option<String>,
}

impl Screen {
    pub fn new(ticker: &str, feed: &str, at: i64) -> Self {
        Self {
            ticker: ticker.into(),
            feed: feed.into(),
            at,
            spendable_cents: engine::MAX_BUDGET - engine::RESERVE,
            ..Self::default()
        }
    }

    pub fn reject(&mut self, reason: &str) {
        *self.rejected.entry(reason.into()).or_default() += 1;
    }

    // Record one primary reason per contract. Score and affordability never
    // influence which of the qualified contracts wins the deterministic rank.
    pub fn qualify<'a>(
        &mut self,
        candidates: &'a [OptionCandidateInput],
        target: Option<&str>,
        indicative_allowed: bool,
    ) -> Option<(&'a OptionCandidateInput, i64)> {
        let mut best = None;
        for q in candidates {
            match contract_days(q, self.at, target, indicative_allowed) {
                Err(reason) => self.reject(reason),
                Ok(days) => {
                    self.qualified += 1;
                    self.fits_500 += usize::from(engine::fits_budget(q.ask, engine::MAX_BUDGET));
                    self.fits_budget += usize::from(q.ask <= self.spendable_cents / 100);
                    self.min_ask_cents = Some(self.min_ask_cents.map_or(q.ask, |x| x.min(q.ask)));
                    let rank = |o: &OptionCandidateInput, d: i64| {
                        (
                            o.ask - o.bid,
                            (o.delta.abs() - 0.45).abs(),
                            (d - 45).abs(),
                            o.strike,
                        )
                    };
                    if best.is_none_or(|(old, d)| rank(q, days) < rank(old, d)) {
                        best = Some((q, days));
                    }
                }
            }
        }
        best
    }

    pub fn fetch(&mut self, api: &impl Api, indicative: bool) -> Vec<OptionCandidateInput> {
        match market::live_candidates(api, self, indicative) {
            Ok(options) => options,
            Err(e) => {
                self.at = now();
                self.error = Some(e);
                self.outcome = "Feed error".into();
                Vec::new()
            }
        }
    }
}

fn contract_days(
    q: &OptionCandidateInput,
    at: i64,
    target: Option<&str>,
    indicative: bool,
) -> Result<i64, &'static str> {
    if !q.standard
        || !(1..=9_999_999).contains(&q.strike)
        || !matches!(q.right.as_str(), "call" | "put")
    {
        return Err("Nonstandard contract");
    }
    if target.is_some_and(|right| right != q.right) {
        return Err("Opposite right");
    }
    if q.feed != "confirmed" && !(indicative && q.feed == "indicative") {
        return Err("Wrong feed");
    }
    let expiry = engine::parse_date(&q.expiry).map_err(|_| "Invalid expiry")?;
    let dte = (expiry - engine::day(at)).num_days();
    if !(30..=60).contains(&dte) {
        return Err("Maturity");
    }
    if q.oi < 100 {
        return Err("Open interest");
    }
    if !(0.30..=0.60).contains(&q.delta.abs()) || (q.right == "put") != (q.delta < 0.) {
        return Err("Delta");
    }
    if q.quote_at > at || q.spot_at > at {
        return Err("Future quote");
    }
    if at.abs_diff(q.quote_at) > 5 {
        return Err("Stale option");
    }
    if at.abs_diff(q.spot_at) > 5 {
        return Err("Stale IEX");
    }
    if q.spot_at.abs_diff(q.quote_at) > 2 {
        return Err("Quote skew");
    }
    if q.size < 1 || q.bid <= 0 || q.ask <= q.bid || q.ask > 1_000_000 {
        return Err("Empty or crossed");
    }
    if !engine::spread_ok(q.bid, q.ask) {
        return Err("Spread");
    }
    Ok(dte)
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Summary {
    pub symbols: usize,
    pub reviewed: usize,
    pub failed: usize,
    pub listed: usize,
    pub qualified: usize,
    pub fits_500: usize,
    pub selected: usize,
    pub fits_budget: usize,
    pub selected_fits_budget: usize,
    pub selected_fits_500: usize,
    pub rejected: BTreeMap<String, usize>,
    pub outcomes: BTreeMap<String, usize>,
    #[serde(default)]
    pub stock_outcomes: BTreeMap<String, usize>,
}

pub fn summarize(screens: &[Screen]) -> Summary {
    let mut s = Summary::default();
    s.add(screens);
    s
}
impl Summary {
    fn add(&mut self, screens: &[Screen]) {
        let s = self;
        for item in screens {
            s.symbols += 1;
            s.reviewed += usize::from(item.reviewed);
            s.failed += usize::from(item.error.is_some());
            s.listed += item.listed;
            s.qualified += item.qualified;
            s.fits_500 += item.fits_500;
            s.fits_budget += item.fits_budget;
            if let Some(ask) = item.selected_ask_cents {
                s.selected += 1;
                s.selected_fits_budget += usize::from(ask <= item.spendable_cents / 100);
                s.selected_fits_500 += usize::from(engine::fits_budget(ask, engine::MAX_BUDGET));
            }
            *s.outcomes.entry(item.outcome.clone()).or_default() += 1;
            if !item.stock_outcome.is_empty() {
                *s.stock_outcomes
                    .entry(item.stock_outcome.clone())
                    .or_default() += 1;
            }
            for (reason, count) in &item.rejected {
                *s.rejected.entry(reason.clone()).or_default() += count;
            }
        }
    }
}

/// Keep prepared inputs, indicative quotes, and OPRA observations in separate
/// denominators. Each symbol run counts once, so repeat scans are visible.
#[derive(Default, Serialize)]
struct Coverage {
    runs: usize,
    modeled: usize,
    excluded_before_inference: usize,
    first_at: Option<i64>,
    last_at: Option<i64>,
    #[serde(flatten)]
    totals: Summary,
}

pub fn report(c: &rusqlite::Connection) -> R<serde_json::Value> {
    let mut buckets = BTreeMap::<String, Coverage>::new();
    let exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='option_screens')",[],|r|r.get(0)).map_err(err)?;
    if exists {
        let mut query = c
            .prepare("SELECT at,body FROM option_screens ORDER BY at,id")
            .map_err(err)?;
        let mut rows = query.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let at = row.get::<_, i64>(0).map_err(err)?;
            let mut run: serde_json::Value =
                serde_json::from_str(&row.get::<_, String>(1).map_err(err)?).map_err(err)?;
            let feed = if run["source"] == "live" {
                match run["symbols"][0]["feed"].as_str() {
                    Some("indicative") => "indicative",
                    Some("opra") => "opra",
                    _ => "unclassified",
                }
            } else {
                "prepared"
            };
            let bucket = buckets.entry(feed.to_owned()).or_default();
            bucket.runs += 1;
            bucket.modeled += run["panel"].as_u64().unwrap_or(0) as usize;
            bucket.excluded_before_inference += run["excluded_before_inference"]
                .as_array()
                .map_or(0, Vec::len);
            bucket.first_at.get_or_insert(at);
            bucket.last_at = Some(at);
            let screens: Vec<Screen> =
                serde_json::from_value(run["symbols"].take()).map_err(err)?;
            bucket.totals.add(&screens);
        }
    }
    let mut statuses = BTreeMap::<String, usize>::new();
    let mut orders=c.prepare(
        "SELECT coalesce(json_extract(o.v,'$.status'),'awaiting_acknowledgement'),count(*)
        FROM intents i LEFT JOIN orders o ON json_extract(o.v,'$.client_order_id')=i.cid GROUP BY 1").map_err(err)?;
    for item in orders
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(err)?
    {
        let (state, count) = item.map_err(err)?;
        statuses.insert(state, count);
    }
    let fills: usize = c
        .query_row(
            "SELECT count(*) FROM fills f JOIN orders o ON json_extract(f.v,'$.order_id')=o.k
         JOIN intents i ON json_extract(o.v,'$.client_order_id')=i.cid",
            [],
            |r| r.get(0),
        )
        .map_err(err)?;
    let prospective_capture = crate::market::capture_report(c)?;
    Ok(serde_json::json!({
        "by_feed":buckets,
        "prospective_capture":prospective_capture,
        "local_paper_orders_by_status":statuses,
        "local_paper_fills":fills
    }))
}

/// Read-only, both rights. Never loads a workspace or runs a trading scheduler.
pub fn check(feed: &str, csv: &str) -> R<()> {
    let indicative = match feed {
        "opra" => false,
        "indicative" => true,
        _ => return Err("Specify opra or indicative".into()),
    };
    let tickers = csv
        .split(',')
        .map(|s| s.trim().to_uppercase())
        .collect::<std::collections::BTreeSet<_>>();
    if tickers.len() > 20
        || tickers
            .iter()
            .any(|s| s.is_empty() || s.len() > 6 || !s.bytes().all(|c| c.is_ascii_uppercase()))
    {
        return Err("Use 1–20 comma-separated US equity roots".into());
    }
    let mut scans = Vec::new();
    for sym in tickers {
        let mut scan = Screen::new(&sym, feed, now());
        let options = scan.fetch(&Paper, indicative);
        if scan.error.is_none() && scan.outcome.is_empty() {
            scan.qualify(&options, None, indicative);
            scan.outcome = if scan.listed == 0 {
                "No contracts in window"
            } else {
                "Both rights screened"
            }
            .into();
        }
        scans.push(scan);
    }
    let totals = summarize(&scans);
    let report = serde_json::json!({
        "feed":feed, "budget_cents":engine::MAX_BUDGET,
        "reserve_cents":engine::RESERVE, "summary":totals, "symbols":scans
    });
    println!("{}", serde_json::to_string_pretty(&report).map_err(err)?);
    if totals.failed > 0 {
        return Err(format!("{} option feed checks failed", totals.failed));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    struct TestFeed {
        denied: bool,
        empty_bid: bool,
    }

    impl Api for TestFeed {
        fn send(&self, route: &str, body: Option<&Value>) -> R<Value> {
            assert!(body.is_none());
            let t = now();
            let exp = engine::day(t + 45 * 86400).to_string();
            let occ = crate::backtest::build_occ_symbol("XYZ", &exp, "call", 1000)?;
            let iso = chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
            if route.starts_with("/v2/options/contracts?") {
                return Ok(json!({"option_contracts":[{
                    "symbol":occ,"expiration_date":exp,"type":"call","style":"american",
                    "strike_price":"10","size":"100","tradable":true,"underlying_symbol":"XYZ",
                    "open_interest":"200","open_interest_date":crate::calendar::et_date(t).to_string()
                },{"symbol":"NO_SNAPSHOT"}]}));
            }
            if route.starts_with("/v1beta1/options/snapshots/XYZ?feed=opra") {
                if self.denied {
                    return Err("HTTP 403".into());
                }
                return Ok(json!({"snapshots":{(occ):{
                    "latestQuote":{"bp":0.08,"ap":0.09,"bs":5,"as":4,"t":iso},
                    "greeks":{"delta":0.41},"impliedVolatility":0.2
                }}}));
            }
            assert_eq!(route, "/v2/stocks/quotes/latest?symbols=XYZ&feed=iex");
            let bid = if self.empty_bid { 0. } else { 9.99 };
            Ok(json!({"quotes":{"XYZ":{"bp":bid,"ap":10.01,"as":4,"bs":5,"t":iso}}}))
        }
    }

    #[test]
    fn denied_chain_keeps_independent_stock_quote_and_never_falls_back() {
        let mut scan = Screen::new("XYZ", "opra", now());
        assert!(scan
            .fetch(
                &TestFeed {
                    denied: true,
                    empty_bid: false
                },
                false
            )
            .is_empty());
        assert!(scan.error.as_ref().unwrap().contains("403"));
        assert_eq!(scan.iex.unwrap().ask, 1001);
        assert_eq!(summarize(&[scan]).failed, 1);
    }

    #[test]
    fn freshness_uses_receipt_per_ticker_and_keeps_fixed_cost_comparator() {
        let mut scan = Screen::new("XYZ", "opra", now() - 30);
        scan.spendable_cents = 800;
        let opts = scan.fetch(
            &TestFeed {
                denied: false,
                empty_bid: false,
            },
            false,
        );
        assert_eq!(opts.len(), 1);
        assert!(scan.qualify(&opts, Some("call"), false).is_some());
        assert_eq!(
            (scan.listed, scan.qualified, scan.fits_500, scan.fits_budget),
            (2, 1, 1, 0)
        );
        assert_eq!(scan.rejected["Missing snapshot"], 1);
        let mut later = Screen::new("XYZ", "opra", scan.at + 6);
        assert!(later.qualify(&opts, None, false).is_none());
        assert_eq!(later.rejected["Stale option"], 1);
        let mut future = Screen::new("XYZ", "opra", scan.at - 5);
        assert!(future.qualify(&opts, None, false).is_none());
        assert_eq!(future.rejected["Future quote"], 1);
    }

    #[test]
    fn one_sided_underlying_preserves_coverage_and_never_prices_an_entry() {
        let mut scan = Screen::new("XYZ", "opra", now());
        let options = scan.fetch(
            &TestFeed {
                denied: false,
                empty_bid: true,
            },
            false,
        );
        assert!(options.is_empty() && scan.iex.is_none() && scan.error.is_none());
        assert_eq!(scan.listed, 2);
        assert_eq!(scan.snapshots, 1);
        assert_eq!(scan.rejected["One-sided, locked or crossed IEX"], 2);
        assert_eq!(scan.qualified, 0);
    }

    #[test]
    fn baseline_only_allows_two_whole_cent_pairs() {
        let mut pairs = Vec::new();
        for ask in 1..=100 {
            for bid in 1..ask {
                if engine::spread_ok(bid, ask) && engine::fits_budget(ask, engine::MAX_BUDGET) {
                    pairs.push((bid, ask));
                }
            }
        }
        assert_eq!(pairs, vec![(7, 8), (8, 9)]);
    }

    #[test]
    fn quote_skew_stale_iex_future_oi_and_feed_mismatch_are_rejected() {
        let t = now();
        let exp = engine::day(t + 45 * 86400).to_string();
        let base = OptionCandidateInput {
            expiry: exp,
            strike: 1000,
            right: "call".into(),
            bid: 8,
            ask: 9,
            delta: 0.45,
            size: 5,
            oi: 200,
            standard: true,
            feed: "indicative".into(),
            quote_at: t,
            spot_at: t,
            spot_mid: Some(10.0),
            iv: Some(0.30),
        };
        // OPRA mode rejects indicative quotes strictly ("Wrong feed")
        let mut opra_scan = Screen::new("XYZ", "opra", t);
        assert!(opra_scan.qualify(std::slice::from_ref(&base), Some("call"), false).is_none());
        assert_eq!(opra_scan.rejected["Wrong feed"], 1);

        // Indicative mode rejects >2s quote skew, >5s stale IEX, and future quotes
        let mut skew_cand = base.clone();
        skew_cand.spot_at = t - 3;
        let mut skew_scan = Screen::new("XYZ", "indicative", t);
        assert!(skew_scan.qualify(&[skew_cand], Some("call"), true).is_none());
        assert_eq!(skew_scan.rejected["Quote skew"], 1);

        let mut stale_iex = base.clone();
        stale_iex.spot_at = t - 6;
        stale_iex.quote_at = t - 5;
        let mut iex_scan = Screen::new("XYZ", "indicative", t);
        assert!(iex_scan.qualify(&[stale_iex], Some("call"), true).is_none());
        assert_eq!(iex_scan.rejected["Stale IEX"], 1);

        // Future oi_date must fail market::oi_current
        let future_oi_date = engine::day(t + 86400).to_string();
        let hq = crate::backtest::HistoricalOptionQuote {
            received_at: Some(t),
            symbol: "XYZ270319C00010000".into(),
            underlying: "XYZ".into(),
            issuer_id: None,
            expiry: base.expiry,
            strike: 1000,
            right: "call".into(),
            at: t,
            bid: 8,
            ask: 9,
            bid_size: 5,
            ask_size: 5,
            oi: 200,
            oi_date: Some(future_oi_date),
            delta: Some(0.45),
            iv: Some(0.30),
            standard: true,
            feed: "indicative".into(),
            multiplier: Some(100),
            base_net: None,
            stress_net: None,
        };
        assert!(!market::oi_current(&hq, t));
    }
}
