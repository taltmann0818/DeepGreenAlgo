//! Offline skill catalog and explicit, one-shot Markdown experiment intake.
use crate::{environment, mcp, ops, App, R};
use serde_json::{json, Value};
use std::{fs, io::Read, path::Path};

const DOCS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/wandb_skills.rs"));
const LIMIT: usize = 64 * 1024;
const PAGE: usize = 2400;
pub const SKILLS: [&str; 3] = ["wandb-autoresearch", "wandb-primary", "wandb-eval-tables"];

pub fn check_bundle() -> R<()> {
    guidance().map(|_| ())
}

pub fn read_skill(args: &Value) -> R<Value> {
    let Some(id) = args.get("document") else {
        let ids: Vec<_> = DOCS.iter().map(|(id, _)| *id).collect();
        return Ok(json!({"documents":ids}));
    };
    let (_, doc) = DOCS
        .iter()
        .find(|(name, _)| id.as_str() == Some(*name))
        .ok_or("Choose an embedded W&B document from the catalog")?;
    let start = match args.get("offset") {
        None => 0,
        Some(v) => v
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
            .ok_or("Invalid offset")?,
    };
    let mut chars = doc.chars().skip(start);
    let content: String = chars.by_ref().take(PAGE).collect();
    if content.is_empty() {
        return Err("Offset outside document".into());
    }
    let next = chars.next().map(|_| start + PAGE);
    Ok(json!({"document":id,"content":content,"next_offset":next}))
}

// Use real sections even on Ollama models without function calling. Never put a
// 70 KB guide into the inference window, nor delegate tools to an imported file.
fn guidance() -> R<String> {
    let mut out = String::new();
    for (skill, heading) in [
        (SKILLS[0], "## Flow"),
        (SKILLS[0], "## Compute safety"),
        (SKILLS[1], "## Analyzing a project"),
        (SKILLS[2], "## Safety"),
    ] {
        let id = format!("{skill}/SKILL.md");
        let section = DOCS
            .iter()
            .find(|(name, _)| *name == id)
            .and_then(|(_, text)| text.split_once(heading))
            .and_then(|(_, rest)| rest.split("\n## ").next())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("Missing bundled guidance for {skill}"))?;
        out.push_str(&format!("\n{skill} {heading}\n{}\n", section.trim()));
    }
    Ok(out)
}

pub fn load(path: &Path) -> R<String> {
    if !path
        .extension()
        .and_then(|v| v.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("md"))
    {
        return Err("Choose a Markdown (.md) file".into());
    }
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= LIMIT as u64) {
        return Err("Choose a regular Markdown file up to 64 KiB".into());
    }
    let mut text = String::new();
    fs::File::open(path)
        .map_err(|_| "Cannot open proposal")?
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| "Save the proposal as UTF-8 text")?;
    validate(&text)?;
    Ok(text)
}

pub fn validate(text: &str) -> R<()> {
    if text.len() > LIMIT
        || text.trim_start_matches('\u{feff}').trim().is_empty()
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("Use nonempty Markdown text up to 64 KiB".into());
    }
    if environment::contains_secret(text) {
        return Err("Remove credentials from the research file".into());
    }
    Ok(())
}

fn chunks(mut text: &str) -> Vec<&str> {
    let mut pieces = vec![];
    while text.len() > 5600 {
        let mut end = 5600;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if let Some(n) = text[..end].rfind('\n').filter(|n| *n >= 4500) {
            end = n + 1;
        }
        pieces.push(&text[..end]);
        text = &text[end..];
    }
    pieces.push(text);
    pieces
}

fn baseline(app: &App) -> Value {
    let source = if app.demo { "sample" } else { "workspace" };
    let args = json!({"source":source, "config":{"random_controls":20, "bootstrap_iters":20}});
    // run_backtest verifies chronology on the very same immutable dataset.
    match mcp::call_tool(app, "run_backtest", &args) {
        Ok(r) if r["chronology"]["passed"] == true => json!({
            "source":source, "status":"Chronology passed", "decisions":r["resolved_decisions"],
            "quarantined":r["quarantined_events"], "capped_fills":r["capped_ledger"]["trade_count"],
            "uncapped_fills":r["uncapped_ledger"]["trade_count"]
        }),
        Ok(_) => json!({"source":source, "status":"Chronology failed. Block evaluation."}),
        Err(_) => json!({"source":source, "status":"Replay unavailable. Check data in Backtest."}),
    }
}

pub fn prepare(app: &App, text: &str, mut summarize: impl FnMut(&str) -> R<String>) -> R<Value> {
    validate(text)?;
    app.agent_step("Running a read-only replay and checking chronology");
    let replay = baseline(app);
    let parts = chunks(text);
    let mut notes = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if parts.len() == 1 {
            notes.push(part.to_string());
        } else {
            app.agent_step(&format!(
                "Reading proposal · section {} of {}",
                i + 1,
                parts.len()
            ));
            let summary = summarize(part)?;
            if summary.trim().is_empty() || environment::contains_secret(&summary) {
                return Err("Invalid proposal summary".into());
            }
            notes.push(summary.chars().take(320).collect());
        }
    }
    Ok(json!({
        "proposal_sha256":ops::digest(text.as_bytes()), "sections":notes,
        "preflight_only":replay, "skill_excerpts":guidance()?
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_guides_are_bounded_and_cannot_resolve_files() {
        let catalog = read_skill(&json!({})).unwrap();
        assert_eq!(
            catalog["documents"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|k| k.as_str().unwrap().ends_with("/SKILL.md"))
                .count(),
            5
        );
        assert!(read_skill(&json!({"document":"../.env"})).is_err());
        let page = read_skill(&json!({"document":"wandb-primary/SKILL.md"})).unwrap();
        assert_eq!(page["next_offset"], PAGE);
        assert!(page["content"].as_str().unwrap().contains("wandb-primary"));
        assert!(
            read_skill(&json!({"document":"wandb-autoresearch/references/understand.md"})).is_ok()
        );
        let excerpts = guidance().unwrap();
        for name in SKILLS {
            assert!(excerpts.contains(name));
        }
        assert!(excerpts.len() < 5000);
    }

    #[test]
    fn proposal_is_bounded_and_every_section_reaches_local_review() {
        assert!(load(Path::new(".env")).is_err());
        for bad in [" ", "abc\0", &"x".repeat(LIMIT + 1)] {
            assert!(validate(bad).is_err());
        }
        let app = App::new(Default::default(), true).unwrap();
        let text = format!("# Public study\n{}END", "⛄".repeat(12000));
        let mut seen = String::new();
        let ctx = prepare(&app, &text, |s| {
            seen.push_str(s);
            Ok("test summary".into())
        })
        .unwrap();
        assert_eq!(seen, text);
        assert_eq!(ctx["preflight_only"]["source"], "sample");
        assert_eq!(ctx["preflight_only"]["status"], "Chronology passed");
        assert!(!ctx.to_string().contains('⛄'));
        assert!(app.db().unwrap().list_backtest_runs(1).unwrap().is_empty());
    }
}
