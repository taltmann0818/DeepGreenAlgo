//! A read-only view of broker reconciliation and scheduler liveness. No market
//! fetches, credentials or order submission are needed by the separate watcher.
use crate::{
    alpaca,
    calendar::{et_date, SessionCalendar},
    engine::{Book, R},
    now,
    store::{err, get, put, Settings},
};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path, time::Duration};

const STALE_AFTER: i64 = 90;
const EXPIRY_WARNING_DAYS: i64 = 14;

// Only these fixed messages may leave the app for the system notification
// center. Never forward broker payloads, account numbers, symbols or errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    WorkspaceUnavailable,
    SchedulerStale,
    SyncOff,
    SyncStale,
    SyncError,
    ClockSkew,
    Restricted,
    Unresolved,
    PartialFill,
    ExitWorking,
    ExitDue,
    ExitMissed,
    Expiring,
    Unmanaged,
    RiskPause,
    SignalsFailed,
    FeedFailed,
    DeliveryFailed,
    Fill,
    Canceled,
    Rejected,
    Expired,
    Recovered,
}
impl Notice {
    pub fn message(self) -> &'static str {
        match self {
            Self::WorkspaceUnavailable => "Cannot read the paper workspace. Check DeepGreen and Alpaca.",
            Self::SchedulerStale => "No recent scheduler heartbeat. Check the app and open orders in Alpaca.",
            Self::SyncOff => "Paper sync is off or credentials are missing. Check Settings.",
            Self::SyncStale => "Paper sync is over 90 seconds old or missing. Verify positions in Alpaca.",
            Self::SyncError => "The last broker check or order failed. Review Alpaca Paper before retrying.",
            Self::ClockSkew => "Broker and workstation clocks disagree. Check the system time.",
            Self::Restricted => "The paper account is restricted. Review its status at Alpaca.",
            Self::Unresolved => "Order acknowledgement is missing. Check the original client ID in Alpaca.",
            Self::PartialFill => "A paper order filled partially. Check the remaining order and position at Alpaca.",
            Self::ExitWorking => "A closing order is still working. Verify its status at Alpaca.",
            Self::ExitDue => "The three-session exit is due. Check for a closing fill in Alpaca.",
            Self::ExitMissed => "The target exit session ended with an open position. Check Alpaca now.",
            Self::Expiring => "A held option expires in 14 days or less. Review it directly in Alpaca.",
            Self::Unmanaged => "The position or its quantity cannot be linked to a complete local entry. Review manually.",
            Self::RiskPause => "A paper loss or drawdown limit is blocking new entries.",
            Self::SignalsFailed => "Signal generation failed. Review Activity before using earlier decisions.",
            Self::FeedFailed => "Market data failed for one or more symbols. Review the Signals screen.",
            Self::DeliveryFailed => "Desktop notification delivery failed. Review notification permissions.",
            Self::Fill => "Alpaca reported a new paper fill. Review quantity and price in the paper ledger.",
            Self::Canceled => "A paper order was canceled. Confirm any remaining position at Alpaca.",
            Self::Rejected => "Alpaca rejected a paper order. Review the order and open positions.",
            Self::Expired => "A paper order expired. Check for an unclosed position at Alpaca.",
            Self::Recovered => "The paper workspace and scheduler heartbeat are available again.",
        }
    }
}

/// One journal entry per broker event, or per change into an unhealthy state.
/// A NULL identity permits the same condition to recur after recovery.
pub fn record(c: &Connection, at: i64, kind: Notice, identity: Option<&str>) -> R<()> {
    c.execute(
        "INSERT OR IGNORE INTO paper_alerts(at,kind,message,identity) VALUES(?1,?2,?3,?4)",
        params![
            at,
            serde_json::to_string(&kind).map_err(err)?,
            kind.message(),
            identity
        ],
    )
    .map_err(err)?;
    Ok(())
}

pub fn history(c: &Connection, latest: bool) -> R<Vec<Value>> {
    let sql = "SELECT json_object('at',at,'kind',json(kind),'message',message,'delivery',delivery)
        FROM paper_alerts ORDER BY id DESC";
    crate::store::load(
        c,
        &format!("{sql}{}", if latest { " LIMIT 12" } else { "" }),
    )
}

fn expiry(symbol: &str) -> Option<NaiveDate> {
    // OCC compact symbol ends in YYMMDD, right, and eight strike digits.
    if !symbol.is_ascii() || symbol.len() <= 15 {
        return None;
    }
    let terms = &symbol[symbol.len() - 15..];
    if !matches!(terms.as_bytes()[6], b'C' | b'P')
        || !terms[7..].bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    NaiveDate::parse_from_str(&format!("20{}", &terms[..6]), "%Y%m%d").ok()
}

