//! Explicit allowlist. Never source a shell script, mutate the process environment
//! or walk up from the working directory looking for credentials.
use crate::engine::R;
use std::{
    collections::BTreeMap,
    env, fs,
    io::{ErrorKind, Read, Write},
    path::Path,
    process::Command,
    sync::OnceLock,
};

const TEMPLATE: &str = include_str!("../../.env.example");
const LIMIT: u64 = 64 * 1024;
pub const PAPER: [&str; 2] = ["DG_ALPACA_PAPER_KEY", "DG_ALPACA_PAPER_SECRET"];
pub const DATA: [&str; 2] = ["DG_ALPACA_DATA_KEY", "DG_ALPACA_DATA_SECRET"];
pub const SEC: &str = "DG_SEC_USER_AGENT";
pub const FINRA: [&str; 2] = ["DG_FINRA_CLIENT_ID", "DG_FINRA_CLIENT_SECRET"];
pub const CREDIT: &str = "DG_CREDIT_COLLECTION";
pub const FRED: &str = "DG_FRED_API_KEY";
pub const COURT: &str = "DG_COURTLISTENER_TOKEN";
pub const MASSIVE: &str = "DG_MASSIVE_API_KEY";
pub const TRADIER: &str = "DG_TRADIER_TOKEN";
pub const WANDB: &str = "WANDB_API_KEY";
pub const AZURE_SERVER: &str = "DG_AZURE_SQL_SERVER";
pub const AZURE_DATABASE: &str = "DG_AZURE_SQL_DATABASE";
pub const AZURE_USER: &str = "DG_AZURE_SQL_USER";
pub const AZURE_PASSWORD: &str = "DG_AZURE_SQL_PASSWORD";
pub const AZURE_INSTANCE: &str = "DG_AZURE_SQL_INSTANCE";
pub const AZURE_ENABLED: &str = "DG_AZURE_SQL_ENABLED";
pub const AZURE_CONN: [&str; 4] = [AZURE_SERVER, AZURE_DATABASE, AZURE_USER, AZURE_PASSWORD];
const KEYS: &[&[&str]] = &[
    &[PAPER[0]],
    &[PAPER[1]],
    &[DATA[0]],
    &[DATA[1]],
    &["DG_PAPER_ORDERS"],
    &["DG_PAPER_AUTOMATION"],
    &["DG_ORT_LIBRARY"],
    &["DG_MODELS_DIR"],
    &[SEC, "SEC_USER_AGENT"],
    &[CREDIT],
    &[FINRA[0]],
    &[FINRA[1]],
    &[FRED, "FRED_API_KEY"],
    &[COURT, "COURTLISTENER_API_TOKEN", "COURTLISTENER_TOKEN"],
    &[
        MASSIVE,
        "DG_POLYGON_API_KEY",
        "MASSIVE_API_KEY",
        "POLYGON_API_KEY",
    ],
    &[TRADIER, "TRADIER_ACCESS_TOKEN"],
    &[WANDB],
    &["WANDB_PROJECT"],
    &["WANDB_ENTITY"],
    &[AZURE_SERVER],
    &[AZURE_DATABASE],
    &[AZURE_USER],
    &[AZURE_PASSWORD],
    &[AZURE_INSTANCE],
    &[AZURE_ENABLED],
];
type Values = BTreeMap<&'static str, String>;
static CONFIG: OnceLock<Values> = OnceLock::new();

pub fn get(key: &str) -> Option<&'static str> {
    CONFIG.get()?.get(key).map(String::as_str)
}
pub fn pair(data: bool) -> Option<(&'static str, &'static str)> {
    let [id, secret] = if data && get(DATA[0]).is_some() {
        DATA
    } else {
        PAPER
    };
    Some((get(id)?, get(secret)?))
}
pub fn strip_env(cmd: &mut Command) {
    for &name in KEYS.iter().flat_map(|names| names.iter()) {
        cmd.env_remove(name);
    }
}
pub fn azure_ready() -> bool {
    AZURE_CONN.iter().all(|k| get(k).is_some())
}
pub fn azure_enabled() -> bool {
    azure_ready() && get(AZURE_ENABLED) == Some("1")
}
pub fn status() -> serde_json::Value {
    serde_json::json!({
        "alpaca_data": pair(true).is_some(),
        "sec": get(SEC).is_some(),
        "fred": get(FRED).is_some(),
        "courtlistener": get(COURT).is_some(),
        "massive": get(MASSIVE).is_some(),
        "tradier": get(TRADIER).is_some(),
        "wandb": get(WANDB).is_some(),
        "azure_sql": azure_ready(),
        "azure_enabled": get(AZURE_ENABLED) == Some("1")
    })
}

