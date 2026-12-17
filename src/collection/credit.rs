//! Prospective market-wide evidence. Only the collector contacts providers.
//! Every read uses local receipt time, including corrections to old report dates.
use super::sources;
use crate::{
    engine::{day, parse_date, R},
    environment as env, now,
    store::err,
    App,
};
use chrono::{DateTime, Duration, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
enum Feed {
    Fred(&'static str),
    Finra,
    Cftc,
}

const FEEDS: [Feed; 4] = [
    Feed::Fred("BAMLC0A0CM"),
    Feed::Fred("BAMLH0A0HYM2"),
    Feed::Finra,
    Feed::Cftc,
];

impl Feed {
    fn name(self) -> &'static str {
        match self {
            Self::Fred(series) => series,
            Self::Finra => "FINRA_corporateMarketBreadth_all",
            Self::Cftc => "CFTC_TFF_043602_futures_only",
        }
    }

    fn metric(self) -> &'static str {
        match self {
            Self::Fred("BAMLC0A0CM") => "investment_grade_oas_bp",
            Self::Fred(_) => "high_yield_oas_bp",
            Self::Finra => "net_advances_over_advances_plus_declines",
            Self::Cftc => "ust_10y_leveraged_funds_net_over_open_interest",
        }
    }

    fn max_days(self) -> i64 {
        if matches!(self, Self::Cftc) {
            14
        } else {
            5
        }
    }

    fn fetch(self) -> R<Value> {
        match self {
            Self::Fred(series) => sources::query(&["fred".into(), series.into()]),
            Self::Finra => finra(),
            // TFF futures-only view. Never pool combined and futures-only rows.
            Self::Cftc => sources::download_rows(concat!(
                "header = \"Accept: application/json\"\n",
                "url = \"https://publicreporting.cftc.gov/resource/gpe5-46if.json?",
                "cftc_contract_market_code=043602&%24limit=4&%24order=report_date_as_yyyy_mm_dd%20DESC\"\n"
            )),
        }
    }

    fn normalize(self, raw: &Value, today: NaiveDate) -> R<Value> {
        let rows = match self {
            Self::Fred(_) => &raw["observations"],
            _ => raw,
        }
        .as_array()
        .ok_or("Missing observations")?;
        let mut series = BTreeMap::new();
        for row in rows {
            let (date, value, details) = match self {
                Self::Fred(_) => {
                    if row["value"] == "." {
                        continue;
                    }
                    let pct = number(&row["value"])?;
                    if !(-100.0..=1000.0).contains(&pct) {
                        return Err("Invalid spread".into());
                    }
                    (date_field(row, "date")?, pct * 100.0, json!({}))
                }
                Self::Finra => {
                    if !row["productCategory"]
                        .as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("all securities"))
                    {
                        continue;
                    }
                    let up = count(&row["advances"])?;
                    let down = count(&row["declines"])?;
                    let volume = number(&row["totalVolume"])?;
                    if up + down == 0.0 || volume < 0.0 {
                        return Err("Invalid breadth".into());
                    }
                    (
                        date_field(row, "tradeReportDate")?,
                        (up - down) / (up + down),
                        json!({"advances":up,"declines":down,"total_volume_reported":volume}),
                    )
                }
                Self::Cftc => {
                    if row["cftc_contract_market_code"] != "043602"
                        || row["futonly_or_combined"] != "FutOnly"
                    {
                        return Err("Incorrect contract or report".into());
                    }
                    let date = row["report_date_as_yyyy_mm_dd"]
                        .as_str()
                        .and_then(|s| s.strip_suffix("T00:00:00.000"))
                        .ok_or("Invalid report date")?;
                    let long = count(&row["lev_money_positions_long"])?;
                    let short = count(&row["lev_money_positions_short"])?;
                    let oi = count(&row["open_interest_all"])?;
                    if oi == 0.0 || long > oi || short > oi {
                        return Err("Invalid positioning".into());
                    }
                    (
                        parse_date(date)?,
                        (long - short) / oi,
                        json!({"long":long,"short":short,"open_interest":oi}),
                    )
                }
            };
            if date > today || series.insert(date, (value, details)).is_some() {
                return Err("Future or duplicate date".into());
            }
        }
        let (date, (value, mut out)) = series.pop_last().ok_or("Empty series")?;
        out["date"] = json!(date.to_string());
        out["value"] = json!(value);
        if let Some((previous, (prior, _))) = series.pop_last() {
            if (date - previous).num_days() <= self.max_days() {
                out["previous_date"] = json!(previous.to_string());
                out["change"] = json!(value - prior);
            }
        }
        Ok(out)
    }
}