#[derive(Debug, Serialize)]
pub struct Health {
    pub healthy: bool,
    pub checked_at: i64,
    pub scheduler_at: Option<i64>,
    pub synced_at: Option<i64>,
    pub scheduled_orders_armed: bool,
    pub issues: BTreeSet<Notice>,
    pub messages: Vec<&'static str>,
}

fn held_risks(c: &Connection, s: &Value, t: i64, issues: &mut BTreeSet<Notice>) -> R<()> {
    let orders = s["orders"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let positions = s["positions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut sale = false;
    for o in orders {
        let state = o["status"].as_str().unwrap_or_default();
        if state == "partially_filled" {
            issues.insert(Notice::PartialFill);
        }
        if o["side"] == "sell" && !alpaca::terminal(state) {
            issues.insert(Notice::ExitWorking);
            sale = true;
        }
    }
    if positions.len() > 1 {
        issues.insert(Notice::Unmanaged);
    }
    for p in positions {
        if p["asset_class"] == "us_option" {
            match p["symbol"].as_str().and_then(expiry) {
                Some(exp) if (exp - et_date(t)).num_days() <= EXPIRY_WARNING_DAYS => {
                    issues.insert(Notice::Expiring);
                }
                None => {
                    issues.insert(Notice::Unmanaged);
                }
                _ => {}
            }
        }
        let Some(entry) = alpaca::linked_entry(c, s, p)? else {
            if !sale {
                issues.insert(Notice::Unmanaged);
            }
            continue;
        };
        // For notification only. Actual scheduled orders use Alpaca's calendar
        // and open clock, including the next eligible session after an outage.
        let cal = SessionCalendar::default();
        if let Some(target) = cal.target_exit(entry, 3) {
            if cal
                .session(target.exit_date)
                .is_some_and(|session| t >= session.close_utc)
            {
                issues.insert(Notice::ExitMissed);
            } else if t >= target.target_utc && !sale {
                issues.insert(Notice::ExitDue);
            }
        }
    }
    Ok(())
}

pub fn assess(c: &Connection, t: i64) -> R<Health> {
    let cfg: Settings = get(c, "config", Settings::initial())?;
    cfg.risk.validate()?;
    let s = get(c, "paper", Value::Null)?;
    let runtime = get(c, "paper_runtime", Value::Null)?;
    let scheduler_at = get(c, "last_scan", None::<i64>)?;
    let synced_at = s["synced"].as_i64();
    let mut issues = BTreeSet::new();
    let stale =
        |at: Option<i64>| at.is_none_or(|v| !(0..=STALE_AFTER).contains(&t.saturating_sub(v)));
    if stale(scheduler_at) {
        issues.insert(Notice::SchedulerStale);
    }
    if !cfg.alpaca || runtime["sync"] == false {
        issues.insert(Notice::SyncOff);
    } else if stale(synced_at) {
        issues.insert(Notice::SyncStale);
    }
    if !get(c, "paper_error", String::new())?.is_empty() {
        issues.insert(Notice::SyncError);
    }
    if let Some(synced) = synced_at {
        let clock = s["clock"]["timestamp"]
            .as_str()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok());
        if clock.is_none_or(|v| v.timestamp().abs_diff(synced) > 30) {
            issues.insert(Notice::ClockSkew);
        }
        if s["account"]["status"] != "ACTIVE"
            || s["account"]["trading_blocked"] != false
            || s["account"]["account_blocked"] != false
        {
            issues.insert(Notice::Restricted);
        }
        held_risks(c, &s, t, &mut issues)?;
    }
    let unknown: bool = c
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM intents i WHERE terminal=0 AND at<=?1
         AND NOT EXISTS(SELECT 1 FROM orders o WHERE json_extract(o.v,'$.client_order_id')=i.cid))",
            [t - STALE_AFTER],
            |r| r.get(0),
        )
        .map_err(err)?;
    if unknown || s["unresolved"].as_array().is_some_and(|v| !v.is_empty()) {
        issues.insert(Notice::Unresolved);
    }
    let mut book: Book = get(c, "book", Book::default())?;
    book.halted = false; // a deliberate pause is not an outage
    if cfg.risk.block(&book, t) == Some("Risk pause") {
        issues.insert(Notice::RiskPause);
    }
    if get(c, "paper_signal_error", false)? {
        issues.insert(Notice::SignalsFailed);
    }
    if get(c, "paper_feed_error", false)? {
        issues.insert(Notice::FeedFailed);
    }
    if get(c, "paper_delivery_error", false)? {
        issues.insert(Notice::DeliveryFailed);
    }
    Ok(Health {
        healthy: issues.is_empty(),
        checked_at: t,
        scheduler_at,
        synced_at,
        scheduled_orders_armed: !stale(scheduler_at)
            && cfg.scheduled_long_orders
            && runtime["armed"] == true,
        messages: issues.iter().map(|n| n.message()).collect(),
        issues,
    })
}