fn parse_value(s: &str) -> Option<&str> {
    let s = s.trim_start();
    if let Some(quote @ ('\'' | '"')) = s.chars().next() {
        let (literal, tail) = s[1..].split_once(quote)?;
        if !tail.trim().is_empty() && !tail.trim_start().starts_with('#') {
            return None;
        }
        return Some(literal);
    }
    let end = s
        .match_indices('#')
        .find(|(i, _)| *i == 0 || s[..*i].ends_with(char::is_whitespace))
        .map_or(s.len(), |(i, _)| i);
    Some(s[..end].trim_end())
}

fn parse(text: &str) -> R<Values> {
    let mut values = Values::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let invalid = || {
            format!(
                "Invalid .env entry on line {}. Check NAME=value and quotes.",
                i + 1
            )
        };
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let (name, raw) = line.split_once('=').ok_or_else(invalid)?;
        let name = name.trim_end();
        let Some(names) = KEYS.iter().find(|keys| keys.contains(&name)) else {
            if name.starts_with("DG_") {
                return Err(format!("Unknown DeepGreen setting on line {}", i + 1));
            }
            continue;
        };
        let value = parse_value(raw).ok_or_else(invalid)?;
        if value.chars().any(char::is_control) {
            return Err(invalid());
        }
        if values.insert(names[0], value.to_owned()).is_some() {
            return Err(format!(
                "Duplicate setting on line {} ({})",
                i + 1,
                names[0]
            ));
        }
    }
    Ok(values)
}

fn resolve(mut file: Values, process: Values) -> R<Values> {
    // A partially exported pair must never complete itself from a different account.
    for keys in [&PAPER[..], &DATA[..], &FINRA[..], &AZURE_CONN[..]] {
        if keys.iter().any(|k| process.contains_key(k)) {
            for k in keys {
                file.remove(k);
            }
        }
    }
    file.extend(process);
    file.retain(|_, v| !v.is_empty());
    for [key, secret] in [PAPER, DATA, FINRA] {
        if file.contains_key(key) != file.contains_key(secret) {
            return Err(format!(
                "Provide both {key} and {secret} from one source, or leave both empty."
            ));
        }
    }
    let azure_set = AZURE_CONN.iter().filter(|k| file.contains_key(*k)).count();
    if azure_set != 0 && azure_set != AZURE_CONN.len() {
        return Err(
            "Provide DG_AZURE_SQL_SERVER, DG_AZURE_SQL_DATABASE, DG_AZURE_SQL_USER, and DG_AZURE_SQL_PASSWORD from one source, or leave all empty."
                .into(),
        );
    }
    if let Some(server) = file.get(AZURE_SERVER) {
        if server.len() > 253
            || !server
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            || !server.contains('.')
        {
            return Err("DG_AZURE_SQL_SERVER must be a valid hostname".into());
        }
    }
    for name in [AZURE_DATABASE, AZURE_USER, AZURE_INSTANCE] {
        if let Some(v) = file.get(name) {
            if v.len() > 128 || !v.bytes().all(|b| b.is_ascii_graphic() || b == b' ') {
                return Err(format!("{name} contains invalid characters or length"));
            }
        }
    }
    for name in ["DG_PAPER_ORDERS", "DG_PAPER_AUTOMATION", AZURE_ENABLED, CREDIT] {
        if file
            .get(name)
            .is_some_and(|v| !matches!(v.as_str(), "0" | "1"))
        {
            return Err(format!("{name} must be 0 or 1"));
        }
    }
    if file.get(SEC).is_some_and(|s| {
        s.len() > 120 || !s.contains('@') || !s.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
    }) {
        return Err("DG_SEC_USER_AGENT must include a contact email on a single ASCII line".into());
    }
    Ok(file)
}

fn read(path: &Path, required: bool) -> R<Values> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if !required && e.kind() == ErrorKind::NotFound => return Ok(Values::new()),
        Err(e) => return Err(format!("Cannot open {} ({})", path.display(), e.kind())),
    };
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err("Expected a regular .env file up to 64 KiB".into());
    }
    let mut text = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| "Cannot read .env as UTF-8")?;
    if text.len() as u64 > LIMIT {
        return Err(".env exceeds 64 KiB".into());
    }
    parse(&text)
}
fn create(path: &Path) -> R<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = fs::create_dir_all(parent);
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(path)
        .and_then(|mut f| f.write_all(TEMPLATE.as_bytes()))
        .map_err(|e| format!("Cannot create {} ({})", path.display(), e.kind()))
}

