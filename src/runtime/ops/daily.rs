//! Keep the daily evidence visible even when the model focuses on a single topic.
use crate::{
    engine::{FAMILIES, R},
    store::err,
};
use rusqlite::Connection;
use serde_json::{json, Value};

pub(super) const LIMIT: usize = 500;

// Recently archived can mean an old filing was backfilled. Bound both dates.
pub(super) fn filings(c: &Connection, t: i64) -> R<Vec<Value>> {
    let mut stmt = c
        .prepare(
            "SELECT v FROM filings WHERE t<=?1 AND json_extract(v,'$.filed')
         BETWEEN date(?1,'unixepoch','-1 day') AND date(?1,'unixepoch')
         ORDER BY t DESC,k DESC LIMIT 8",
        )
        .map_err(err)?;
    let records = stmt
        .query_map([t], |r| r.get::<_, String>(0))
        .map_err(err)?;
    records
        .map(|r| {
            let f: Value = serde_json::from_str(&r.map_err(err)?).map_err(err)?;
            Ok(json!({"issuer":f["issuer"], "form":f["type"], "filed":f["filed"], "id":f["id"]}))
        })
        .collect()
}

// Snapshot rankings contain one row per ticker as of the report cutoff.
// Count every row, including those outside the prompt's top/bottom examples.
fn breadth(rows: &[Value]) -> String {
    let mut scored = vec![];
    let mut missing = vec![];
    for (i, family) in FAMILIES.iter().enumerate() {
        let (mut positive, mut negative, mut zero) = (0, 0, 0);
        for score in rows.iter().filter_map(|r| r["row"]["signals"][i].as_f64()) {
            if score > 0.0 {
                positive += 1;
            } else if score < 0.0 {
                negative += 1;
            } else {
                zero += 1;
            }
        }
        if positive + negative + zero == 0 {
            missing.push(*family);
        } else {
            scored.push(format!("{family} {positive}/{negative}/{zero}"));
        }
    }
    let mut lines = vec![];
    if !scored.is_empty() {
        lines.push(format!(
            "Latest scores (+/−/zero) across {} symbols — {}.",
            rows.len(),
            scored.join(", ")
        ));
    }
    if !missing.is_empty() {
        lines.push(format!("No scores for {}.", missing.join(", ")));
    }
    if !rows.is_empty() {
        let verified = rows.iter().filter(|r| r["row"]["verified"] == true).count();
        lines.push(format!("{verified} verified rows."));
    }
    lines.join(" ")
}

fn activity(c: &Connection, snap: &Value, t: i64) -> R<String> {
    if snap["demo"] == true {
        return Ok("Sample workspace. No paper account.".into());
    }
    let paper = &snap["paper"];
    let (Some(sync), Some(positions)) = (
        paper["synced"].as_i64().filter(|s| *s <= t),
        paper["positions"].as_array(),
    ) else {
        return Ok("Paper activity unavailable.".into());
    };
    // Use the journals, not the truncated order and fill lists in the UI.
    let (orders, fills): (i64, i64) = c
        .query_row(
            "WITH events(kind,at) AS (
           SELECT 'order', julianday(json_extract(v,'$.submitted_at')) FROM orders
           UNION ALL
           SELECT 'fill', julianday(json_extract(v,'$.transaction_time')) FROM fills)
         SELECT count(*) FILTER (WHERE kind='order'), count(*) FILTER (WHERE kind='fill')
         FROM events WHERE at > julianday(?1,'unixepoch')-1 AND at <= julianday(?1,'unixepoch')",
            [sync],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    let at = chrono::DateTime::from_timestamp(sync, 0).ok_or("Invalid paper sync time")?;
    let pnl = snap["book"]["daily"]
        .as_i64()
        .map(|n| format!(", daily P&L ${:.2}", n as f64 / 100.0))
        .unwrap_or_default();
    let plural = |n: i64| if n == 1 { "" } else { "s" };
    Ok(format!(
        "Paper at {} UTC — {} position{}{pnl}. Prior 24h — {orders} order{}, {fills} fill{}.",
        at.format("%b %d %H:%M"),
        positions.len(),
        plural(positions.len() as i64),
        plural(orders),
        plural(fills)
    ))
}

pub(super) fn facts(
    c: &Connection,
    snap: &Value,
    rows: &[Value],
    credit: &Value,
    t: i64,
) -> R<Value> {
    let ages = super::quote_ages(rows, t);
    let quotes = format!(
        "Saved quotes — {} within 5s, {} stale.",
        ages["fresh_within_5s"], ages["stale_over_5s"]
    );
    Ok(json!({
        "summary": format!("{}\n{}", breadth(rows), activity(c, snap, t)?),
        "risk": format!("{quotes}\n{}", crate::credit::daily_line(credit))
    }))
}