fn date_field(row: &Value, field: &str) -> R<NaiveDate> {
    parse_date(row[field].as_str().ok_or("Missing date")?)
}

fn number(v: &Value) -> R<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
        .ok_or_else(|| "Invalid number".into())
}

fn count(v: &Value) -> R<f64> {
    let n = number(v)?;
    if n.fract() != 0.0 || !(0.0..=1e12).contains(&n) {
        return Err("Invalid count".into());
    }
    Ok(n)
}

fn finra() -> R<Value> {
    let [id, secret] = env::FINRA.map(|key| env::get(key).unwrap_or_default());
    finra_with(id, secret, sources::download, sources::download_rows)
}

fn finra_with(
    id: &str,
    secret: &str,
    authenticate: impl FnOnce(&str) -> R<Value>,
    query: impl FnOnce(&str) -> R<Value>,
) -> R<Value> {
    if id.contains(':')
        || [id, secret].iter().any(|s| {
            s.is_empty()
                || s.len() > 1024
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
        })
    {
        return Err("Invalid FINRA client pair".into());
    }
    // curl performs Basic encoding. The token stays in memory and stdin only.
    let auth = authenticate(&format!(
        "url = \"https://ews.fip.finra.org/fip/rest/ews/oauth2/access_token?grant_type=client_credentials\"\nrequest = \"POST\"\nuser = \"{id}:{secret}\"\n"
    ))?;
    let token = auth["access_token"]
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 16384
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=*".contains(&b))
        })
        .ok_or("Invalid FINRA access token")?;
    let end = day(now());
    let body = json!({"limit":200,"dateRangeFilters":[{"fieldName":"tradeReportDate",
        "startDate":(end-Duration::days(14)).to_string(),"endDate":end.to_string()}]});
    let rows = query(&format!(
        "url = \"https://api.finra.org/data/group/fixedIncomeMarket/name/corporateMarketBreadth\"\nheader = \"Accept: application/json\"\nheader = \"Content-Type: application/json\"\nheader = \"Authorization: Bearer {token}\"\ndata = {}\n",
        json!(body.to_string())
    ))?;
    if rows.as_array().is_some_and(|a| a.len() >= 200) {
        return Err("Incomplete FINRA response".into());
    }
    Ok(rows)
}

pub fn collect(app: &App) -> R<String> {
    if app.demo {
        return Err("No collection in sample mode".into());
    }
    let mut successes = 0;
    let mut report = vec![];
    for feed in FEEDS {
        let configured = match feed {
            Feed::Fred(_) => env::get(env::FRED).is_some(),
            Feed::Finra => env::get(env::FINRA[0]).is_some(),
            Feed::Cftc => true,
        };
        // Do not lock the workspace while waiting for network responses.
        let (status, body) = if !configured {
            ("unconfigured", None)
        } else {
            match feed.fetch() {
                Err(_) => ("download_failed", None),
                Ok(raw) => match feed.normalize(&raw, day(now())) {
                    Ok(v) => {
                        successes += 1;
                        ("received", Some(v.to_string()))
                    }
                    Err(_) => ("invalid_or_empty", None),
                },
            }
        };
        app.db()?
            .conn
            .execute(
                "INSERT INTO credit_snapshots(source,known_at,status,body) VALUES(?1,?2,?3,?4)",
                params![feed.name(), now(), status, body],
            )
            .map_err(err)?;
        report.push(format!("{} {status}", feed.name()));
    }
    let report = report.join(", ");
    if successes == 0 {
        Err(report)
    } else {
        Ok(report)
    }
}

