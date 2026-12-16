//! Opt-in, single-request JSON downloads. No broker writes, pagination,
//! background jobs, URL overrides, imports or scheduled order generation.
use crate::{
    alpaca::{Api, Paper},
    engine::{symbol, R},
    environment as env, ops,
};
use chrono::NaiveDate;
use serde_json::Value;
use std::{fs::OpenOptions, io::Write, path::Path, process::Stdio};

pub const USAGE: &str = "DeepGreen --fetch stock SYMBOL OUTPUT.json
DeepGreen --fetch option OCC_SYMBOL indicative|opra OUTPUT.json
DeepGreen --fetch submissions|facts CIK OUTPUT.json
DeepGreen --fetch fred SERIES OUTPUT.json
DeepGreen --fetch courtlistener|dockets QUERY OUTPUT.json
DeepGreen --fetch massive SYMBOL OUTPUT.json
DeepGreen --fetch massive-filings CIK|SYMBOL OUTPUT.json
DeepGreen --fetch tradier SYMBOL YYYY-MM-DD OUTPUT.json";

pub(crate) fn encode(s: &str) -> String {
    let mut text = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            text.push(char::from(b));
        } else {
            text.push_str(&format!("%{b:02X}"));
        }
    }
    text
}

// All text that can become a curl config line is either fixed, URL-encoded,
// validated as an identifier, or escaped below. Never print this config.
fn request(args: &[String], lookup: impl Fn(&str) -> Option<&'static str>) -> R<String> {
    let token = |k: &str| -> R<&str> {
        let s = lookup(k).ok_or_else(|| format!("Set {k} for this source"))?;
        if s.is_empty()
            || s.len() > 1024
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
        {
            return Err(format!("Check {k} format"));
        }
        Ok(s)
    };
    let mut config = String::from("header = \"Accept: application/json\"\n");
    let url = match args {
        [src, cik]
            if matches!(src.as_str(), "submissions" | "facts")
                && (1..=10).contains(&cik.len())
                && cik.bytes().all(|b| b.is_ascii_digit()) =>
        {
            let contact = lookup(env::SEC).ok_or("Set DG_SEC_USER_AGENT for SEC downloads")?;
            if !contact.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
                return Err("Invalid SEC contact".into());
            }
            let contact = contact.replace('\\', "\\\\").replace('"', "\\\"");
            config.push_str(&format!("user-agent = \"DeepGreen/0.2 {contact}\"\n"));
            let path = if src == "facts" {
                "api/xbrl/companyfacts"
            } else {
                "submissions"
            };
            format!("https://data.sec.gov/{path}/CIK{cik:0>10}.json")
        }
        [src, series]
            if src == "fred"
                && (1..=80).contains(&series.len())
                && series
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)) =>
        {
            let key = encode(token(env::FRED)?);
            format!("https://api.stlouisfed.org/fred/series/observations?series_id={series}&file_type=json&sort_order=desc&limit=100&api_key={key}")
        }
        [src, q]
            if matches!(src.as_str(), "courtlistener" | "dockets")
                && !q.trim().is_empty()
                && q.len() <= 500 =>
        {
            let kind = if src == "dockets" { "d" } else { "r" };
            config.push_str(&format!(
                "header = \"Authorization: Token {}\"\n",
                token(env::COURT)?
            ));
            format!(
                "https://www.courtlistener.com/api/rest/v4/search/?type={kind}&q={}",
                encode(q)
            )
        }
        [src, id] if src == "massive-filings" => {
            let query = if (1..=10).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) {
                format!("cik={id:0>10}")
            } else if valid_symbol(id) {
                format!("ticker={id}")
            } else {
                return Err("Provide a CIK or valid ticker".into());
            };
            config.push_str(&format!(
                "header = \"Authorization: Bearer {}\"\n",
                token(env::MASSIVE)?
            ));
            format!("https://api.massive.com/stocks/filings/vX/index?{query}&limit=1000&sort=filing_date.desc")
        }
        [src, ticker] if src == "massive" && valid_symbol(ticker) => {
            config.push_str(&format!(
                "header = \"Authorization: Bearer {}\"\n",
                token(env::MASSIVE)?
            ));
            format!("https://api.massive.com/v3/reference/tickers/{ticker}")
        }
        [src, ticker, date]
            if src == "tradier"
                && valid_symbol(ticker)
                && date.len() == 10
                && NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .is_ok_and(|d| d.to_string() == *date) =>
        {
            config.push_str(&format!(
                "header = \"Authorization: Bearer {}\"\n",
                token(env::TRADIER)?
            ));
            format!("https://api.tradier.com/v1/markets/options/chains?symbol={ticker}&expiration={date}&greeks=false")
        }
        _ => return Err(USAGE.into()),
    };
    config.push_str(&format!("url = \"{url}\"\n"));
    Ok(config)
}

pub(crate) fn download(config: &str) -> R<Value> {
    download_json(config, false)
}

pub(super) fn download_rows(config: &str) -> R<Value> {
    download_json(config, true)
}

