//! Standalone scenario calculator & implied-volatility solver.
//! Values are per share unless suffixed `_cents`. No broker or order path.
use crate::engine::R;
use serde::{Deserialize, Serialize};

pub fn american(
    right: &str,
    spot: f64,
    strike: f64,
    days: u32,
    iv: f64,
    rate: f64,
    n: usize,
) -> R<f64> {
    let sign = match right {
        "call" => 1.0,
        "put" => -1.0,
        _ => return Err("Use call or put".into()),
    };
    if !(1..=730).contains(&days)
        || !(50..=4000).contains(&n)
        || !(0.001..=5.0).contains(&iv)
        || !(-0.2..=0.5).contains(&rate)
        || !(0.001..=1e7).contains(&spot)
        || !(0.001..=1e7).contains(&strike)
    {
        return Err("Invalid scenario inputs".into());
    }
    let dt = f64::from(days) / (365.0 * n as f64);
    let up = (iv * dt.sqrt()).exp();
    let down = up.recip();
    let discount = (-rate * dt).exp();
    let p = (discount.recip() - down) / (up - down);
    if !(0.0..=1.0).contains(&p) {
        return Err("Invalid transition probability".into());
    }
    let payoff = |s: f64| (sign * (s - strike)).max(0.0);
    let ratio = up * up;
    let mut lowest = spot * down.powi(n as i32);
    let mut s = lowest;
    let mut values = vec![0.; n + 1];
    for v in &mut values {
        *v = payoff(s);
        s *= ratio;
    }
    for k in (0..n).rev() {
        lowest *= up;
        s = lowest;
        for j in 0..=k {
            let hold = discount * (p * values[j + 1] + (1.0 - p) * values[j]);
            values[j] = hold.max(payoff(s));
            s *= ratio;
        }
    }
    Ok(values[0])
}