// Reserve room for the exact figures before requesting commentary. Validate
// the complete sections again after assembly, independent of schema support.
pub(super) fn set_limits(schema: &mut Value, facts: &Value) {
    for key in ["summary", "risk", "next_test"] {
        let used = facts[key].as_str().map_or(0, |s| s.chars().count() + 1);
        schema["properties"][key]["maxLength"] = json!(LIMIT.saturating_sub(used));
    }
}

pub(super) fn assemble(report: &mut Value, facts: &Value) -> R<()> {
    for key in ["summary", "risk", "next_test"] {
        let text = report[key].as_str().ok_or("Missing daily section")?.trim();
        let complete = match facts[key].as_str() {
            Some(line) => format!("{line}\n{text}"),
            None => text.to_string(),
        };
        if complete.chars().count() > LIMIT {
            return Err(format!("Daily {key} exceeds {LIMIT} characters"));
        }
        report[key] = Value::String(complete);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_filings_exclude_backfills_and_later_receipts() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            r#"
            CREATE TABLE filings(k TEXT, t INTEGER, v TEXT);
            INSERT INTO filings VALUES
              ('old', 86400, '{"filed":"1969-12-31"}'),
              ('known', 86400, '{"filed":"1970-01-01","id":"known"}'),
              ('late', 86401, '{"filed":"1970-01-02"}'),
              ('future', 86400, '{"filed":"1970-01-03"}');
        "#,
        )
        .unwrap();
        let result = filings(&c, 86400).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["id"], "known");
    }

    #[test]
    fn counts_every_symbol_and_distinguishes_missing_from_zero() {
        let mut rows = vec![json!({"row":{"signals":[null,null,null,null,null,-1]}}); 19];
        rows[9] = json!({"row":{"signals":[0,1,null,-1,null,0]}});
        let line = breadth(&rows);
        assert!(line.contains("Legal 0/0/1, Earnings 1/0/0, Insiders 0/1/0, Forecast 0/18/1"));
        assert!(line.contains("No scores for Footnotes, BDC"));
        for family in FAMILIES {
            assert!(breadth(&[]).contains(family));
        }
    }

    #[test]
    fn paper_activity_uses_only_the_day_through_the_last_sync() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            r#"
            CREATE TABLE orders(v TEXT);
            CREATE TABLE fills(v TEXT);
            INSERT INTO orders VALUES
              ('{"submitted_at":"1970-01-01T00:00:00Z"}'),
              ('{"submitted_at":"1970-01-01T00:01:00Z"}'),
              ('{"submitted_at":"1970-01-02T00:00:00Z"}'),
              ('{"submitted_at":"1970-01-02T00:00:00.100Z"}');
            INSERT INTO fills VALUES
              ('{"transaction_time":"1970-01-01T18:30:00-05:00"}'),
              ('{"transaction_time":"1970-01-02T00:01:00Z"}');
        "#,
        )
        .unwrap();
        let snap = json!({"paper":{"synced":86400,"positions":[{},{}]},"book":{"daily":-207}});
        let line = activity(&c, &snap, 86500).unwrap();
        assert!(line.contains("2 positions, daily P&L $-2.07"));
        assert!(line.contains("2 orders, 1 fill"));
        assert!(activity(&c, &snap, 86399).unwrap().contains("unavailable"));
        assert!(activity(&c, &Value::Null, 86500)
            .unwrap()
            .contains("unavailable"));
    }

    #[test]
    fn finished_sections_allow_exactly_500_unicode_characters() {
        let facts = json!({"summary":"é","risk":"±"});
        let mut schema = json!({"properties":{}});
        set_limits(&mut schema, &facts);
        for key in ["summary", "risk", "next_test"] {
            let capacity = schema["properties"][key]["maxLength"].as_u64().unwrap() as usize;
            let mut report = json!({"summary":"ok","risk":"ok","next_test":"ok"});
            report[key] = json!("é".repeat(capacity));
            assemble(&mut report, &facts).unwrap();
            assert_eq!(report[key].as_str().unwrap().chars().count(), 500);
            let mut long = json!({"summary":"ok","risk":"ok","next_test":"ok"});
            long[key] = json!("é".repeat(capacity + 1));
            assert!(assemble(&mut long, &facts).is_err());
        }
    }
}