fn download_json(config: &str, rows: bool) -> R<Value> {
    let mut cmd = ops::system_curl()?;
    // FRED requires the API key in its query. Pipe the entire request,
    // including headers and URL, through stdin rather than process arguments.
    let mut p = cmd
        .args([
            "--disable",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--noproxy",
            "*",
            "--connect-timeout",
            "5",
            "--max-time",
            "40",
            "--max-filesize",
            "64000000",
            "--write-out",
            "%{http_code}",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Cannot start system curl")?;
    if p.stdin
        .take()
        .ok_or("Missing curl pipe")?
        .write_all(config.as_bytes())
        .is_err()
    {
        let _ = p.kill();
        let _ = p.wait();
        return Err("Could not pass data request to curl".into());
    }
    let out = p
        .wait_with_output()
        .map_err(|_| "Could not read data response")?;
    if !out.status.success() || out.stdout.len() < 3 {
        return Err("Download failed. Check connectivity, limits and curl.".into());
    }
    response(&out.stdout, rows)
}
fn response(bytes: &[u8], rows: bool) -> R<Value> {
    let (body, status) = bytes.split_at(bytes.len().saturating_sub(3));
    if status != b"200" {
        if status.len() == 3 && status.iter().all(u8::is_ascii_digit) {
            return Err(format!(
                "HTTP {}. Check credentials, permissions and query.",
                String::from_utf8_lossy(status)
            ));
        }
        return Err("Missing HTTP status".into());
    }
    let v: Value = serde_json::from_slice(body).map_err(|_| "Expected a JSON response")?;
    if rows {
        return v
            .is_array()
            .then_some(v)
            .ok_or_else(|| "Expected a JSON array".into());
    }
    if !v.is_object()
        || !v["error"].is_null()
        || !v["errors"].is_null()
        || matches!(
            v["status"].as_str(),
            Some("ERROR" | "NOT_AUTHORIZED" | "NOT_ENTITLED")
        )
    {
        return Err("Provider reported an error. Check credentials and data access.".into());
    }
    Ok(v)
}
fn valid_symbol(s: &str) -> bool {
    symbol(s) && s.starts_with(|c: char| c.is_ascii_uppercase()) && !s.contains("..")
}
pub(super) fn query(args: &[String]) -> R<Value> {
    match args {
        [src, ticker] if src == "stock" && valid_symbol(ticker) => Paper.send(
            &format!("/v2/stocks/quotes/latest?symbols={ticker}&feed=iex"),
            None,
        ),
        [src, occ, feed]
            if src == "option"
                && (16..=21).contains(&occ.len())
                && occ
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && matches!(feed.as_str(), "indicative" | "opra") =>
        {
            Paper.send(
                &format!("/v1beta1/options/quotes/latest?symbols={occ}&feed={feed}"),
                None,
            )
        }
        _ => download(&request(args, env::get)?),
    }
}
pub fn fetch(args: &[String]) -> R<()> {
    let (out, args) = args.split_last().ok_or(USAGE)?;
    let path = Path::new(out);
    if path.extension().is_none_or(|s| s != "json") {
        return Err(USAGE.into());
    }
    if path.exists() {
        return Err("Choose a new output file".into());
    }
    let v = query(args)?;
    let data = serde_json::to_string_pretty(&v).map_err(|_| "Could not encode data")?;
    if env::contains_secret(&data) {
        return Err("Provider returned credentials. Download discarded.".into());
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Cannot create output. Choose a new writable JSON path.")?;
    file.write_all(data.as_bytes())
        .map_err(|_| "Could not finish writing download")?;
    println!(
        "Saved {} bytes of research JSON. No signals or orders created.",
        data.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|v| v.to_string()).collect()
    }
    #[test]
    fn fixed_source_routes_and_authentication() {
        for (input, key, host, pattern) in [
            (
                &["fred", "DGS3MO"][..],
                env::FRED,
                "api.stlouisfed.org",
                "api_key=mock-key",
            ),
            (
                &["courtlistener", "A & B"],
                env::COURT,
                "www.courtlistener.com",
                "type=r&q=A%20%26%20B",
            ),
            (
                &["dockets", "x"],
                env::COURT,
                "www.courtlistener.com",
                "Authorization: Token mock-key",
            ),
            (
                &["massive", "ABC"],
                env::MASSIVE,
                "api.massive.com",
                "Authorization: Bearer mock-key",
            ),
            (
                &["tradier", "ABC", "2027-01-22"],
                env::TRADIER,
                "api.tradier.com",
                "expiration=2027-01-22",
            ),
            (
                &["facts", "123"],
                env::SEC,
                "data.sec.gov",
                "companyfacts/CIK0000000123.json",
            ),
            (
                &["submissions", "123"],
                env::SEC,
                "data.sec.gov",
                "submissions/CIK0000000123.json",
            ),
        ] {
            let params = args(input);
            let req = request(&params, |k| (k == key).then_some("mock-key")).unwrap();
            assert!(req.contains(&format!("https://{host}/")) && req.contains(pattern));
            assert_eq!(req.matches("url =").count(), 1);
            assert!(request(&params, |_| None).is_err());
        }
    }
    #[test]
    fn rejects_injection_dispatch_and_provider_errors() {
        for s in [
            &["fred", "A&api_key="][..],
            &["massive", ".."],
            &["tradier", "ABC", "2027-02-30"],
            &["other", "https://example.org"],
        ] {
            assert!(request(&args(s), |_| Some("mock-key")).is_err());
        }
        let evil = "bad\"\nurl = \"https://other";
        assert!(request(&args(&["massive", "ABC"]), |_| Some(evil)).is_err());
        let req = request(&args(&["dockets", evil]), |_| Some("mock-key")).unwrap();
        assert_eq!(req.matches("url =").count(), 1);
        assert!(req.contains("%0A"));
        for bad in [
            r#"{"error":"confidential"}200"#,
            "confidential403",
            "redirect302",
            "garbage200",
            "",
        ] {
            assert!(!response(bad.as_bytes(), false)
                .unwrap_err()
                .contains("confidential"));
        }
        assert!(response(br#"{"results":[]}200"#, false).is_ok());
    }
}