fn default_env_path(exe: &Path) -> std::path::PathBuf {
    #[cfg(target_os = "macos")]
    if let (Some(macos), Some(contents)) = (exe.parent(), exe.parent().and_then(|p| p.parent())) {
        if macos.file_name().and_then(|s| s.to_str()) == Some("MacOS")
            && contents.file_name().and_then(|s| s.to_str()) == Some("Contents")
        {
            if let Some(bundle) = contents.parent() {
                if bundle.extension().and_then(|s| s.to_str()) == Some("app") {
                    if let Some(parent) = bundle.parent() {
                        let beside = parent.join(".env");
                        if beside.is_file() {
                            return beside;
                        }
                    }
                    if let Some(home) = env::var_os("HOME")
                        .map(std::path::PathBuf::from)
                        .filter(|p| p.is_absolute())
                    {
                        return home.join("Library/Application Support/DeepGreen/.env");
                    }
                }
            }
        }
    }
    exe.with_file_name(".env")
}

// Consume only leading environment flags, so filenames and research terms
// further down the command can never be reinterpreted as config selectors.
pub fn configure(args: &mut Vec<String>) -> R<bool> {
    let exe = env::current_exe().map_err(|_| "Cannot locate DeepGreen")?;
    let mut path = default_env_path(&exe);
    let mut explicit = false;
    let mut disabled = false;
    match args.first().map(String::as_str) {
        Some("--env-file") => {
            if args.len() < 2 || args[1].starts_with("--") || args[1].is_empty() {
                return Err("--env-file requires a path".into());
            }
            path = (&args[1]).into();
            args.drain(..2);
            explicit = true;
        }
        Some("--no-env") => {
            args.remove(0);
            disabled = true;
        }
        _ => {}
    }
    if args.first().is_some_and(|a| a == "--init-env") {
        if disabled || args.len() != 1 {
            return Err("Use [--env-file PATH] --init-env alone".into());
        }
        create(&path)?;
        println!(
            "Created {}. Edit locally, then run --check-env.",
            path.display()
        );
        return Ok(true);
    }
    let file = if disabled {
        Values::new()
    } else {
        read(&path, explicit)?
    };
    let mut process = Values::new();
    for names in KEYS {
        for name in *names {
            if let Some(value) = env::var_os(name) {
                process.insert(
                    names[0],
                    value
                        .into_string()
                        .map_err(|_| format!("Invalid Unicode in {}", names[0]))?,
                );
                break;
            }
        }
    }
    CONFIG
        .set(resolve(file, process)?)
        .map_err(|_| "Environment already loaded")?;
    if args.first().is_some_and(|a| a == "--check-env") {
        if args.len() != 1 {
            return Err("Use --check-env alone".into());
        }
        if disabled {
            println!("File loading disabled");
        } else {
            println!(
                "{} ({})",
                path.display(),
                if path.exists() { "loaded" } else { "absent" }
            );
        }
        println!("Local check only. Credentials have not been tested with providers.");
        for (source, set) in [
            ("Alpaca Paper", pair(false).is_some()),
            ("Alpaca market data", pair(true).is_some()),
            ("SEC user agent override", get(SEC).is_some()),
            ("FRED", get(FRED).is_some()),
            ("FINRA", get(FINRA[0]).is_some()),
            ("CourtListener", get(COURT).is_some()),
            ("Massive / Polygon", get(MASSIVE).is_some()),
            ("Tradier", get(TRADIER).is_some()),
            ("Weights & Biases API key", get(WANDB).is_some()),
            ("Azure SQL telemetry", azure_ready()),
            ("ONNX library override", get("DG_ORT_LIBRARY").is_some()),
        ] {
            println!("{source}  {}", if set { "set" } else { "unset" });
        }
        println!("Credit collection switch  {}", get(CREDIT).unwrap_or("0"));
        println!(
            "Paper orders switch  {}  |  Automation switch  {}  |  Azure SQL switch  {}",
            get("DG_PAPER_ORDERS").unwrap_or("0"),
            get("DG_PAPER_AUTOMATION").unwrap_or("0"),
            get(AZURE_ENABLED).unwrap_or("0")
        );
        return Ok(true);
    }
    Ok(false)
}

pub fn contains_secret(text: &str) -> bool {
    [
        PAPER[0],
        PAPER[1],
        DATA[0],
        DATA[1],
        FRED,
        FINRA[0],
        FINRA[1],
        COURT,
        MASSIVE,
        TRADIER,
        WANDB,
        AZURE_PASSWORD,
    ]
    .into_iter()
    .filter_map(get)
    .any(|s| !s.is_empty() && text.contains(s))
}