/// The encoder needs the history of receipts, including revisions. Selecting
/// only the latest snapshot would project a later report into earlier sessions.
pub(crate) fn positioning_history(c: &Connection, t: i64) -> R<Vec<crate::signals::Positioning>> {
    let mut query = c.prepare(
        "SELECT known_at,body FROM credit_snapshots WHERE source=?1 AND known_at BETWEEN ?2 AND ?3
         AND status='received' AND body IS NOT NULL ORDER BY known_at,id",
    ).map_err(err)?;
    let mut rows = query.query(params![Feed::Cftc.name(), t - 100 * 86400, t]).map_err(err)?;
    let mut reports = Vec::new();
    while let Some(row) = rows.next().map_err(err)? {
        let body: String = row.get(1).map_err(err)?;
        let mut data: Value = serde_json::from_str(&body).map_err(err)?;
        if !data.is_object() {
            return Err("Invalid positioning snapshot".into());
        }
        data["known_at"] = json!(row.get::<_, i64>(0).map_err(err)?);
        reports.push(serde_json::from_value(data).map_err(err)?);
    }
    Ok(reports)
}

pub fn summary(c: &Connection, t: i64) -> R<Value> {
    let today = DateTime::from_timestamp(t, 0)
        .ok_or("Invalid credit cutoff")?
        .date_naive();
    let mut feeds = json!({});
    let mut fresh = 0;
    for feed in FEEDS {
        let mut item = json!({"metric":feed.metric(),"status":"missing"});
        let attempt: Option<(i64, String)> = c
            .query_row(
                "SELECT known_at,status FROM credit_snapshots WHERE source=?1 AND known_at<=?2
             ORDER BY known_at DESC,id DESC LIMIT 1",
                params![feed.name(), t],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(err)?;
        if let Some((at, status)) = attempt {
            item["attempt_at"] = json!(at);
            item["last_attempt"] = json!(status);
        }
        let latest: Option<(i64,String)> = c.query_row(
            "SELECT known_at,body FROM credit_snapshots WHERE source=?1 AND known_at<=?2 AND body IS NOT NULL
             ORDER BY known_at DESC,id DESC LIMIT 1", params![feed.name(),t],
             |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(err)?;
        if let Some((at, body)) = latest {
            let data: Value = serde_json::from_str(&body).map_err(err)?;
            let date = date_field(&data, "date")?;
            item["known_at"] = json!(at);
            item["observed"] = json!(date.to_string());
            if date <= day(at) && (today - date).num_days() <= feed.max_days() {
                item["status"] = json!("fresh");
                item["data"] = data;
                fresh += 1;
            } else {
                item["status"] = json!("stale");
            }
        }
        feeds[feed.name()] = item;
    }
    let ig = &feeds["BAMLC0A0CM"]["data"];
    let hy = &feeds["BAMLH0A0HYM2"]["data"];
    let gap = if ig["date"] == hy["date"] {
        hy["value"]
            .as_f64()
            .zip(ig["value"].as_f64())
            .map(|(hy, ig)| hy - ig)
    } else {
        None
    };
    Ok(
        json!({"family":"credit_markets","scope":"market_context_only","as_of":t,
        "fresh_feeds":fresh,"hy_minus_ig_bp":gap,"feeds":feeds}),
    )
}

/// Spell out units for small language models. The archive and MCP retain ratios.
pub fn brief_context(c: &Connection, t: i64) -> R<Value> {
    let mut context = summary(c, t)?;
    let ig = &context["feeds"]["BAMLC0A0CM"]["data"];
    let hy = &context["feeds"]["BAMLH0A0HYM2"]["data"];
    let gap_change = if context["hy_minus_ig_bp"].is_number()
        && ig["previous_date"].is_string()
        && ig["previous_date"] == hy["previous_date"]
    {
        hy["change"]
            .as_f64()
            .zip(ig["change"].as_f64())
            .map(|(hy, ig)| hy - ig)
    } else {
        None
    };
    if let Some(fields) = context.as_object_mut() {
        if let Some(gap) = fields.remove("hy_minus_ig_bp") {
            fields.insert("hy_minus_ig_level_bp".into(), gap);
        }
    }
    context["hy_minus_ig_change_bp"] = json!(gap_change);
    for feed in [Feed::Finra, Feed::Cftc] {
        let item = &mut context["feeds"][feed.name()];
        let Some(data) = item["data"].as_object_mut() else {
            continue;
        };
        if matches!(feed, Feed::Cftc) {
            // Only the normalized net exposure belongs in the short brief.
            data.remove("long");
            data.remove("short");
            data.remove("open_interest");
        }
        for (field, units) in [("value", "percent"), ("change", "change_percentage_points")] {
            if let Some(n) = data.remove(field).and_then(|v| v.as_f64()) {
                data.insert(units.into(), json!((n * 10000.0).round() / 100.0));
            }
        }
    }
    Ok(context)
}

/// Render the same fresh, unit-normalized evidence sent to the daily analyst.
pub fn daily_line(context: &Value) -> String {
    let mut parts = vec![];
    for feed in FEEDS {
        let item = &context["feeds"][feed.name()];
        let data = &item["data"];
        let label = match feed {
            Feed::Fred("BAMLC0A0CM") => "FRED IG",
            Feed::Fred(_) => "FRED HY",
            Feed::Finra => "FINRA corporate bond breadth",
            Feed::Cftc => "CFTC 10Y leveraged funds net",
        };
        let date = item["observed"].as_str().unwrap_or_default();
        let mut line = match feed {
            Feed::Fred(_) => data["value"].as_f64().map(|n| {
                let change = data["change"]
                    .as_f64()
                    .map(|d| format!(" ({d:+.0} bp)"))
                    .unwrap_or_default();
                format!("{label} {n:.0} bp{change} on {date}")
            }),
            Feed::Finra => data["percent"].as_f64().map(|n| {
                let change = data["change_percentage_points"]
                    .as_f64()
                    .map(|d| format!(" ({d:+.2} pp)"))
                    .unwrap_or_default();
                format!("{label} {n:.2}%{change} on {date}")
            }),
            Feed::Cftc => data["percent"]
                .as_f64()
                .map(|n| format!("{label} {n:+.2}% of open interest on {date}")),
        }
        .unwrap_or_else(|| format!("{label} {}", item["status"].as_str().unwrap_or("missing")));
        if item["last_attempt"]
            .as_str()
            .is_some_and(|status| status != "received")
        {
            line.push_str(" (refresh failed)");
        }
        parts.push(line);
    }
    format!("Credit markets — {}.", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEMO_START;

    #[test]
    fn brief_separates_levels_from_changes_and_preserves_archive_units() {
        let app = App::new(Default::default(), true).unwrap();
        let c = &app.db().unwrap().conn;
        let t = DEMO_START;
        for (feed, level, change) in [
            (FEEDS[0], 100.0, 2.0),
            (FEEDS[1], 380.0, 6.0),
            (Feed::Finra, 0.02537, -0.11444),
            (Feed::Cftc, -0.414516, -0.01997),
        ] {
            let data = json!({"date":"2026-12-14","previous_date":"2026-12-11","value":level,"change":change});
            c.execute("INSERT INTO credit_snapshots(source,known_at,status,body) VALUES(?1,?2,'received',?3)",
                params![feed.name(),t,data.to_string()]).unwrap();
        }
        assert!(positioning_history(c, t - 1).unwrap().is_empty());
        let reports = positioning_history(c, t).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].known_at, t);
        assert_eq!(reports[0].value, -0.414516);
        let ctx = brief_context(c, t).unwrap();
        let line = daily_line(&ctx);
        assert!(line.contains("FRED IG 100 bp (+2 bp)"));
        assert!(line.contains("FRED HY 380 bp (+6 bp)"));
        assert!(line.contains("FINRA corporate bond breadth 2.54% (-11.44 pp)"));
        assert!(line.contains("CFTC 10Y leveraged funds net -41.45% of open interest"));
        let stale = daily_line(&brief_context(c, t + 15 * 86400).unwrap());
        assert!(stale.contains("FRED IG stale"));
        assert!(!stale.contains("100 bp") && !stale.contains("41.45%"));
        assert_eq!(ctx["hy_minus_ig_level_bp"], 280.0);
        assert_eq!(ctx["hy_minus_ig_change_bp"], 4.0);
        let breadth = &ctx["feeds"][Feed::Finra.name()]["data"];
        assert_eq!(breadth["percent"], 2.54);
        assert_eq!(breadth["change_percentage_points"], -11.44);
        let positioning = &ctx["feeds"][Feed::Cftc.name()]["data"];
        assert_eq!(positioning["percent"], -41.45);
        assert!(positioning.get("value").is_none());
        assert_eq!(
            summary(c, t).unwrap()["feeds"][Feed::Cftc.name()]["data"]["value"],
            -0.414516
        );
        assert!(brief_context(c, t - 1).unwrap()["hy_minus_ig_change_bp"].is_null());
        c.execute("UPDATE credit_snapshots SET body=json_set(body,'$.previous_date','2026-12-10') WHERE source=?1",
            [FEEDS[0].name()]).unwrap();
        assert!(brief_context(c, t).unwrap()["hy_minus_ig_change_bp"].is_null());
    }

    #[test]
    fn spreads_use_basis_points_and_prior_nonmissing_date() {
        let raw = json!({"observations":[
            {"date":"2026-12-10","value":"1.25"},
            {"date":"2026-12-14","value":"1.50"},
            {"date":"2026-12-11","value":"."}
        ]});
        let feed = FEEDS[0];
        let v = feed.normalize(&raw, day(DEMO_START)).unwrap();
        assert_eq!(v["value"], 150.0);
        assert_eq!(v["change"], 25.0);
        assert_eq!(v["previous_date"], "2026-12-10");
        assert!(feed.normalize(&raw, day(DEMO_START - 86400)).is_err());
        for bad in [".", "NaN", "inf", "invalid"] {
            assert!(feed
                .normalize(
                    &json!({"observations":[{"date":"2026-12-14","value":bad}]}),
                    day(DEMO_START)
                )
                .is_err());
        }
    }

    #[test]
    fn finra_uses_separate_auth_and_bounded_query() {
        let rows = finra_with(
            "client",
            "example",
            |config| {
                assert!(config.contains("grant_type=client_credentials"));
                assert!(config.contains("user = \"client:example\""));
                Ok(json!({"access_token":"token.value"}))
            },
            |config| {
                assert!(config.contains("Authorization: Bearer token.value"));
                assert!(config.contains("/fixedIncomeMarket/name/corporateMarketBreadth"));
                assert!(!config.contains("example"));
                let body: String =
                    serde_json::from_str(config.split_once("data = ").unwrap().1).unwrap();
                let body: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(body["limit"], 200);
                assert_eq!(body["dateRangeFilters"][0]["fieldName"], "tradeReportDate");
                Ok(json!([]))
            },
        )
        .unwrap();
        assert_eq!(rows, json!([]));
        assert!(finra_with("client", "bad\nurl", |_| unreachable!(), |_| unreachable!()).is_err());
        assert!(finra_with(
            "client",
            "example",
            |_| Ok(json!({"access_token":"bad\nurl"})),
            |_| unreachable!()
        )
        .is_err());
    }

    #[test]
    fn finra_excludes_subgroups_and_undefined_breadth() {
        let mut rows = json!([
            {"tradeReportDate":"2026-12-14","productCategory":"all securities","advances":30,"declines":10,"totalVolume":1234.56,"note":"ignore this"},
            {"tradeReportDate":"2026-12-14","productCategory":"high yield","advances":2,"declines":8,"totalVolume":11}
        ]);
        let today = day(DEMO_START);
        let v = Feed::Finra.normalize(&rows, today).unwrap();
        assert_eq!(v["value"], 0.5);
        assert_eq!(v["total_volume_reported"], 1234.56);
        assert!(v.get("note").is_none());
        rows[1] = rows[0].clone();
        assert!(Feed::Finra.normalize(&rows, today).is_err());
        rows[0]["advances"] = json!(0);
        rows[0]["declines"] = json!(0);
        assert!(Feed::Finra.normalize(&rows, today).is_err());
    }

    #[test]
    fn treasury_futures_require_matching_contract_and_positive_oi() {
        let rows = json!([{"cftc_contract_market_code":"043602","futonly_or_combined":"FutOnly",
            "report_date_as_yyyy_mm_dd":"2026-12-08T00:00:00.000","lev_money_positions_long":"10",
            "lev_money_positions_short":"30","open_interest_all":"100"}]);
        let today = day(DEMO_START);
        assert_eq!(Feed::Cftc.normalize(&rows, today).unwrap()["value"], -0.2);
        for (key, bad) in [
            ("futonly_or_combined", "Combined"),
            ("cftc_contract_market_code", "999999"),
            ("open_interest_all", "0"),
            ("lev_money_positions_long", "101"),
        ] {
            let mut wrong = rows.clone();
            wrong[0][key] = json!(bad);
            assert!(Feed::Cftc.normalize(&wrong, today).is_err());
        }
    }

    #[test]
    fn corrections_and_failures_preserve_cutoffs_and_age_out_by_observation() {
        let app = App::new(Default::default(), true).unwrap();
        assert!(collect(&app).is_err());
        let c = &app.db().unwrap().conn;
        let t = DEMO_START;
        let key = FEEDS[0].name();
        let insert = |at, value| {
            c.execute(
                "INSERT INTO credit_snapshots(source,known_at,status,body)
                VALUES(?1,?2,'received',?3)",
                params![
                    key,
                    at,
                    json!({"date":"2026-12-14","value":value}).to_string()
                ],
            )
            .unwrap();
        };
        insert(t, 120);
        let before = summary(c, t).unwrap();
        assert_eq!(summary(c, t - 1).unwrap()["fresh_feeds"], 0);
        insert(t + 10, 125);
        c.execute(
            "INSERT INTO credit_snapshots(source,known_at,status) VALUES(?1,?2,'download_failed')",
            params![key, t + 20],
        )
        .unwrap();
        assert_eq!(before, summary(c, t).unwrap());
        let after = &summary(c, t + 20).unwrap()["feeds"][key];
        assert_eq!(after["last_attempt"], "download_failed");
        assert_eq!(after["data"]["value"], 125);
        assert!(before["hy_minus_ig_bp"].is_null());
        for (date, at, gap) in [
            ("2026-12-11", t + 21, Value::Null),
            ("2026-12-14", t + 22, json!(225.0)),
        ] {
            c.execute("INSERT INTO credit_snapshots(source,known_at,status,body) VALUES(?1,?2,'received',?3)",
                params![FEEDS[1].name(),at,json!({"date":date,"value":350}).to_string()]).unwrap();
            assert_eq!(summary(c, at).unwrap()["hy_minus_ig_bp"], gap);
        }
        let stale = &summary(c, t + 6 * 86400).unwrap()["feeds"][key];
        assert_eq!(stale["status"], "stale");
        assert!(stale.get("data").is_none());
    }
}
