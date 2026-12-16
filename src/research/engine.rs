//! Research scoring and deterministic entry checks. No broker or network access.
use chrono::{DateTime, Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
pub type R<T> = Result<T, String>;
pub const FAMILIES: [&str; 6] = [
    "Legal",
    "Earnings",
    "Footnotes",
    "Insiders",
    "BDC",
    "Forecast",
];
pub fn day(t: i64) -> NaiveDate {
    DateTime::from_timestamp(t, 0).unwrap().date_naive()
}
pub fn parse_date(s: &str) -> R<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| "Use YYYY-MM-DD".into())
}
pub fn weekday(d: NaiveDate) -> bool {
    !matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
}
pub fn symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 12
        && s.bytes()
            .all(|c| c.is_ascii_uppercase() || c == b'.' || c == b'-')
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Quote {
    pub expiry: String,
    pub strike: i64,
    pub right: String,
    pub bid: i64,
    pub ask: i64,
    pub delta: f64,
    pub size: i64,
    pub oi: i64,
    pub standard: bool,
    pub feed: String,
    pub quote_at: i64,
    pub spot_at: i64,
    pub base_net: i64,
    pub stress_net: i64,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub ticker: String,
    pub at: i64,
    pub event_at: i64,
    pub evidence: String,
    pub verified: bool,
    pub signals: [Option<f64>; 6],
    #[serde(default)]
    pub option: Option<Quote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<crate::equity::Stock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<(String, i64)>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub ticker: String,
    pub at: i64,
    pub known: i64,
    pub excess_bps: f64,
}
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub outcomes: Vec<Outcome>,
}
pub fn id(ticker: &str, at: i64) -> String {
    format!("{ticker}/{at}")
}
impl Row {
    /// Forecast-only observations carry the last daily bar timestamp in
    /// event_at. Weekends and holidays do not make Friday's bar stale.
    pub fn input_current(&self, t: i64) -> bool {
        if self.event_at > t {
            return false;
        }
        if self.verified || self.signals[..5].iter().any(Option::is_some) {
            return t - self.event_at <= 172800;
        }
        let today = crate::calendar::et_date(t);
        let bar = crate::calendar::et_date(self.event_at);
        let calendar = crate::calendar::SessionCalendar::default();
        bar == today
            || calendar
                .nth_trading_day_after(bar, 1)
                .is_some_and(|s| s.date >= today)
    }
    pub fn key(&self) -> String {
        id(&self.ticker, self.at)
    }
    pub fn score(&self) -> f64 {
        let vals: Vec<f64> = self.signals.iter().flatten().copied().collect();
        vals.iter().sum::<f64>() / vals.len().max(1) as f64
    }
    pub fn validate(&self, now: i64) -> R<()> {
        if !symbol(&self.ticker)
            || !(946684800..=now).contains(&self.at)
            || !(946684800..=self.at).contains(&self.event_at)
            || self.evidence.trim().is_empty()
            || self.evidence.len() > 1400
            || self
                .signals
                .iter()
                .flatten()
                .any(|x| !x.is_finite() || x.abs() > 1.0)
        {
            return Err(format!(
                "Invalid symbol, evidence, time or signal for {}",
                self.ticker
            ));
        }
        if self
            .review
            .as_ref()
            .is_some_and(|(id, revision)| id.is_empty() || id.len() > 512 || *revision < 1)
        {
            return Err("Invalid filing review reference".into());
        }
        if let Some(stock) = &self.stock {
            stock.validate(self.at)?;
        }
        if let Some(q) = &self.option {
            let exp = parse_date(&q.expiry)?;
            if exp < day(self.at)
                || q.expiry != exp.to_string()
                || !matches!(q.right.as_str(), "put" | "call")
                || !matches!(q.feed.as_str(), "confirmed" | "indicative" | "synthetic")
                || !(1..=100_000_000).contains(&q.strike)
                || !(0..=1_000_000).contains(&q.bid)
                || !(0..=1_000_000).contains(&q.ask)
                || q.delta.abs() > 1.0
                || q.oi < 0
                || q.size < 0
                || !(946684800..=self.at).contains(&q.quote_at)
                || !(946684800..=self.at).contains(&q.spot_at)
            {
                return Err(format!(
                    "Invalid contract or quote time for {}",
                    self.ticker
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Book {
    pub cash: i64,
    pub high: i64,
    pub daily: i64,
    pub date: String,
    pub busy: bool,
    pub last_trade: i64,
    pub halted: bool,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            cash: 50000,
            high: 50000,
            daily: 0,
            date: String::new(),
            busy: false,
            last_trade: 0,
            halted: false,
        }
    }
}
pub fn current<'a>(rows: &'a [Row], now: i64) -> BTreeMap<String, &'a Row> {
    let mut m = BTreeMap::new();
    for r in rows.iter().filter(|r| r.at <= now) {
        let x = m.entry(r.ticker.clone()).or_insert(r);
        if r.at > x.at {
            *x = r
        }
    }
    m
}
pub const RESERVE: i64 = 100;
pub const MAX_BUDGET: i64 = 50_000 * 2 / 100;
pub fn fits_budget(ask: i64, available: i64) -> bool {
    ask > 0 && ask <= available.saturating_sub(RESERVE) / 100
}
pub fn spread_ok(bid: i64, ask: i64) -> bool {
    bid > 0
        && ask > bid
        && ask <= 1_000_000
        && ask - bid <= 5
        && 200 * (ask - bid) <= 15 * (ask + bid)
}
pub fn good_quote(q: &Quote, now: i64, demo: bool, indicative: bool) -> bool {
    ((!indicative && q.feed == "confirmed")
        || (indicative && q.feed == "indicative")
        || (demo && q.feed == "synthetic"))
        && (0..=5).contains(&(now - q.quote_at))
        && (0..=5).contains(&(now - q.spot_at))
        && (q.quote_at - q.spot_at).abs() <= 2
        && q.size > 0
        && q.standard
        && q.bid > 0
        && q.ask > q.bid
}
pub fn gate(
    r: &Row,
    b: &Book,
    now: i64,
    demo: bool,
    indicative: bool,
    risk: crate::risk::Risk,
) -> &'static str {
    option_gate(r, b, now, demo, indicative, risk, false)
}
pub(crate) fn option_gate(
    r: &Row,
    b: &Book,
    now: i64,
    demo: bool,
    indicative: bool,
    risk: crate::risk::Risk,
    automated_evidence: bool,
) -> &'static str {
    if let Some(reason) = risk.block(b, now) {
        return reason;
    }
    let Some(q) = &r.option else {
        return "Study only";
    };
    if !automated_evidence && (!r.verified || r.signals.iter().take(5).flatten().count() == 0) {
        return "Review evidence";
    }
    if r.at <= b.last_trade || r.at > now || !r.input_current(now) {
        return "Old observation";
    }
    if !good_quote(q, now, demo, indicative) {
        return "Check quote";
    }
    if !(30..=60).contains(&(parse_date(&q.expiry).unwrap() - day(now)).num_days()) {
        return "Maturity";
    }
    if q.oi < 100 || !spread_ok(q.bid, q.ask) {
        return "Liquidity";
    }
    if !(0.30..=0.60).contains(&q.delta.abs())
        || (q.right == "put") != (q.delta < 0.)
        || r.score() * q.delta <= 0.0
    {
        return "Direction";
    }
    if q.ask > risk.spendable(b) / 100 {
        return "Cost limit";
    }
    if q.base_net <= 0 || q.stress_net <= 0 {
        return "Weak edge";
    }
    "Paper eligible"
}
// One frozen observation per ticker per UTC date. No fitting to outcomes.
fn ranks(x: &[f64]) -> Vec<f64> {
    let mut keys: Vec<usize> = (0..x.len()).collect();
    keys.sort_by(|&i, &j| x[i].total_cmp(&x[j]));
    let mut out = vec![0.; x.len()];
    let mut i = 0;
    while i < x.len() {
        let mut j = i + 1;
        while j < x.len() && x[keys[j]] == x[keys[i]] {
            j += 1
        }
        for &k in &keys[i..j] {
            out[k] = (i + j - 1) as f64 / 2.0;
        }
        i = j;
    }
    out
}
fn ic(x: &[f64], y: &[f64]) -> Option<f64> {
    if x.len() < 3 {
        return None;
    }
    let (a, b) = (ranks(x), ranks(y));
    let mean = (a.len() - 1) as f64 / 2.;
    let (mut s, mut l, mut r) = (0., 0., 0.);
    for (v, w) in a.iter().zip(b.iter()) {
        s += (v - mean) * (w - mean);
        l += (v - mean).powi(2);
        r += (w - mean).powi(2);
    }
    if l * r > 0. {
        Some(s / (l * r).sqrt())
    } else {
        None
    }
}
fn avg(v: &[f64]) -> Option<f64> {
    if v.is_empty() {
        None
    } else {
        Some(v.iter().sum::<f64>() / v.len() as f64)
    }
}
pub fn research(data: &Batch, now: i64) -> Value {
    let mut days: BTreeMap<NaiveDate, BTreeMap<&str, &Row>> = BTreeMap::new();
    let outcomes: BTreeMap<String, f64> = data
        .outcomes
        .iter()
        .filter(|y| y.known <= now)
        .map(|y| (id(&y.ticker, y.at), y.excess_bps))
        .collect();
    for row in data.rows.iter().filter(|r| r.at <= now && r.verified) {
        let v = days
            .entry(day(row.at))
            .or_default()
            .entry(&row.ticker)
            .or_insert(row);
        if row.at < v.at {
            *v = row;
        }
    }
    let mut tests = vec![];
    for j in 0..7 {
        let (mut n, mut eligible) = (0, 0);
        let (mut ics, mut spreads) = (vec![], vec![]);
        for set in days.values() {
            let mut paired = vec![];
            for r in set.values() {
                let score = if j == 6 {
                    if r.signals.iter().any(Option::is_some) {
                        Some(r.score())
                    } else {
                        None
                    }
                } else {
                    r.signals[j]
                };
                if let Some(s) = score {
                    eligible += 1;
                    if let Some(y) = outcomes.get(&r.key()) {
                        paired.push((s, *y));
                        n += 1;
                    }
                }
            }
            let (x, y): (Vec<_>, Vec<_>) = paired.iter().copied().unzip();
            if let Some(c) = ic(&x, &y) {
                ics.push(c);
            }
            if paired.len() >= 5 {
                paired.sort_by(|a, b| a.0.total_cmp(&b.0));
                let k = paired.len() / 5;
                let lo = paired[k - 1].0;
                let hi = paired[paired.len() - k].0;
                if lo < hi {
                    let side = |top: bool| {
                        avg(&paired
                            .iter()
                            .filter(|p| if top { p.0 >= hi } else { p.0 <= lo })
                            .map(|p| p.1)
                            .collect::<Vec<_>>())
                        .unwrap()
                    };
                    spreads.push(side(true) - side(false));
                }
            }
        }
        tests.push(json!({"name":FAMILIES.get(j).unwrap_or(&"Composite"),"eligible":eligible,"n":n,"dates":ics.len(),"ic":avg(&ics),"spread":avg(&spreads),"spread_dates":spreads.len()}));
    }
    json!({"tests":tests,"rows":data.rows.len(),"dates":days.len()})
}
pub fn fixtures(now: i64) -> Batch {
    let mut batch = Batch::default();
    let symbols = [
        "ALDR", "BRIK", "CRST", "DUNE", "ELMS", "FARO", "GLEN", "HELM", "IVYR", "JNPRX",
    ];
    let reasons = [
        "New legal reserve",
        "Quarterly earnings surprise",
        "Debt note revision",
        "Cluster of direct purchases",
        "Peer valuation gap",
        "Forecast disagreement",
    ];
    for d in (0..=32i64).rev() {
        let t = now - d * 86400;
        if d > 0 && (!weekday(day(t)) || d < 7) {
            continue;
        }
        for (i, ticker) in symbols.iter().enumerate() {
            let x = |j: usize| {
                ((i as f64 * 32.43 + d as f64 * 13.8 + j as f64 * 73.14).sin() * 45678.91).fract()
            };
            let signals = std::array::from_fn(|j| if (j + i) % 4 == 0 { None } else { Some(x(j)) });
            let mut r = Row {
                ticker: ticker.to_string(),
                at: t,
                event_at: t - 2100,
                signals,
                verified: i != 7,
                evidence: format!("Fictional example · {}", reasons[(i + d as usize) % 6]),
                option: None,
                stock: None,
                review: None,
            };
            if d == 0 && i < 8 {
                let positive = r.score() > 0.;
                r.option = Some(Quote {
                    expiry: (day(t) + Duration::days(40)).to_string(),
                    strike: 1000,
                    right: if positive { "call" } else { "put" }.into(),
                    bid: if i == 0 { 8 } else { 46 },
                    ask: if i == 0 { 9 } else { 49 },
                    delta: if positive { 0.42 } else { -0.42 },
                    size: 3,
                    oi: 350,
                    standard: true,
                    feed: if i == 3 { "indicative" } else { "synthetic" }.into(),
                    quote_at: t,
                    spot_at: t,
                    base_net: 90,
                    stress_net: 15,
                });
            }
            if d > 0 {
                batch.outcomes.push(Outcome {
                    ticker: r.ticker.clone(),
                    at: t,
                    known: t + 6 * 86400,
                    excess_bps: r.score() * 45. + x(11) * 220.,
                });
            }
            batch.rows.push(r);
        }
    }
    batch
}
