//! Paper-only limits. The historical study has an independent configuration.
use crate::engine::{day, Book, R};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Risk {
    pub capital_cents: i64,
    pub entry_bps: i64,
    pub reserve_cents: i64,
    pub daily_loss_cents: i64,
    pub drawdown_bps: i64,
}

impl Default for Risk {
    fn default() -> Self {
        Self {
            capital_cents: 50_000,
            entry_bps: 200,
            reserve_cents: 100,
            daily_loss_cents: 1_000,
            drawdown_bps: 600,
        }
    }
}

pub const LABELS: [&str; 5] = [
    "Capital ceiling ($)",
    "Per entry (%)",
    "Cash reserve per entry ($)",
    "Daily loss pause ($)",
    "Peak drawdown pause (%)",
];

impl Risk {
    pub fn validate(&self) -> R<()> {
        if !(1..=10_000_000_000_000).contains(&self.capital_cents)
            || !(1..=10_000_000_000_000).contains(&self.daily_loss_cents)
            || !(1..=10_000).contains(&self.entry_bps)
            || !(1..=10_000).contains(&self.drawdown_bps)
        {
            return Err("Use positive dollar amounts and percentages from 0.01 to 100".into());
        }
        if self.reserve_cents < 0
            || self.reserve_cents >= self.capital_cents * self.entry_bps / 10_000
        {
            return Err("Reserve must be nonnegative and leave room in the entry budget".into());
        }
        Ok(())
    }

    pub fn increases_from(self, old: Self) -> bool {
        self.capital_cents > old.capital_cents
            || self.entry_bps > old.entry_bps
            || self.reserve_cents < old.reserve_cents
            || self.daily_loss_cents > old.daily_loss_cents
            || self.drawdown_bps > old.drawdown_bps
    }

    pub fn capital(self, b: &Book) -> i64 {
        // sync caps book cash at nonnegative equity.
        b.cash.clamp(0, self.capital_cents)
    }

    pub fn budget(self, b: &Book) -> i64 {
        self.capital(b) * self.entry_bps / 10_000
    }

    pub fn spendable(self, b: &Book) -> i64 {
        (self.budget(b) - self.reserve_cents).max(0)
    }

    pub fn block(self, b: &Book, t: i64) -> Option<&'static str> {
        if b.busy {
            return Some("Position or order");
        }
        if b.halted
            || b.cash <= 0
            || i128::from(b.cash) * 10_000
                <= i128::from(b.high) * i128::from(10_000 - self.drawdown_bps)
            || (b.date == day(t).to_string() && b.daily <= -self.daily_loss_cents)
        {
            return Some("Risk pause");
        }
        None
    }

    pub fn fields(self) -> [String; 5] {
        [
            self.capital_cents,
            self.entry_bps,
            self.reserve_cents,
            self.daily_loss_cents,
            self.drawdown_bps,
        ]
        .map(|v| format!("{}.{:02}", v / 100, v % 100))
    }

    pub fn parse(fields: &[String; 5]) -> R<Self> {
        let mut values = [0; 5];
        for (i, raw) in fields.iter().enumerate() {
            let invalid = || {
                format!(
                    "{} needs a number with at most two decimal places",
                    LABELS[i]
                )
            };
            let s = raw.trim();
            let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
            if whole.is_empty() && frac.is_empty()
                || frac.len() > 2
                || !whole
                    .bytes()
                    .chain(frac.bytes())
                    .all(|v| v.is_ascii_digit())
            {
                return Err(invalid());
            }
            values[i] = format!("{whole}{frac:0<2}")
                .parse::<i64>()
                .map_err(|_| invalid())?;
        }
        let [capital_cents, entry_bps, reserve_cents, daily_loss_cents, drawdown_bps] = values;
        let risk = Self {
            capital_cents,
            entry_bps,
            reserve_cents,
            daily_loss_cents,
            drawdown_bps,
        };
        risk.validate()?;
        Ok(risk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_limits_confirm_all_increases_and_stop_at_thresholds() {
        let r = Risk::default();
        assert_eq!(Risk::parse(&r.fields()).unwrap(), r);
        let b = Book::default();
        assert_eq!(r.spendable(&b), 900);
        let mut fields = r.fields();
        for s in ["1.001", "nan", "-1", "1e1", "0", "100.01", ""] {
            fields[1] = s.into();
            assert!(Risk::parse(&fields).is_err());
        }
        fields[1] = "2.5".into();
        let higher = Risk::parse(&fields).unwrap();
        assert!(higher.increases_from(r));
        assert!(!r.increases_from(higher));
        assert_eq!(higher.spendable(&b), 1150);
        assert!(Risk {
            reserve_cents: 0,
            ..r
        }
        .increases_from(r));
        let mut b = Book {
            cash: 47_001,
            ..Book::default()
        };
        assert!(r.block(&b, crate::DEMO_START).is_none());
        b.cash -= 1;
        assert!(r.block(&b, crate::DEMO_START).is_some());
    }
}
