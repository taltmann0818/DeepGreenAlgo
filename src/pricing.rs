//! Standalone scenario calculator. Values are per share. No broker or order path.
use crate::engine::R;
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