/// Solve American implied volatility from a per-share option midpoint using bisection.
/// Checks intrinsic and upper arbitrage bounds before solving.
pub fn implied_vol(
    right: &str,
    spot: f64,
    strike: f64,
    days: u32,
    market_price: f64,
    rate: f64,
    n: usize,
) -> R<f64> {
    let sign = match right {
        "call" => 1.0,
        "put" => -1.0,
        _ => return Err("Use call or put".into()),
    };
    if !market_price.is_finite() || market_price <= 0.0 {
        return Err("Option midpoint must be positive".into());
    }
    let intrinsic = (sign * (spot - strike)).max(0.0);
    let upper = if right == "call" { spot } else { strike };
    if market_price < intrinsic - 1e-6 || market_price >= upper - 1e-6 {
        return Err("Option price violates arbitrage bounds".into());
    }
    let mut lo = 0.005_f64;
    let mut hi = 4.5_f64;
    let p_lo = american(right, spot, strike, days, lo, rate, n)?;
    let p_hi = american(right, spot, strike, days, hi, rate, n)?;
    if market_price < p_lo - 1e-4 || market_price > p_hi + 1e-4 {
        return Err("Option price outside solvable volatility bracket [0.5%, 450%]".into());
    }
    if market_price <= p_lo {
        return Ok(lo);
    }
    if market_price >= p_hi {
        return Ok(hi);
    }
    for _ in 0..56 {
        let mid = 0.5 * (lo + hi);
        let val = american(right, spot, strike, days, mid, rate, n)?;
        if val < market_price {
            lo = mid;
        } else {
            hi = mid;
        }
        if (hi - lo) < 1e-7 {
            break;
        }
    }
    let iv = 0.5 * (lo + hi);
    let check = american(right, spot, strike, days, iv, rate, n)?;
    if (check - market_price).abs() > (market_price * 0.02).max(0.01) {
        return Err("Implied volatility convergence check failed".into());
    }
    Ok(iv)
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ScenarioInput {
    pub right: String,
    pub entry_spot: f64,
    pub exit_spot: f64,
    pub strike: f64,
    pub entry_days: u32,
    pub exit_days: u32,
    #[serde(default = "default_rate")]
    pub rate: f64,
    pub entry_bid: f64,
    pub entry_ask: f64,
    #[serde(default)]
    pub entry_iv: Option<f64>,
    #[serde(default = "default_iv_shock")]
    pub iv_shock: f64,
    #[serde(default = "default_spread_mult")]
    pub spread_multiplier: f64,
    #[serde(default = "default_contracts")]
    pub contracts: i64,
    #[serde(default = "default_multiplier")]
    pub multiplier: i64,
    #[serde(default)]
    pub fees_cents: i64,
    #[serde(default = "default_steps")]
    pub steps: usize,
}

fn default_rate() -> f64 {
    0.04
}
fn default_iv_shock() -> f64 {
    0.10
}
fn default_spread_mult() -> f64 {
    2.0
}
fn default_contracts() -> i64 {
    1
}
fn default_multiplier() -> i64 {
    100
}
fn default_steps() -> usize {
    1200
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ScenarioOutput {
    pub entry_iv: f64,
    pub entry_mid: f64,
    pub entry_theo: f64,
    pub exit_iv_held_theo: f64,
    pub exit_iv_crush_theo: f64,
    pub base_exit_bid: f64,
    pub stress_exit_bid: f64,
    pub entry_debit_cents: i64,
    pub base_net_cents: i64,
    pub stress_net_cents: i64,
    pub zero_bid_net_cents: i64,
    pub expected_net_cents: i64,
}

pub fn evaluate_scenario(input: &ScenarioInput) -> R<ScenarioOutput> {
    if input.entry_bid <= 0.0
        || input.entry_ask <= input.entry_bid
        || input.exit_days > input.entry_days
        || input.contracts < 1
        || input.multiplier < 1
        || !(0.0..=2.0).contains(&input.iv_shock)
        || !(1.0..=10.0).contains(&input.spread_multiplier)
        || input.fees_cents < 0
    {
        return Err("Invalid option scenario parameters".into());
    }
    let entry_mid = 0.5 * (input.entry_bid + input.entry_ask);
    let half_spread = 0.5 * (input.entry_ask - input.entry_bid);
    let steps = input.steps.clamp(100, 2400);
    let entry_iv = match input.entry_iv {
        Some(iv) => iv,
        None => implied_vol(
            &input.right,
            input.entry_spot,
            input.strike,
            input.entry_days,
            entry_mid,
            input.rate,
            steps,
        )?,
    };
    let entry_theo = american(
        &input.right,
        input.entry_spot,
        input.strike,
        input.entry_days,
        entry_iv,
        input.rate,
        steps,
    )?;
    let sign = if input.right == "call" { 1.0 } else { -1.0 };
    let exit_iv_held_theo = if input.exit_days == 0 {
        (sign * (input.exit_spot - input.strike)).max(0.0)
    } else {
        american(
            &input.right,
            input.exit_spot,
            input.strike,
            input.exit_days,
            entry_iv,
            input.rate,
            steps,
        )?
    };
    let shocked_iv = (entry_iv - input.iv_shock).max(0.01);
    let exit_iv_crush_theo = if input.exit_days == 0 {
        exit_iv_held_theo
    } else {
        american(
            &input.right,
            input.exit_spot,
            input.strike,
            input.exit_days,
            shocked_iv,
            input.rate,
            steps,
        )?
    };
    let base_exit_bid = (exit_iv_held_theo - half_spread).max(0.0);
    let stress_exit_bid = (exit_iv_crush_theo - half_spread * input.spread_multiplier).max(0.0);
    let scale = (input.contracts * input.multiplier) as f64;
    let entry_debit_cents = (input.entry_ask * 100.0 * scale).round() as i64;
    let net_cents = |exit_bid: f64| -> i64 {
        ((exit_bid - input.entry_ask) * 100.0 * scale).round() as i64 - input.fees_cents
    };
    let base_net_cents = net_cents(base_exit_bid);
    let stress_net_cents = net_cents(stress_exit_bid);
    let zero_bid_net_cents = -entry_debit_cents - input.fees_cents;
    // Conservative equal weight across base and doubled-spread IV-shock scenarios
    let expected_net_cents = (base_net_cents + stress_net_cents) / 2;
    Ok(ScenarioOutput {
        entry_iv,
        entry_mid,
        entry_theo,
        exit_iv_held_theo,
        exit_iv_crush_theo,
        base_exit_bid,
        stress_exit_bid,
        entry_debit_cents,
        base_net_cents,
        stress_net_cents,
        zero_bid_net_cents,
        expected_net_cents,
    })
}

pub fn print_scenario(args: &[String]) -> R<()> {
    if args.len() != 7 {
        return Err("Usage: --price put|call SPOT STRIKE DAYS IV RATE".into());
    }
    let parse = |idx: usize| args[idx].parse::<f64>().map_err(crate::store::err);
    for n in [1200, 2400] {
        let result = american(
            &args[1],
            parse(2)?,
            parse(3)?,
            args[4].parse().map_err(crate::store::err)?,
            parse(5)?,
            parse(6)?,
            n,
        )?;
        println!(
            "{n} steps | {result:.6} per share | {:.2} for 100 shares",
            result * 100.
        );
    }
    Ok(())
}
