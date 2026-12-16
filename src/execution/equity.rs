//! Long-only equity candidates. Money is cents, quantities are billionths of
//! a share. Always round quantity down, including the fractional part.
use crate::{
    alpaca::Api,
    alpha::AssetAlphaResult,
    engine::{self, Book, Row, R},
    risk::Risk,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ONE: i64 = 1_000_000_000;

#[derive(Clone, Copy, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Iex {
    pub bid: i64,
    pub ask: i64,
    pub size: i64,
    pub quote_at: i64,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Stock {
    pub iex: Iex,
    pub fractionable: bool,
    pub alpha_pure: f64,
    pub opt_weight: f64,
    pub reserve_fraction: f64,
    pub base_exit_bid: i64,
    pub stress_exit_bid: i64,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Ticket {
    pub qty: String,
    pub debit_cents: i64,
    pub base_net: i64,
    pub stress_net: i64,
}

pub fn asset(api: &impl Api, ticker: &str) -> R<bool> {
    if !engine::symbol(ticker) || ticker.contains("..") {
        return Err("Invalid stock ticker".into());
    }
    let v = api.send(&format!("/v2/assets/{ticker}"), None)?;
    if v["symbol"] != ticker
        || v["class"] != "us_equity"
        || v["status"] != "active"
        || v["tradable"] != true
        || v["exchange"] == "OTC"
    {
        return Err("Inactive or unsupported stock".into());
    }
    Ok(v["fractionable"] == true)
}

pub fn quantity_string(n: i64) -> String {
    format!("{}.{:09}", n / ONE, n % ONE)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

pub fn quantity(v: &Value) -> R<i64> {
    let s = v.as_str().ok_or("Missing broker quantity")?;
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || frac.len() > 9
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|c| c.is_ascii_digit())
    {
        return Err("Unsupported quantity precision".into());
    }
    format!("{whole}{frac:0<9}")
        .parse::<i64>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or("Expected a positive long quantity".into())
}

impl Stock {
    pub fn validate(&self, at: i64) -> R<()> {
        let q = self.iex;
        if !(946684800..=at).contains(&q.quote_at)
            || !(1..=1_000_000).contains(&q.ask)
            || q.bid <= 0
            || q.bid >= q.ask
            || q.size < 0
            || !self.alpha_pure.is_finite()
            || !(-1.0..=1.0).contains(&self.opt_weight)
            || !(0.0..=0.5).contains(&self.reserve_fraction)
            || !(0..=2_000_000).contains(&self.base_exit_bid)
            || !(0..=self.base_exit_bid).contains(&self.stress_exit_bid)
        {
            return Err("Invalid IEX quote, weight or stock scenario".into());
        }
        Ok(())
    }

    // Use the smaller of the absolute and residual forecasts. Stress the
    // horizon by one idiosyncratic standard deviation and double the spread.
    pub fn from_alpha(
        a: &AssetAlphaResult,
        iex: Iex,
        fractionable: bool,
        reserve_fraction: f64,
        horizon: usize,
    ) -> Self {
        let h = horizon as f64;
        let base = (a.alpha_daily * h).min(a.r_hat_h).clamp(-0.35, 0.35);
        let stress = base - h.sqrt() * a.sigma_idio_daily;
        let mid = (iex.bid + iex.ask) as f64 / 2.;
        let half = (iex.ask - iex.bid) as f64 / 2.;
        Self {
            iex,
            fractionable,
            alpha_pure: a.alpha_pure,
            opt_weight: a.opt_weight,
            reserve_fraction,
            base_exit_bid: (mid * base.exp() - half).max(0.).floor() as i64,
            stress_exit_bid: (mid * stress.exp() - 2. * half).max(0.).floor() as i64,
        }
    }

    pub fn ticket(&self, b: &Book, risk: Risk) -> Result<Ticket, &'static str> {
        if self.alpha_pure <= 0. || self.opt_weight <= 0. {
            return Err("No long allocation");
        }
        let target = (risk.capital(b) as f64 * (1. - self.reserve_fraction) * self.opt_weight)
            .floor() as i64;
        let cents = target.min(risk.spendable(b));
        let ask = self.iex.ask;
        if cents < 100 || ask <= 0 {
            return Err("Cost limit");
        }
        let raw = i128::from(cents) * i128::from(ONE) / i128::from(ask);
        let mut qty = i64::try_from(raw).map_err(|_| "Size limit")?;
        if !self.fractionable {
            qty = qty / ONE * ONE;
        }
        if qty == 0 {
            return Err("Whole share exceeds target");
        }
        if self.iex.size.saturating_mul(ONE) < qty {
            return Err("Liquidity");
        }
        let value = |px: i64| i128::from(px) * i128::from(qty);
        let scale = i128::from(ONE);
        let debit_cents = ((value(ask) + scale - 1) / scale) as i64;
        let net =
            |bid| i64::try_from((value(bid) - value(ask)).div_euclid(scale)).unwrap_or(i64::MIN);
        Ok(Ticket {
            qty: quantity_string(qty),
            debit_cents,
            base_net: net(self.base_exit_bid),
            stress_net: net(self.stress_exit_bid),
        })
    }
}

pub fn gate(r: &Row, b: &Book, t: i64, risk: Risk) -> Result<Ticket, &'static str> {
    stock_gate(r, b, t, risk, false)
}
pub(crate) fn stock_gate(
    r: &Row,
    b: &Book,
    t: i64,
    risk: Risk,
    automated_evidence: bool,
) -> Result<Ticket, &'static str> {
    if let Some(reason) = risk.block(b, t) {
        return Err(reason);
    }
    let stock = r.stock.as_ref().ok_or("Study only")?;
    if !automated_evidence && (!r.verified || r.signals[..5].iter().all(Option::is_none)) {
        return Err("Review evidence");
    }
    if r.at <= b.last_trade || r.at > t || !r.input_current(t) || t - r.at > 900 {
        return Err("Old observation");
    }
    if r.score() <= 0. {
        return Err("Direction");
    }
    let q = stock.iex;
    if !(0..=5).contains(&(t - q.quote_at)) {
        return Err("Check quote");
    }
    if !engine::spread_ok(q.bid, q.ask) {
        return Err("Liquidity");
    }
    let ticket = stock.ticket(b, risk)?;
    if ticket.base_net <= 0 || ticket.stress_net <= 0 {
        return Err("Weak edge");
    }
    Ok(ticket)
}