pub fn redact_secrets(text: &str) -> String {
    let mut out = text.to_string();
    for key in [
        PAPER[0],
        PAPER[1],
        DATA[0],
        DATA[1],
        FRED,
        FINRA[0],
        FINRA[1],
        COURT,
        MASSIVE,
        TRADIER,
        WANDB,
        AZURE_PASSWORD,
    ] {
        if let Some(secret) = get(key).filter(|s| !s.is_empty()) {
            if out.contains(secret) {
                out = out.replace(secret, "[REDACTED]");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn template_is_complete_and_defaults_to_read_only() {
        let vars = parse(TEMPLATE).unwrap();
        assert_eq!(vars.len(), KEYS.len());
        let mut defaults = resolve(vars, Values::new()).unwrap();
        assert!(!defaults.contains_key(WANDB));
        assert_eq!(defaults.remove("WANDB_PROJECT").unwrap(), "DeepGreen");
        assert_eq!(defaults.remove("WANDB_ENTITY").unwrap(), "taltmann0818-wake-forest-university");
        assert_eq!(defaults.len(), 4);
        assert!(defaults.values().all(|v| v == "0"));
    }
    #[test]
    fn dotenv_is_literal_and_cross_platform() {
        let vars = parse(concat!(
            "\u{feff}# UTF-8\r\nexport DG_FRED_API_KEY = 'a=$HOME#x' # ok\r\n",
            "DG_SEC_USER_AGENT=\"A B name@example.org\"\r\n",
            "DG_ORT_LIBRARY=C:\\Program Files\\ort\\onnxruntime.dll # lib\r\n",
            "POLYGON_API_KEY=xyz#abc\nHOME=/tmp\nDYLD_INSERT_LIBRARIES=ignore\n"
        ))
        .unwrap();
        assert_eq!(vars.len(), 4);
        assert_eq!(vars[FRED], "a=$HOME#x");
        assert_eq!(vars[SEC], "A B name@example.org");
        assert_eq!(
            vars["DG_ORT_LIBRARY"],
            r"C:\Program Files\ort\onnxruntime.dll"
        );
        assert_eq!(vars[MASSIVE], "xyz#abc");
    }
    #[test]
    fn shell_overrides_file_without_mixing_accounts() {
        let file=parse("DG_ALPACA_PAPER_KEY=key\nDG_ALPACA_PAPER_SECRET=pass\nDG_PAPER_ORDERS=1\nDG_PAPER_AUTOMATION=1\nFRED_API_KEY=file").unwrap();
        let partial = parse("DG_ALPACA_PAPER_KEY=shell").unwrap();
        assert!(resolve(file.clone(), partial).is_err());
        let shell=parse("DG_ALPACA_PAPER_KEY=shell\nDG_ALPACA_PAPER_SECRET=other\nDG_PAPER_ORDERS=0\nDG_PAPER_AUTOMATION=0\nDG_FRED_API_KEY=").unwrap();
        let r = resolve(file, shell).unwrap();
        assert_eq!(r[PAPER[1]], "other");
        assert_eq!(r["DG_PAPER_ORDERS"], "0");
        assert_eq!(r["DG_PAPER_AUTOMATION"], "0");
        assert!(!r.contains_key(FRED));
    }
    #[test]
    fn invalid_data_is_never_echoed() {
        for value in [
            "DG_FINRA_CLIENT_ID=private",
            "DG_FINRA_CLIENT_SECRET=private",
            "DG_CREDIT_COLLECTION=private",
            "DG_FRED_API_KEY='private",
            "DG_TRADIER_TOKEN=\"private\" tail",
            "DG_X=private",
            "DG_PAPER_ORDERS=private",
            "DG_ALPACA_DATA_KEY=private",
            "POLYGON_API_KEY=abc\nDG_MASSIVE_API_KEY=private",
            "DG_SEC_USER_AGENT=private",
            "DG_COURTLISTENER_TOKEN=private\0",
            "DG_AZURE_SQL_ENABLED=private",
            "DG_AZURE_SQL_PASSWORD=private",
            "DG_AZURE_SQL_SERVER=host\nDG_AZURE_SQL_DATABASE=db\nDG_AZURE_SQL_USER=u\nDG_AZURE_SQL_PASSWORD=private",
        ] {
            let e = parse(value)
                .and_then(|f| resolve(f, Values::new()))
                .unwrap_err();
            assert!(!e.contains("private"));
        }
    }
    #[test]
    fn no_known_credentials_pass_to_children() {
        let mut child = Command::new("dummy");
        strip_env(&mut child);
        for key in KEYS.iter().flat_map(|keys| keys.iter()) {
            assert!(child.get_envs().any(|(k, val)| k == *key && val.is_none()));
        }
    }
}