fn read_workspace<T>(root: &Path, read: impl FnOnce(&Connection) -> R<T>) -> R<T> {
    let mut c = Connection::open_with_flags(
        root.join("deepgreen.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|_| "Paper workspace is missing or unavailable")?;
    c.busy_timeout(Duration::from_secs(2)).map_err(err)?;
    let tx = c.transaction().map_err(err)?;
    let state = read(&tx)?;
    tx.commit().map_err(err)?;
    Ok(state)
}

pub fn inspect(root: &Path, t: i64) -> R<Health> {
    read_workspace(root, |c| assess(c, t))
}

/// A watcher never writes to the workspace. It can notice the primary process
/// stopping even when the in-app notification worker cannot run.
pub fn cli(args: &[String]) -> R<bool> {
    // Health and historical reports never need credentials, including when
    // a launcher prepends an environment-file option.
    let args = match args {
        [flag, rest @ ..] if flag == "--no-env" => rest,
        [flag, file, rest @ ..]
            if flag == "--env-file" && !file.starts_with("--") && !file.is_empty() =>
        {
            rest
        }
        _ => args,
    };
    let watch = match args.first().map(String::as_str) {
        Some("--watch-paper") => true,
        Some("--paper-health" | "--screen-report" | "--baselines-report") => false,
        _ => return Ok(false),
    };
    let root = match &args[1..] {
        [] => crate::default_root()?,
        [flag, path] if flag == "--data" && !path.is_empty() && !path.starts_with("--") => {
            path.into()
        }
        _ => return Err(
            "Use --paper-health, --screen-report, --baselines-report or --watch-paper followed by optional --data PATH"
                .into(),
        ),
    };
    if args[0] == "--screen-report" {
        let report = read_workspace(&root, crate::screen::report)?;
        println!("{}", serde_json::to_string_pretty(&report).map_err(err)?);
        return Ok(true);
    }
    if args[0] == "--baselines-report" {
        let report = read_workspace(&root, |c| crate::baselines::evaluate_workspace(c, now()))?;
        println!("{}", serde_json::to_string_pretty(&report).map_err(err)?);
        return Ok(true);
    }
    if !watch {
        let state = match inspect(&root, now()) {
            Ok(s) => s,
            Err(e) => {
                println!(
                    "{}",
                    json!({"healthy":false,"issues":[Notice::WorkspaceUnavailable]})
                );
                return Err(e);
            }
        };
        println!("{}", serde_json::to_string_pretty(&state).map_err(err)?);
        return if state.healthy {
            Ok(true)
        } else {
            Err("Paper health needs attention".into())
        };
    }
    println!("Watching the local paper scheduler. Press Ctrl+C to stop.");
    let mut previous = None;
    loop {
        let issue = match inspect(&root, now()) {
            Err(_) => Some(Notice::WorkspaceUnavailable),
            Ok(s) if s.issues.contains(&Notice::SchedulerStale) => Some(Notice::SchedulerStale),
            Ok(_) => None,
        };
        if issue != previous {
            let notice = issue.unwrap_or(Notice::Recovered);
            println!("{}", notice.message());
            match crate::notifications::send(notice) {
                Ok(()) => previous = issue,
                Err(e) => eprintln!("DeepGreen: {e}"),
            }
        }
        std::thread::sleep(Duration::from_secs(15));
    }
}

pub fn update(c: &Connection, t: i64, started: i64) -> R<()> {
    let mut next = assess(c, t)?.issues;
    // Let the first reconciliation complete before reporting a stale baseline.
    if t - started < STALE_AFTER {
        next.remove(&Notice::SyncStale);
        next.remove(&Notice::SchedulerStale);
    }
    let previous: BTreeSet<Notice> = get(c, "paper_issues", BTreeSet::new())?;
    if next != previous {
        for &issue in next.difference(&previous) {
            if !matches!(issue, Notice::SchedulerStale | Notice::DeliveryFailed) {
                record(c, t, issue, None)?;
            }
        }
        put(c, "paper_issues", &next)?;
    }
    Ok(())
}

pub fn active(c: &Connection) -> R<Vec<&'static str>> {
    let issues: BTreeSet<Notice> = get(c, "paper_issues", BTreeSet::new())?;
    Ok(issues.into_iter().map(Notice::message).collect())
}
