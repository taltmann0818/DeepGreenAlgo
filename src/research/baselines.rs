//! February milestone baselines: deterministic point-in-time extractors for
//! Section 4A (Litigation & obscure SEC disclosures), Section 4B (Small-cap earnings
//! underreaction / seasonal SUE), and Section 4C (Financial statement footnotes).
//!
//! All extractors are strictly causal (`usable_at <= decision_at`), never auto-verify
//! observations (`verified` remains false until human review), and never touch
//! Alpaca Paper tables.

use crate::{
    calendar::et_date,
    engine::{parse_date, R},
    kronos::OhlcvBar,
    ops::digest,
};
use chrono::{DateTime, Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SecDocumentPart {
    pub doc_type: String,
    pub filename: String,
    pub description: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriorDisclosure {
    pub key: String,
    pub usable_at: i64,
    pub text: String,
    #[serde(default)]
    pub exposure_max_usd: Option<f64>,
    #[serde(default)]
    pub comparator_hash: Option<String>,
}

/// Parse an EDGAR `<SEC-DOCUMENT>` submission (or plain HTML/text filing) into
/// normalized text parts while preserving table rows, currency, scale, negation,
/// percentages, and date ranges. Skips binary, encoded, and XBRL taxonomy payloads.
pub fn parse_sec_submission(raw: &[u8]) -> Vec<SecDocumentPart> {
    let lossy = String::from_utf8_lossy(raw);
    if !lossy.contains("<DOCUMENT>") {
        let cleaned = clean_sec_markup(&lossy);
        return if cleaned.is_empty() {
            Vec::new()
        } else {
            vec![SecDocumentPart {
                doc_type: "FILING".into(),
                filename: String::new(),
                description: String::new(),
                text: cleaned,
            }]
        };
    }

    let mut parts = Vec::new();
    for block in lossy.split("<DOCUMENT>").skip(1) {
        let doc_type = tag_line_value(block, "<TYPE>").unwrap_or_default();
        let upper_type = doc_type.to_ascii_uppercase();
        if upper_type.starts_with("EX-101")
            || matches!(
                upper_type.as_str(),
                "GRAPHIC"
                    | "ZIP"
                    | "EXCEL"
                    | "PDF"
                    | "BINARY"
                    | "XML"
                    | "JSON"
                    | "JS"
                    | "CSS"
                    | "XSD"
            )
        {
            continue;
        }
        let filename = tag_line_value(block, "<FILENAME>").unwrap_or_default();
        let low_file = filename.to_ascii_lowercase();
        if low_file.ends_with(".xml")
            || low_file.ends_with(".xsd")
            || low_file.ends_with(".json")
            || low_file.ends_with(".js")
            || low_file.ends_with(".css")
            || low_file.ends_with(".zip")
            || low_file.ends_with(".pdf")
            || low_file.ends_with(".xlsx")
            || low_file.ends_with(".gif")
            || low_file.ends_with(".jpg")
            || low_file.ends_with(".png")
        {
            continue;
        }
        let description = tag_line_value(block, "<DESCRIPTION>").unwrap_or_default();
        let Some((_, after_text)) = block.split_once("<TEXT>") else {
            continue;
        };
        let body = after_text
            .split_once("</TEXT>")
            .map_or(after_text, |(inner, _)| inner);
        if body.trim_start().starts_with("begin 644 ") {
            continue;
        }
        let text = clean_sec_markup(body);
        if !text.is_empty() {
            parts.push(SecDocumentPart {
                doc_type,
                filename,
                description,
                text,
            });
        }
    }
    parts
}

fn tag_line_value(block: &str, tag: &str) -> Option<String> {
    let (_, after) = block.split_once(tag)?;
    let line = after.lines().next()?.trim();
    let val = line.split('<').next().unwrap_or(line).trim();
    (!val.is_empty()).then(|| val.to_string())
}

fn decode_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#36;", "$")
        .replace("&#37;", "%")
        .replace("&#44;", ",")
        .replace("&rsquo;", "'")
        .replace("&#8217;", "'")
        .replace("&ldquo;", "\"")
        .replace("&rdquo;", "\"")
        .replace("&#8220;", "\"")
        .replace("&#8221;", "\"")
        .replace("&mdash;", "-")
        .replace("&ndash;", "-")
        .replace("&#8212;", "-")
        .replace("&#8211;", "-")
}

fn is_recurring_header_footer(line: &str) -> bool {
    let low = line.trim().to_ascii_lowercase();
    if low.is_empty() {
        return true;
    }
    if low == "table of contents" || low == "index" {
        return true;
    }
    if low.starts_with("page ") && low.len() <= 20 && low.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    if low.len() <= 4 && low.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    false
}

/// Strip HTML/XBRL markup into normalized lines while preserving table pipe
/// separators, currency, scale words, percentages, negation, and date ranges.
pub fn clean_sec_markup(raw: &str) -> String {
    let mut with_breaks = String::with_capacity(raw.len().min(512_000));
    let mut in_tag = false;
    let mut tag_buf = String::new();
    let mut skip_block = false;

    for ch in raw.chars() {
        if !in_tag {
            if ch == '<' {
                in_tag = true;
                tag_buf.clear();
            } else if !skip_block {
                with_breaks.push(ch);
            }
            continue;
        }
        // Only valid markup tags begin immediately with `[a-zA-Z/?!]`; otherwise keep literal '<'.
        if tag_buf.is_empty() && !(ch.is_ascii_alphabetic() || matches!(ch, '/' | '?' | '!')) {
            in_tag = false;
            if !skip_block {
                with_breaks.push('<');
                with_breaks.push(ch);
            }
            continue;
        }
        if ch == '>' {
            in_tag = false;
            let trimmed_tag = tag_buf.trim();
            let self_closing = trimmed_tag.ends_with('/');
            let low = trimmed_tag.trim_end_matches('/').trim().to_ascii_lowercase();
            let tag_name = low.split_whitespace().next().unwrap_or("");
            if tag_name == "script" || tag_name == "style" || tag_name == "ix:header" {
                if !self_closing {
                    skip_block = true;
                }
            } else if tag_name == "/script" || tag_name == "/style" || tag_name == "/ix:header" {
                skip_block = false;
            } else if !skip_block {
                if matches!(
                    tag_name,
                    "/p" | "p"
                        | "/div"
                        | "div"
                        | "/tr"
                        | "tr"
                        | "br"
                        | "br/"
                        | "/li"
                        | "li"
                        | "/h1"
                        | "/h2"
                        | "/h3"
                        | "/h4"
                        | "/h5"
                        | "/h6"
                        | "/table"
                ) {
                    with_breaks.push('\n');
                } else if matches!(tag_name, "/td" | "/th") {
                    with_breaks.push_str(" | ");
                }
            }
        } else if tag_buf.len() >= 512 {
            // Unclosed `<` in plain prose: flush literal content so remainder isn't lost.
            in_tag = false;
            if !skip_block {
                with_breaks.push('<');
                with_breaks.push_str(&tag_buf);
                with_breaks.push(ch);
            }
            tag_buf.clear();
        } else {
            tag_buf.push(ch);
        }
    }
    if in_tag && !skip_block {
        with_breaks.push('<');
        with_breaks.push_str(&tag_buf);
    }

    let decoded = decode_entities(&with_breaks);
    let mut lines = Vec::new();
    for raw_line in decoded.lines() {
        let collapsed: String = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        let trimmed = collapsed.trim().trim_matches('|').trim();
        if is_recurring_header_footer(trimmed) {
            continue;
        }
        lines.push(trimmed.to_string());
    }
    lines.join("\n")
}

/// Tokenize normalized text preserving negation, numbers, percentages, and currency markers.
pub fn tokenize_meaningful(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in s.split_whitespace() {
        let clean = raw
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '$' && c != '%' && c != '.' && c != '-')
            .to_ascii_lowercase();
        if !clean.is_empty() {
            out.push(clean);
        }
    }
    out
}

/// Symmetric multiset token-difference fraction in `[0.0, 1.0]`.
pub fn changed_token_fraction(prior: &str, current: &str) -> f64 {
    let a = tokenize_meaningful(prior);
    let b = tokenize_meaningful(current);
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let mut counts_a: BTreeMap<&str, usize> = BTreeMap::new();
    let mut counts_b: BTreeMap<&str, usize> = BTreeMap::new();
    for t in &a {
        *counts_a.entry(t.as_str()).or_default() += 1;
    }
    for t in &b {
        *counts_b.entry(t.as_str()).or_default() += 1;
    }
    let keys: BTreeSet<&str> = counts_a.keys().chain(counts_b.keys()).copied().collect();
    let diff: usize = keys
        .into_iter()
        .map(|k| {
            let ca = counts_a.get(k).copied().unwrap_or(0);
            let cb = counts_b.get(k).copied().unwrap_or(0);
            ca.abs_diff(cb)
        })
        .sum();
    (diff as f64 / (a.len() + b.len()).max(1) as f64).clamp(0.0, 1.0)
}

/// Extract dollar-denominated numbers respecting scale multipliers
/// (`thousand`, `million`/`m`, `billion`/`b`), including trailing periods (`$11M.`)
/// and table-cell separated currency (`$ | 11.0 million`).
pub fn extract_dollar_amounts_usd(text: &str) -> Vec<f64> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut amounts = Vec::new();
    let mut idx = 0usize;
    while idx < tokens.len() {
        let t = tokens[idx].trim_matches(|c: char| ",;:()[]\"'.".contains(c));
        let (after_dollar, num_idx) = if let Some(rest) = t
            .strip_prefix("US$")
            .or_else(|| t.strip_prefix("USD"))
            .or_else(|| t.strip_prefix('$'))
        {
            if rest.is_empty() {
                let next_i = if tokens.get(idx + 1) == Some(&"|") {
                    idx + 2
                } else {
                    idx + 1
                };
                let Some(next_tok) = tokens.get(next_i) else {
                    idx += 1;
                    continue;
                };
                let trimmed = next_tok.trim_matches(|c: char| ",;:()[]\"'.".contains(c));
                if !trimmed.starts_with(|c: char| c.is_ascii_digit()) {
                    idx += 1;
                    continue;
                }
                (trimmed, next_i)
            } else {
                (rest, idx)
            }
        } else {
            idx += 1;
            continue;
        };

        let mut num_part = after_dollar.trim_start_matches('$').trim_end_matches('.');
        let mut inline_mult = 1.0_f64;
        if let Some(s) = num_part.strip_suffix('B').or_else(|| num_part.strip_suffix('b')) {
            num_part = s;
            inline_mult = 1_000_000_000.0;
        } else if let Some(s) = num_part.strip_suffix('M').or_else(|| num_part.strip_suffix('m')) {
            num_part = s;
            inline_mult = 1_000_000.0;
        } else if let Some(s) = num_part.strip_suffix('K').or_else(|| num_part.strip_suffix('k')) {
            num_part = s;
            inline_mult = 1_000.0;
        }
        let cleaned = num_part.replace(',', "");
        let Ok(val) = cleaned.parse::<f64>() else {
            idx += 1;
            continue;
        };
        if !val.is_finite() || val < 0.0 {
            idx += 1;
            continue;
        }
        let mut mult = inline_mult;
        let mut consumed = num_idx;
        if mult == 1.0 {
            if let Some(next) = tokens.get(num_idx + 1) {
                let nlow = next
                    .trim_matches(|c: char| ",.;:()[]\"'".contains(c))
                    .to_ascii_lowercase();
                if nlow.starts_with("billion") {
                    mult = 1_000_000_000.0;
                    consumed = num_idx + 1;
                } else if nlow.starts_with("million") {
                    mult = 1_000_000.0;
                    consumed = num_idx + 1;
                } else if nlow.starts_with("thousand") {
                    mult = 1_000.0;
                    consumed = num_idx + 1;
                }
            }
        }
        let scaled = val * mult;
        if scaled.is_finite() {
            amounts.push(scaled);
        }
        idx = consumed + 1;
    }
    amounts
}

fn contains_any(haystack_low: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack_low.contains(n))
}

fn contains_word(haystack_low: &str, needle_low: &str) -> bool {
    if needle_low.is_empty() {
        return false;
    }
    let bytes = haystack_low.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = haystack_low[start..].find(needle_low) {
        let abs = start + pos;
        let end = abs + needle_low.len();
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn max_sentence_amounts_for_keywords(text: &str, keywords: &[&str]) -> Vec<f64> {
    let mut out = Vec::new();
    for sentence in text.split(['.', ';', '\n']) {
        let low = sentence.to_ascii_lowercase();
        if contains_any(&low, keywords) {
            out.extend(extract_dollar_amounts_usd(sentence));
        }
    }
    out
}

/* ========================================================================== */
/* Section 4A: Litigation & Obscure SEC Disclosure Baseline                   */
/* ========================================================================== */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LitigationBaselineInput {
    pub issuer_id: String,
    pub ticker: String,
    pub cik: String,
    pub issuer_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub subsidiaries: Vec<String>,
    pub form: String,
    #[serde(default)]
    pub items: Vec<String>,
    pub document_key: String,
    pub document_hash: String,
    pub usable_at: i64,
    pub raw_text: String,
    #[serde(default)]
    pub prior_texts: Vec<PriorDisclosure>,
    #[serde(default)]
    pub prior_exposure_max_usd: Option<f64>,
    #[serde(default)]
    pub cash_usd: Option<f64>,
    #[serde(default)]
    pub mkt_cap_usd: Option<f64>,
    #[serde(default)]
    pub first_tradable_gap: Option<f64>,
    #[serde(default)]
    pub concurrent_earnings: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LitigationBaseline {
    pub qualifies_scope: bool,
    pub matched_items: Vec<String>,
    pub debt_covenant_terms: Vec<String>,
    pub issuer_role: Option<String>,
    pub entity_resolved: bool,
    pub quarantined_reason: Option<String>,
    pub posture: String,
    pub operative: bool,
    pub beneficiary: String,
    pub affected_claims: Option<String>,
    pub damages_specified: bool,
    pub complaint_demand_only: bool,
    pub exposure_min_usd: Option<f64>,
    pub exposure_max_usd: Option<f64>,
    pub currency: String,
    pub incremental_exposure_usd: Option<f64>,
    pub insurance_or_recovery_usd: Option<f64>,
    pub pending_appeal: bool,
    pub unresolved_coverage: bool,
    pub exposure_to_mkt_cap: Option<f64>,
    pub exposure_to_cash: Option<f64>,
    pub novelty_score: f64,
    pub repeated_risk_factor: bool,
    pub comparator_hash: String,
    pub volatility_only: bool,
    pub abstained: bool,
    pub signal: Option<f64>,
    pub control_first_gap: Option<f64>,
    pub concurrent_earnings: bool,
    pub matched_span: Option<String>,
    #[serde(default, skip_serializing)]
    pub full_span: String,
}

fn extract_litigation_span(form: &str, items: &[String], parts: &[SecDocumentPart]) -> (bool, Vec<String>, String) {
    let base_form = form.trim_end_matches("/A").to_ascii_uppercase();
    let target_8k_items = ["1.01", "1.02", "2.04", "4.02", "8.01"];
    let mut matched_items: Vec<String> = items
        .iter()
        .filter(|it| target_8k_items.contains(&it.trim()))
        .map(|s| s.trim().to_string())
        .collect();

    let mut excerpts = Vec::new();
    for part in parts {
        let up_type = part.doc_type.to_ascii_uppercase();
        let is_exhibit = up_type.starts_with("EX-");
        let lines: Vec<&str> = part.text.lines().collect();
        let mut keep = vec![false; lines.len()];

        if base_form == "8-K" || base_form == "FILING" {
            for (idx, line) in lines.iter().enumerate() {
                let low = line.to_ascii_lowercase();
                for &item in &target_8k_items {
                    if low.contains(&format!("item {item}")) && !matched_items.contains(&item.to_string()) {
                        matched_items.push(item.to_string());
                    }
                }
                if low.contains("item 1.01")
                    || low.contains("item 1.02")
                    || low.contains("item 2.04")
                    || low.contains("item 4.02")
                    || low.contains("item 8.01")
                    || low.contains("covenant waiver")
                    || low.contains("cross-default")
                    || low.contains("indemnification cap")
                    || low.contains("funding obligation")
                    || low.contains("litigation")
                    || low.contains("legal proceedings")
                    || low.contains("settlement")
                    || low.contains("judgment")
                    || low.contains("injunction")
                {
                    let end = (idx + 24).min(lines.len());
                    for flag in &mut keep[idx..end] {
                        *flag = true;
                    }
                }
            }
        }
        if (base_form == "10-Q" || base_form == "10-K") && !is_exhibit {
            for (idx, line) in lines.iter().enumerate() {
                let low = line.to_ascii_lowercase();
                if low.contains("...") || low.contains(". . .") {
                    continue;
                }
                let prev_low = idx
                    .checked_sub(1)
                    .and_then(|p| lines.get(p))
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let is_10q_item1 = base_form == "10-Q"
                    && (((low.contains("part ii") || prev_low.contains("part ii"))
                        && contains_word(&low, "item 1"))
                        || low == "item 1. legal proceedings"
                        || low.starts_with("item 1. legal"));
                let is_10k_item3 = base_form == "10-K"
                    && (low.starts_with("item 3.") || low.contains("item 3. legal proceedings"));
                if is_10q_item1 || is_10k_item3 || low.contains("legal proceedings") {
                    let tag = if base_form == "10-Q" {
                        "Part II Item 1"
                    } else {
                        "Item 3"
                    };
                    if !matched_items.contains(&tag.to_string()) {
                        matched_items.push(tag.to_string());
                    }
                    let end = (idx + 35).min(lines.len());
                    for flag in &mut keep[idx..end] {
                        *flag = true;
                    }
                }
            }
        }
        let part_lines: Vec<&str> = lines
            .into_iter()
            .enumerate()
            .filter_map(|(i, l)| keep[i].then_some(l))
            .collect();
        if !part_lines.is_empty() {
            excerpts.push(part_lines.join("\n"));
        }
    }

    let debt_keywords = [
        "covenant waiver",
        "waiver",
        "cross-default",
        "indemnification cap",
        "remedies",
        "funding obligation",
        "event of default",
        "acceleration",
    ];
    let combined_all = parts
        .iter()
        .map(|p| p.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let combined_low = combined_all.to_ascii_lowercase();
    let has_debt_or_lit = contains_any(&combined_low, &debt_keywords)
        || contains_any(
            &combined_low,
            &[
                "litigation",
                "legal proceedings",
                "lawsuit",
                "complaint",
                "injunction",
                "judgment",
                "settlement",
            ],
        );
    let scope = !matched_items.is_empty()
        || ((base_form == "8-K" || base_form == "FILING") && has_debt_or_lit);
    let span = if !excerpts.is_empty() {
        excerpts.join("\n")
    } else if scope {
        combined_all.chars().take(4000).collect()
    } else {
        String::new()
    };
    (scope, matched_items, span)
}

fn resolve_party_and_role(
    span_low: &str,
    input: &LitigationBaselineInput,
) -> (bool, Option<String>, Option<String>) {
    let mut identifiers: Vec<String> = Vec::new();
    let ticker_low = input.ticker.trim().to_ascii_lowercase();
    if !ticker_low.is_empty() {
        identifiers.push(ticker_low);
    }
    if !input.issuer_name.trim().is_empty() {
        identifiers.push(input.issuer_name.trim().to_ascii_lowercase());
    }
    let cik_padded = format!("{:0>10}", input.cik.trim()).to_ascii_lowercase();
    let cik_trimmed = input.cik.trim().trim_start_matches('0').to_ascii_lowercase();
    let aliases: Vec<String> = input
        .aliases
        .iter()
        .map(|a| a.trim().to_ascii_lowercase())
        .filter(|a| !a.is_empty())
        .collect();
    let subs: Vec<String> = input
        .subsidiaries
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let sub_match = subs.iter().any(|s| contains_word(span_low, s));
    let cik_match = (!cik_padded.is_empty()
        && cik_padded != "0000000000"
        && contains_word(span_low, &cik_padded))
        || (!cik_trimmed.is_empty()
            && (contains_word(span_low, &format!("cik {cik_trimmed}"))
                || contains_word(span_low, &format!("cik: {cik_trimmed}"))
                || contains_word(span_low, &format!("cik #{cik_trimmed}"))));
    let issuer_match = cik_match
        || identifiers
            .iter()
            .chain(aliases.iter())
            .any(|id| contains_word(span_low, id));

    let ambiguous_shell = contains_any(
        span_low,
        &[
            "unnamed shell",
            "unidentified entity",
            "ambiguous affiliate",
            "unrelated third party",
        ],
    );
    if ambiguous_shell || (!issuer_match && !sub_match) {
        return (
            false,
            None,
            Some("Quarantined: missing corporate identifier or reviewed alias/subsidiary link".into()),
        );
    }

    let is_plaintiff = contains_any(
        span_low,
        &["as plaintiff", "brought suit", "filed suit against", "claims brought by"],
    );
    let is_defendant = contains_any(
        span_low,
        &[
            "named as a defendant",
            "as defendant",
            "complaint against",
            "filed against",
            "injunction against",
            "claims against",
        ],
    ) || (contains_any(span_low, &["judgment against", "verdict against"]) && !is_plaintiff);

    let role = if span_low.contains("guarantor") {
        "guarantor"
    } else if sub_match && !issuer_match {
        "subsidiary"
    } else if is_defendant {
        "defendant"
    } else if is_plaintiff {
        "plaintiff"
    } else {
        "issuer"
    };
    (true, Some(role.to_string()), None)
}

/// Evaluate a filing or disclosure under Section 4A rules without lookahead.
pub fn evaluate_litigation_baseline(input: &LitigationBaselineInput) -> LitigationBaseline {
    let parts = parse_sec_submission(input.raw_text.as_bytes());
    let (qualifies_scope, matched_items, span) =
        extract_litigation_span(&input.form, &input.items, &parts);

    let span_low = span.to_ascii_lowercase();
    let debt_terms_all = [
        "covenant waiver",
        "cross-default",
        "indemnification cap",
        "remedies",
        "funding obligation",
        "event of default",
        "forbearance",
        "acceleration",
    ];
    let debt_covenant_terms: Vec<String> = debt_terms_all
        .iter()
        .filter(|t| span_low.contains(**t))
        .map(|s| (*s).to_string())
        .collect();

    if !qualifies_scope || span.trim().is_empty() {
        return LitigationBaseline {
            qualifies_scope: false,
            matched_items,
            debt_covenant_terms,
            issuer_role: None,
            entity_resolved: false,
            quarantined_reason: None,
            posture: "none".into(),
            operative: false,
            beneficiary: "unclear".into(),
            affected_claims: None,
            damages_specified: false,
            complaint_demand_only: false,
            exposure_min_usd: None,
            exposure_max_usd: None,
            currency: "USD".into(),
            incremental_exposure_usd: None,
            insurance_or_recovery_usd: None,
            pending_appeal: false,
            unresolved_coverage: false,
            exposure_to_mkt_cap: None,
            exposure_to_cash: None,
            novelty_score: 0.0,
            repeated_risk_factor: false,
            comparator_hash: digest(span.as_bytes()),
            volatility_only: false,
            abstained: true,
            signal: None,
            control_first_gap: input.first_tradable_gap,
            concurrent_earnings: input.concurrent_earnings,
            matched_span: None,
            full_span: String::new(),
        };
    }

    let (entity_resolved, issuer_role, quarantined_reason) =
        resolve_party_and_role(&span_low, input);

    let pending_appeal = contains_any(
        &span_low,
        &["pending appeal", "filed a notice of appeal", "on appeal", "appellate stay"],
    );
    let stay_order = contains_any(
        &span_low,
        &[
            "stay of proceedings",
            "stay of litigation",
            "motion to stay",
            "granted a stay",
            "stayed pending",
            "appellate stay",
        ],
    ) && span_low.contains("court");
    let posture = if stay_order {
        "stay"
    } else if pending_appeal || contains_word(&span_low, "appealing") {
        "appeal"
    } else if contains_word(&span_low, "settlement") || contains_word(&span_low, "settled") {
        "settlement"
    } else if contains_word(&span_low, "judgment")
        || contains_word(&span_low, "verdict")
        || contains_word(&span_low, "awarded")
    {
        "judgment"
    } else if contains_word(&span_low, "injunction") || span_low.contains("restraining order") {
        "injunction"
    } else if contains_any(
        &span_low,
        &[
            "partial ruling",
            "summary judgment",
            "court order",
            "entered an order",
            "issued an order",
            "ordered to pay",
            "preliminary order",
            "final order",
        ],
    ) {
        "partial_ruling"
    } else if contains_word(&span_low, "motion") {
        "motion"
    } else if !debt_covenant_terms.is_empty() {
        "debt_amendment"
    } else {
        "allegation"
    };

    let complaint_demand_only = contains_any(
        &span_low,
        &[
            "complaint seeks",
            "plaintiff seeks",
            "demands damages",
            "demand in the complaint",
            "alleges damages",
        ],
    ) && !contains_any(
        &span_low,
        &[
            "entered judgment",
            "awarded",
            "settlement agreement",
            "ordered to pay",
            "preliminary injunction",
            "permanent injunction",
        ],
    );

    let operative = matches!(
        posture,
        "settlement" | "judgment" | "injunction" | "partial_ruling" | "debt_amendment"
    ) && !complaint_demand_only
        && !span_low.contains("not yet operative")
        && !span_low.contains("proposed only");

    let unresolved_coverage = contains_any(
        &span_low,
        &[
            "unresolved coverage",
            "coverage dispute",
            "reservation of rights",
            "insurer disputes",
            "coverage remains uncertain",
        ],
    );

    let insurance_amounts = max_sentence_amounts_for_keywords(
        &span,
        &["insurance", "indemnit", "reimburse", "recovery", "recoveries"],
    );
    let insurance_or_recovery_usd = insurance_amounts.into_iter().reduce(f64::max);

    let mut exposure_amounts = Vec::new();
    for sentence in span.split(['.', ';', '\n']) {
        let low = sentence.to_ascii_lowercase();
        let is_recovery_only = contains_any(&low, &["insurance", "indemnification cap", "reimbursement", "potential recovery"])
            && !contains_any(&low, &["liability", "reserve", "accrual", "judgment", "settlement", "damages", "penalty", "funding obligation", "exposure"]);
        if is_recovery_only {
            continue;
        }
        exposure_amounts.extend(extract_dollar_amounts_usd(sentence));
    }
    let exposure_min_usd = exposure_amounts.iter().copied().reduce(f64::min);
    let exposure_max_usd = exposure_amounts.iter().copied().reduce(f64::max);
    let damages_specified = exposure_max_usd.is_some();

    let incremental_exposure_usd = exposure_max_usd
        .map(|cur| (cur - input.prior_exposure_max_usd.unwrap_or(0.0)).max(0.0));
    let exposure_to_mkt_cap = incremental_exposure_usd
        .zip(input.mkt_cap_usd.filter(|&m| m > 0.0))
        .map(|(inc, m)| inc / m);
    let exposure_to_cash = incremental_exposure_usd
        .zip(input.cash_usd.filter(|&c| c > 0.0))
        .map(|(inc, c)| inc / c);

    let affected_claims = [
        ("securities class action", "securities_class_action"),
        ("patent", "patent"),
        ("antitrust", "antitrust"),
        ("breach of contract", "contract"),
        ("covenant", "credit_covenant"),
        ("environmental", "environmental"),
        ("regulatory", "regulatory"),
    ]
    .iter()
    .find(|(kw, _)| span_low.contains(*kw))
    .map(|(_, label)| (*label).to_string());

    let beneficiary = if contains_any(
        &span_low,
        &[
            "dismissed with prejudice",
            "motion to dismiss granted",
            "judgment in favor of the company",
            "covenant waiver granted",
            "waived the default",
            "favorable ruling",
        ],
    ) {
        "issuer"
    } else if contains_any(
        &span_low,
        &[
            "judgment against",
            "injunction against",
            "ordered to pay",
            "agreed to pay",
            "settlement payment",
            "event of default",
            "cross-default triggered",
            "acceleration notice",
            "restatement",
            "non-reliance",
        ],
    ) {
        "counterparty"
    } else {
        "unclear"
    };

    let norm_for_hash = tokenize_meaningful(&span).join(" ");
    let comparator_hash = digest(format!("{}:{norm_for_hash}", input.issuer_id).as_bytes());

    let mut max_overlap = 0.0_f64;
    let mut hash_dup = false;
    for prior in input.prior_texts.iter().filter(|p| p.usable_at < input.usable_at) {
        if prior.comparator_hash.as_deref() == Some(comparator_hash.as_str()) {
            hash_dup = true;
            max_overlap = 1.0;
            break;
        }
        let overlap = 1.0 - changed_token_fraction(&prior.text, &span);
        if overlap > max_overlap {
            max_overlap = overlap;
        }
    }
    let repeated_risk_factor = hash_dup
        || max_overlap >= 0.90
        || (span_low.contains("risk factor") && max_overlap >= 0.80);
    let novelty_score = if repeated_risk_factor {
        0.0
    } else {
        (1.0 - max_overlap).clamp(0.0, 1.0)
    };

    let volatility_only = !entity_resolved
        || pending_appeal
        || unresolved_coverage
        || complaint_demand_only
        || beneficiary == "unclear";
    let abstained = !entity_resolved || repeated_risk_factor || volatility_only || !operative;

    let signal = if abstained {
        None
    } else {
        let base_mag = exposure_to_mkt_cap
            .map(|r| (r / 0.05).clamp(0.15, 0.95))
            .or_else(|| exposure_to_cash.map(|r| (r / 0.15).clamp(0.15, 0.95)))
            .unwrap_or_else(|| match posture {
                "judgment" | "injunction" => 0.70,
                "settlement" | "debt_amendment" => 0.50,
                "partial_ruling" => 0.40,
                _ => 0.25,
            });
        let signed = if beneficiary == "issuer" {
            base_mag
        } else {
            -base_mag
        };
        Some((signed * novelty_score.max(0.25)).clamp(-1.0, 1.0))
    };

    LitigationBaseline {
        qualifies_scope,
        matched_items,
        debt_covenant_terms,
        issuer_role,
        entity_resolved,
        quarantined_reason,
        posture: posture.into(),
        operative,
        beneficiary: beneficiary.into(),
        affected_claims,
        damages_specified,
        complaint_demand_only,
        exposure_min_usd,
        exposure_max_usd,
        currency: "USD".into(),
        incremental_exposure_usd,
        insurance_or_recovery_usd,
        pending_appeal,
        unresolved_coverage,
        exposure_to_mkt_cap,
        exposure_to_cash,
        novelty_score,
        repeated_risk_factor,
        comparator_hash,
        volatility_only,
        abstained,
        signal,
        control_first_gap: input.first_tradable_gap,
        concurrent_earnings: input.concurrent_earnings,
        matched_span: Some(span.chars().take(600).collect()),
        full_span: span.chars().take(32_000).collect(),
    }
}

/* ========================================================================== */
/* Section 4C: Financial Statement Footnotes Baseline                         */
/* ========================================================================== */

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FootnoteBaselineInput {
    pub issuer_id: String,
    pub ticker: String,
    pub form: String,
    #[serde(default)]
    pub period_end: Option<String>,
    pub usable_at: i64,
    pub current_text: String,
    #[serde(default)]
    pub prior_comparable_text: Option<String>,
    #[serde(default)]
    pub prior_year_text: Option<String>,
    #[serde(default)]
    pub prior_release_hashes: Vec<String>,
    #[serde(default)]
    pub prior_disclosed_amounts_usd: Vec<f64>,
    #[serde(default)]
    pub lagged_assets_usd: Option<f64>,
    #[serde(default)]
    pub mkt_cap_usd: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FootnoteSectionDiff {
    pub topic: String,
    pub heading: String,
    pub table_rows_aligned: usize,
    pub changed_token_fraction: f64,
    pub prior_range_usd: Option<(f64, f64)>,
    pub current_range_usd: Option<(f64, f64)>,
    pub wording_shifts: Vec<String>,
    pub removed_paragraphs: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FootnoteBaseline {
    pub focus_topics: Vec<String>,
    pub matched_sections: Vec<FootnoteSectionDiff>,
    pub changed_token_fraction: f64,
    pub text_similarity_baseline: f64,
    pub new_quantified_min_usd: Option<f64>,
    pub new_quantified_max_usd: Option<f64>,
    pub currency: String,
    pub prior_reserve_usd: Option<f64>,
    pub current_reserve_usd: Option<f64>,
    pub reserve_change_usd: Option<f64>,
    pub reserve_change_over_lagged_assets: Option<f64>,
    pub accrual_change_over_mkt_cap: Option<f64>,
    pub wording_shifts: Vec<String>,
    pub removed_paragraphs_count: usize,
    pub requires_manual_review: bool,
    pub duplicate_suppressed: bool,
    pub comparator_hash: String,
    pub numeric_baseline_signal: Option<f64>,
}

const FOOTNOTE_TOPICS: &[(&str, &[&str])] = &[
    (
        "loss_contingencies",
        &[
            "loss contingenc",
            "commitments and contingencies",
            "litigation accrual",
            "legal contingencies",
        ],
    ),
    (
        "going_concern",
        &["going concern", "substantial doubt", "ability to continue"],
    ),
    (
        "debt_maturities",
        &[
            "debt maturities",
            "long-term debt",
            "credit facilit",
            "maturities of debt",
        ],
    ),
    (
        "related_party",
        &["related party", "related-party"],
    ),
    (
        "revenue_recognition",
        &["revenue recognition", "asc 606", "remaining performance obligation"],
    ),
    (
        "fair_value",
        &["fair value", "level 3", "fair-value"],
    ),
];

fn is_toc_or_cross_ref(line: &str, low: &str) -> bool {
    if low.contains("...") || low.contains(". . .") || low.contains("see note ") {
        return true;
    }
    if line.contains('|')
        && (low.contains("(note ")
            || low.ends_with("| -")
            || low.ends_with("| —")
            || low.contains("| — |"))
    {
        return true;
    }
    false
}

fn is_section_boundary(line: &str, low: &str) -> bool {
    if line.len() <= 100 && low.starts_with("note ") {
        return true;
    }
    matches_prefix_boundary(
        low,
        &[
            "item 1a.",
            "item 2.",
            "item 3.",
            "item 4.",
            "item 7.",
            "item 8.",
            "signatures",
        ],
    )
}

fn matches_prefix_boundary(low: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| low.starts_with(p))
}

fn extract_footnote_sections(raw_text: &str) -> BTreeMap<String, (String, String)> {
    let parts = parse_sec_submission(raw_text.as_bytes());
    let joined = if parts.is_empty() {
        clean_sec_markup(raw_text)
    } else {
        parts
            .into_iter()
            .map(|p| p.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let lines: Vec<&str> = joined.lines().collect();
    let mut map: BTreeMap<String, (String, bool, Vec<String>)> = BTreeMap::new();
    let mut active_topic: Option<String> = None;

    for line in lines {
        let low = line.to_ascii_lowercase();
        if is_toc_or_cross_ref(line, &low) {
            continue;
        }
        let mut matched_topic = None;
        if line.len() <= 160 && !line.contains('|') {
            for &(topic, kws) in FOOTNOTE_TOPICS {
                if contains_any(&low, kws) {
                    matched_topic = Some(topic.to_string());
                    break;
                }
            }
        }
        if let Some(topic) = matched_topic {
            let is_formal_note = low.starts_with("note ") || low.starts_with("footnote ");
            active_topic = Some(topic.clone());
            match map.get_mut(&topic) {
                Some((head, was_formal, buf)) if is_formal_note && !*was_formal => {
                    *head = line.to_string();
                    *was_formal = true;
                    buf.clear();
                    buf.push(line.to_string());
                }
                Some((_, _, buf)) => {
                    if buf.len() < 120 {
                        buf.push(line.to_string());
                    }
                }
                None => {
                    map.insert(topic, (line.to_string(), is_formal_note, vec![line.to_string()]));
                }
            }
            continue;
        }
        if let Some(topic) = &active_topic {
            if is_section_boundary(line, &low) {
                active_topic = None;
                continue;
            }
            if let Some((_, _, buf)) = map.get_mut(topic) {
                if buf.len() < 120 {
                    buf.push(line.to_string());
                }
            }
        } else if !line.contains('|') {
            // Single-paragraph disclosures without formal Note headings
            for &(topic, kws) in FOOTNOTE_TOPICS {
                if contains_any(&low, kws) {
                    let entry = map
                        .entry(topic.to_string())
                        .or_insert_with(|| (topic.to_string(), false, Vec::new()));
                    if entry.2.len() < 120 {
                        entry.2.push(line.to_string());
                    }
                }
            }
        }
    }

    map.into_iter()
        .map(|(k, (h, _, ls))| (k, (h, ls.join("\n"))))
        .collect()
}

fn align_table_rows(prior: &str, current: &str) -> usize {
    let row_key = |line: &str| -> Option<String> {
        if !line.contains('|') {
            return None;
        }
        let concept = line.split('|').next()?.trim().to_ascii_lowercase();
        (!concept.is_empty()).then_some(concept)
    };
    let prior_keys: BTreeSet<String> = prior.lines().filter_map(row_key).collect();
    let cur_keys: BTreeSet<String> = current.lines().filter_map(row_key).collect();
    prior_keys.intersection(&cur_keys).count()
}

fn has_affirmed_phrase(text_low: &str, phrase: &str, negations: &[&str]) -> bool {
    let mut start = 0usize;
    while let Some(pos) = text_low[start..].find(phrase) {
        let abs = start + pos;
        let window_start = abs.saturating_sub(28);
        // Safe slice backward to UTF-8 boundary
        let mut ws = window_start;
        while ws > 0 && !text_low.is_char_boundary(ws) {
            ws -= 1;
        }
        let prefix = &text_low[ws..abs];
        if !negations.iter().any(|neg| prefix.contains(neg)) {
            return true;
        }
        start = abs + phrase.len();
    }
    false
}

fn detect_wording_shifts(prior_low: &str, cur_low: &str) -> Vec<String> {
    let mut shifts = Vec::new();
    let neg_prob = ["not ", "neither ", "nor ", "no longer ", "cannot "];
    let neg_acc = ["not ", "no ", "neither ", "did not ", "has not ", "have not "];

    let had_remote = has_affirmed_phrase(prior_low, "remote", &neg_prob);
    let had_rp = has_affirmed_phrase(prior_low, "reasonably possible", &neg_prob);
    let had_prob = has_affirmed_phrase(prior_low, "probable", &neg_prob);
    let has_rp = has_affirmed_phrase(cur_low, "reasonably possible", &neg_prob);
    let has_prob = has_affirmed_phrase(cur_low, "probable", &neg_prob);
    let has_accrued = ["accrued", "recorded a reserve", "recorded an accrual"]
        .iter()
        .any(|p| has_affirmed_phrase(cur_low, p, &neg_acc));
    let had_accrued = ["accrued", "recorded a reserve", "recorded an accrual"]
        .iter()
        .any(|p| has_affirmed_phrase(prior_low, p, &neg_acc));

    if had_remote && has_rp && !had_rp {
        shifts.push("remote->reasonably_possible".into());
    }
    if had_rp && has_prob && !had_prob {
        shifts.push("reasonably_possible->probable".into());
    }
    if !had_accrued && has_accrued && (had_rp || has_prob) {
        shifts.push("probable->accrued".into());
    }
    if !has_affirmed_phrase(prior_low, "substantial doubt", &neg_acc)
        && has_affirmed_phrase(cur_low, "substantial doubt", &neg_acc)
    {
        shifts.push("going_concern_substantial_doubt_added".into());
    }
    shifts
}

fn find_removed_paragraphs(prior: &str, current: &str) -> Vec<String> {
    let cur_lines: Vec<String> = current
        .lines()
        .map(|l| tokenize_meaningful(l).join(" "))
        .collect();
    let mut removed = Vec::new();
    for p in prior.lines() {
        let p_norm = tokenize_meaningful(p).join(" ");
        if p_norm.split_whitespace().count() < 8 {
            continue;
        }
        let still_present = cur_lines.iter().any(|c| {
            c == &p_norm || changed_token_fraction(&p_norm, c) < 0.45
        });
        if !still_present {
            removed.push(p.chars().take(240).collect());
        }
    }
    removed
}

fn extract_reserve_or_accrual_usd(text: &str) -> Option<f64> {
    let mut amounts = Vec::new();
    for sentence in text.split(['.', ';', '\n']) {
        let low = sentence.to_ascii_lowercase();
        let has_kw = contains_any(
            &low,
            &[
                "accrual",
                "accrued",
                "reserve",
                "loss contingency",
                "litigation liability",
                "estimated loss",
            ],
        );
        if !has_kw {
            continue;
        }
        let negated = contains_any(
            &low,
            &[
                "no accrual",
                "no reserve",
                "not accrued",
                "did not accrue",
                "has not accrued",
                "have not accrued",
                "no material accrual",
                "none accrued",
                "not recorded an accrual",
                "not recorded a reserve",
            ],
        );
        if negated {
            continue;
        }
        amounts.extend(extract_dollar_amounts_usd(sentence));
    }
    amounts.into_iter().reduce(f64::max)
}

/// Evaluate Section 4C footnote changes against prior comparable and same-period-last-year filings.
pub fn evaluate_footnote_baseline(input: &FootnoteBaselineInput) -> FootnoteBaseline {
    let cur_secs = extract_footnote_sections(&input.current_text);
    let prior_comp_secs = input
        .prior_comparable_text
        .as_deref()
        .map(extract_footnote_sections)
        .unwrap_or_default();
    let prior_yoy_secs = input
        .prior_year_text
        .as_deref()
        .map(extract_footnote_sections)
        .unwrap_or_default();

    let all_topics: BTreeSet<String> = cur_secs
        .keys()
        .chain(prior_comp_secs.keys())
        .chain(prior_yoy_secs.keys())
        .cloned()
        .collect();

    let mut matched_sections = Vec::new();
    let mut frac_sum = 0.0;
    let mut frac_n = 0usize;
    let mut all_shifts = Vec::new();
    let mut total_removed = 0usize;
    let mut focus_topics = Vec::new();

    let mut cur_reserve_max: Option<f64> = None;
    let mut prior_reserve_max: Option<f64> = None;
    let mut cur_all_amounts = Vec::new();

    for topic in all_topics {
        let cur_pair = cur_secs.get(&topic);
        let prior_pair = prior_comp_secs
            .get(&topic)
            .or_else(|| prior_yoy_secs.get(&topic));
        let heading = cur_pair
            .map(|(h, _)| h.clone())
            .or_else(|| prior_pair.map(|(h, _)| h.clone()))
            .unwrap_or_else(|| topic.clone());
        let cur_body = cur_pair.map(|(_, b)| b.as_str()).unwrap_or("");
        let prior_body = prior_pair.map(|(_, b)| b.as_str()).unwrap_or("");

        if cur_pair.is_some() {
            focus_topics.push(topic.clone());
        }
        let table_rows_aligned = align_table_rows(prior_body, cur_body);
        let ctf = if prior_body.is_empty() && cur_body.is_empty() {
            0.0
        } else {
            changed_token_fraction(prior_body, cur_body)
        };
        frac_sum += ctf;
        frac_n += 1;

        let cur_amts = extract_dollar_amounts_usd(cur_body);
        let prior_amts = extract_dollar_amounts_usd(prior_body);
        cur_all_amounts.extend(cur_amts.iter().copied());

        let cur_range = (!cur_amts.is_empty()).then(|| {
            (
                cur_amts.iter().copied().reduce(f64::min).unwrap_or(0.0),
                cur_amts.iter().copied().reduce(f64::max).unwrap_or(0.0),
            )
        });
        let prior_range = (!prior_amts.is_empty()).then(|| {
            (
                prior_amts.iter().copied().reduce(f64::min).unwrap_or(0.0),
                prior_amts.iter().copied().reduce(f64::max).unwrap_or(0.0),
            )
        });

        if topic == "loss_contingencies" {
            if let Some(cr) = extract_reserve_or_accrual_usd(cur_body) {
                cur_reserve_max = Some(cur_reserve_max.map_or(cr, |x| x.max(cr)));
            }
            if let Some(pr) = extract_reserve_or_accrual_usd(prior_body) {
                prior_reserve_max = Some(prior_reserve_max.map_or(pr, |x| x.max(pr)));
            }
        }

        let shifts = detect_wording_shifts(
            &prior_body.to_ascii_lowercase(),
            &cur_body.to_ascii_lowercase(),
        );
        for s in &shifts {
            if !all_shifts.contains(s) {
                all_shifts.push(s.clone());
            }
        }
        if let Some((_, yoy_body)) = prior_yoy_secs.get(&topic) {
            if prior_comp_secs.contains_key(&topic) {
                for ys in detect_wording_shifts(
                    &yoy_body.to_ascii_lowercase(),
                    &cur_body.to_ascii_lowercase(),
                ) {
                    let tagged = format!("yoy:{ys}");
                    if !all_shifts.contains(&tagged) {
                        all_shifts.push(tagged);
                    }
                }
            }
        }
        let removed = find_removed_paragraphs(prior_body, cur_body);
        total_removed += removed.len();

        matched_sections.push(FootnoteSectionDiff {
            topic,
            heading,
            table_rows_aligned,
            changed_token_fraction: ctf,
            prior_range_usd: prior_range,
            current_range_usd: cur_range,
            wording_shifts: shifts,
            removed_paragraphs: removed,
        });
    }

    let changed_frac = if frac_n > 0 {
        (frac_sum / frac_n as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let new_quantified_min_usd = cur_all_amounts.iter().copied().reduce(f64::min);
    let new_quantified_max_usd = cur_all_amounts.iter().copied().reduce(f64::max);

    let reserve_change_usd = match (cur_reserve_max, prior_reserve_max) {
        (Some(c), Some(p)) => Some(c - p),
        (Some(c), None) => Some(c),
        _ => None,
    };
    let reserve_change_over_lagged_assets = reserve_change_usd
        .zip(input.lagged_assets_usd.filter(|&a| a > 0.0))
        .map(|(chg, assets)| chg / assets);
    let accrual_change_over_mkt_cap = reserve_change_usd
        .zip(input.mkt_cap_usd.filter(|&m| m > 0.0))
        .map(|(chg, mc)| chg / mc);

    let hash_seed = format!(
        "{}:{}:{:.2}:{:.2}",
        input.issuer_id,
        focus_topics.join(","),
        new_quantified_min_usd.unwrap_or(-1.0),
        new_quantified_max_usd.unwrap_or(-1.0)
    );
    let comparator_hash = digest(hash_seed.as_bytes());
    let amount_dup = new_quantified_max_usd.is_some_and(|mx| {
        input
            .prior_disclosed_amounts_usd
            .iter()
            .any(|&p| (p - mx).abs() <= mx.abs().max(1.0) * 1e-4)
    });
    let duplicate_suppressed = input.prior_release_hashes.contains(&comparator_hash) || amount_dup;
    let requires_manual_review = total_removed > 0;

    // Pure numeric-difference baseline (materiality vs market cap / lagged assets).
    // Never converts wording shifts into trading probabilities and never treats
    // removed paragraphs as automatic positive resolutions.
    let numeric_baseline_signal = if duplicate_suppressed || focus_topics.is_empty() {
        None
    } else if let Some(mat) = accrual_change_over_mkt_cap {
        if mat.abs() < 1e-6 {
            None
        } else {
            Some((-mat / 0.04).clamp(-1.0, 1.0))
        }
    } else if let Some(asset_mat) = reserve_change_over_lagged_assets {
        if asset_mat.abs() < 1e-6 {
            None
        } else {
            Some((-asset_mat / 0.02).clamp(-1.0, 1.0))
        }
    } else if all_shifts.contains(&"going_concern_substantial_doubt_added".to_string()) {
        Some(-0.65)
    } else if all_shifts.contains(&"reasonably_possible->probable".to_string()) {
        Some(-0.35)
    } else {
        None
    };

    FootnoteBaseline {
        focus_topics,
        matched_sections,
        changed_token_fraction: changed_frac,
        text_similarity_baseline: (1.0 - changed_frac).clamp(0.0, 1.0),
        new_quantified_min_usd,
        new_quantified_max_usd,
        currency: "USD".into(),
        prior_reserve_usd: prior_reserve_max,
        current_reserve_usd: cur_reserve_max,
        reserve_change_usd,
        reserve_change_over_lagged_assets,
        accrual_change_over_mkt_cap,
        wording_shifts: all_shifts,
        removed_paragraphs_count: total_removed,
        requires_manual_review,
        duplicate_suppressed,
        comparator_hash,
        numeric_baseline_signal,
    }
}

/* ========================================================================== */
/* Section 4B: Small-Cap Earnings Underreaction & Seasonal SUE Baseline       */
/* ========================================================================== */

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SmallCapStatus {
    pub mkt_cap_usd: Option<f64>,
    pub eligible_small_cap: bool,
    pub recalc_year: i32,
    pub recalc_month: u32,
    pub used_contemporaneous_inputs: bool,
}

/// Working definition: $300M–$2B market value from last known shares outstanding
/// and contemporaneous price, recalculated monthly without substituting today's cap.
pub fn small_cap_membership(
    shares_outstanding: Option<f64>,
    shares_known_at: Option<i64>,
    contemporaneous_price: Option<f64>,
    price_observed_at: Option<i64>,
    as_of: i64,
) -> SmallCapStatus {
    let d = et_date(as_of);
    let causal_shares = shares_outstanding
        .filter(|&s| s.is_finite() && s > 0.0 && shares_known_at.is_none_or(|t| t <= as_of));
    let causal_price = contemporaneous_price
        .filter(|&p| p.is_finite() && p > 0.0 && price_observed_at.is_none_or(|t| t <= as_of));
    let mkt_cap_usd = causal_shares.zip(causal_price).map(|(s, p)| s * p);
    let eligible_small_cap = mkt_cap_usd
        .is_some_and(|mc| (300_000_000.0..=2_000_000_000.0).contains(&mc));
    SmallCapStatus {
        mkt_cap_usd,
        eligible_small_cap,
        recalc_year: d.year(),
        recalc_month: d.month(),
        used_contemporaneous_inputs: mkt_cap_usd.is_some(),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct QuarterlyEpsRecord {
    pub period_end: String,
    #[serde(default)]
    pub period_start: Option<String>,
    pub filed_at: i64,
    pub eps_diluted_gaap: f64,
    pub is_gaap: bool,
    pub is_standalone_quarter: bool,
    #[serde(default = "default_split_factor")]
    pub split_factor_to_decision: f64,
    #[serde(default)]
    pub revenue_actual: Option<f64>,
}

fn default_split_factor() -> f64 {
    1.0
}

/// Extract causal, standalone quarterly GAAP diluted EPS and revenue records from
/// SEC XBRL Company Facts JSON (`/api/xbrl/companyfacts/CIK{cik}.json`), strictly
/// gating on `filed <= as_of` and standalone quarter duration (`65..=115` days).
pub fn parse_companyfacts_gaap_eps(facts_json: &Value, as_of: i64) -> Vec<QuarterlyEpsRecord> {
    let us_gaap = &facts_json["facts"]["us-gaap"];
    let eps_units = &us_gaap["EarningsPerShareDiluted"]["units"];
    let eps_arr = eps_units["USD/shares"]
        .as_array()
        .or_else(|| eps_units["USD / shares"].as_array());
    let Some(items) = eps_arr else {
        return Vec::new();
    };

    // Collect standalone quarterly revenues keyed by (period_end, filed_at)
    let mut rev_by_end: BTreeMap<NaiveDate, (i64, f64)> = BTreeMap::new();
    for rev_tag in [
        "RevenueFromContractWithCustomerExcludingAssessedTax",
        "Revenues",
        "SalesRevenueNet",
    ] {
        let Some(rev_arr) = us_gaap[rev_tag]["units"]["USD"].as_array() else {
            continue;
        };
        for item in rev_arr {
            let Some((start, end, filed_ts, val)) = parse_standalone_fact(item, as_of) else {
                continue;
            };
            let _ = start;
            match rev_by_end.get(&end) {
                Some(&(prev_f, _)) if prev_f >= filed_ts => {}
                _ => {
                    rev_by_end.insert(end, (filed_ts, val));
                }
            }
        }
    }

    let mut by_end: BTreeMap<NaiveDate, QuarterlyEpsRecord> = BTreeMap::new();
    for item in items {
        let Some((start, end, filed_ts, eps)) = parse_standalone_fact(item, as_of) else {
            continue;
        };
        let replace = match by_end.get(&end) {
            None => true,
            Some(prev) => filed_ts >= prev.filed_at,
        };
        if replace {
            let rev = rev_by_end
                .get(&end)
                .filter(|(rf, _)| *rf <= as_of)
                .map(|(_, v)| *v);
            by_end.insert(
                end,
                QuarterlyEpsRecord {
                    period_end: end.to_string(),
                    period_start: Some(start.to_string()),
                    filed_at: filed_ts,
                    eps_diluted_gaap: eps,
                    is_gaap: true,
                    is_standalone_quarter: true,
                    split_factor_to_decision: 1.0,
                    revenue_actual: rev,
                },
            );
        }
    }
    by_end.into_values().collect()
}

fn parse_filed_timestamp(filed_str: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(filed_str)
        .map(|d| d.timestamp())
        .ok()
        .or_else(|| {
            parse_date(filed_str)
                .ok()
                .and_then(|d| d.succ_opt().unwrap_or(d).and_hms_opt(4, 0, 0))
                .map(|ndt| ndt.and_utc().timestamp())
        })
}

fn parse_standalone_fact(item: &Value, as_of: i64) -> Option<(NaiveDate, NaiveDate, i64, f64)> {
    let start = parse_date(item["start"].as_str()?).ok()?;
    let end = parse_date(item["end"].as_str()?).ok()?;
    let dur = (end - start).num_days();
    if !(65..=115).contains(&dur) {
        return None;
    }
    let filed_str = item["filed"].as_str()?;
    let filed_ts = parse_filed_timestamp(filed_str)?;
    if filed_ts > as_of {
        return None;
    }
    let val = item["val"].as_f64().filter(|x| x.is_finite())?;
    Some((start, end, filed_ts, val))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SueResult {
    pub period_end: String,
    pub d_t: f64,
    pub sd_prior_8: f64,
    pub sue: f64,
    pub prior_diff_count: usize,
    pub signal: f64,
}

/// Compute `d_t = EPS_t - EPS_(t-4)` and `SUE_t = d_t / sd(d_(t-8)..d_(t-1))`.
/// Requires 8 valid prior seasonal differences and nonzero dispersion (`sd > 0`).
/// Missing quarters or mixed GAAP/YTD records return `None` without fabrication.
pub fn compute_seasonal_sue(quarters: &[QuarterlyEpsRecord], as_of: i64) -> Option<SueResult> {
    let mut causal: BTreeMap<NaiveDate, (NaiveDate, &QuarterlyEpsRecord)> = BTreeMap::new();
    for q in quarters {
        if q.filed_at > as_of || !q.is_gaap || !q.is_standalone_quarter || !q.eps_diluted_gaap.is_finite() {
            continue;
        }
        let Ok(end_date) = parse_date(&q.period_end) else {
            continue;
        };
        if let Some(start_str) = &q.period_start {
            let Ok(start_date) = parse_date(start_str) else {
                continue;
            };
            let dur = (end_date - start_date).num_days();
            if !(65..=115).contains(&dur) {
                continue;
            }
        }
        match causal.get(&end_date) {
            Some((_, prev)) if prev.filed_at > q.filed_at => {}
            _ => {
                causal.insert(end_date, (end_date, q));
            }
        }
    }

    let ordered: Vec<(NaiveDate, &QuarterlyEpsRecord)> = causal.into_values().collect();
    let mut diffs: Vec<(NaiveDate, f64)> = Vec::new();
    for (end_date, q) in &ordered {
        let eps_now = q.eps_diluted_gaap * q.split_factor_to_decision;
        // Match the same fiscal quarter one year earlier (350..=385 calendar days)
        let prior_yr = ordered.iter().find(|(p_end, _)| {
            let delta_days = (*end_date - *p_end).num_days();
            (350..=385).contains(&delta_days)
        });
        if let Some((_, pq)) = prior_yr {
            let eps_prev = pq.eps_diluted_gaap * pq.split_factor_to_decision;
            let d = eps_now - eps_prev;
            if d.is_finite() {
                diffs.push((*end_date, d));
            }
        }
    }

    if diffs.len() < 9 {
        return None;
    }
    let (latest_end, d_t) = *diffs.last()?;
    let prior_8: Vec<f64> = diffs[diffs.len() - 9..diffs.len() - 1]
        .iter()
        .map(|x| x.1)
        .collect();
    let mean = prior_8.iter().sum::<f64>() / prior_8.len() as f64;
    let var = prior_8.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / (prior_8.len() - 1) as f64;
    let sd = var.sqrt();
    if !sd.is_finite() || sd <= 1e-12 {
        return None;
    }
    let sue = d_t / sd;
    if !sue.is_finite() {
        return None;
    }
    Some(SueResult {
        period_end: latest_end.to_string(),
        d_t,
        sd_prior_8: sd,
        sue,
        prior_diff_count: prior_8.len(),
        signal: (sue / 3.0).clamp(-1.0, 1.0),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EarningsReleaseExtract {
    pub has_item_2_02: bool,
    pub has_exhibit_99_1: bool,
    pub guidance_change: Option<f64>,
    pub mentions_gaap: bool,
    pub mentions_non_gaap: bool,
}

/// Inspect an 8-K Item 2.02 / Exhibit 99.1 earnings release for timing, GAAP/Non-GAAP
/// separation, and guidance direction.
pub fn parse_earnings_release_8k(raw_text: &str) -> EarningsReleaseExtract {
    let parts = parse_sec_submission(raw_text.as_bytes());
    let has_exhibit_99_1 = parts
        .iter()
        .any(|p| p.doc_type.to_ascii_uppercase().contains("99.1"));
    let full = if parts.is_empty() {
        clean_sec_markup(raw_text)
    } else {
        parts.into_iter().map(|p| p.text).collect::<Vec<_>>().join("\n")
    };
    let low = full.to_ascii_lowercase();
    let has_item_2_02 = low.contains("item 2.02") || low.contains("results of operations and financial condition");
    let mentions_non_gaap = low.contains("non-gaap") || low.contains("adjusted eps");
    let without_non_gaap = low.replace("non-gaap", " ");
    let mentions_gaap = contains_word(&without_non_gaap, "gaap");

    let guidance_change = if contains_any(
        &low,
        &[
            "raises full-year guidance",
            "raised guidance",
            "raises outlook",
            "increases full-year guidance",
            "raises revenue guidance",
        ],
    ) {
        Some(1.0)
    } else if contains_any(
        &low,
        &[
            "lowers guidance",
            "cuts guidance",
            "lowers outlook",
            "reduces full-year guidance",
            "withdrew guidance",
        ],
    ) {
        Some(-1.0)
    } else if contains_any(&low, &["reaffirms guidance", "reiterates guidance", "reaffirmed outlook"]) {
        Some(0.0)
    } else {
        None
    };

    EarningsReleaseExtract {
        has_item_2_02,
        has_exhibit_99_1,
        guidance_change,
        mentions_gaap,
        mentions_non_gaap,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EarningsBaselineInput {
    pub issuer_id: String,
    pub ticker: String,
    pub as_of: i64,
    pub release_at: i64,
    #[serde(default)]
    pub shares_outstanding: Option<f64>,
    #[serde(default)]
    pub shares_known_at: Option<i64>,
    #[serde(default)]
    pub raw_8k_text: Option<String>,
    #[serde(default)]
    pub quarters: Vec<QuarterlyEpsRecord>,
    #[serde(default)]
    pub bars: Vec<OhlcvBar>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EarningsBaseline {
    pub small_cap: SmallCapStatus,
    pub release: Option<EarningsReleaseExtract>,
    pub sue: Option<SueResult>,
    pub pre_event_vol: Option<f64>,
    pub initial_gap: Option<f64>,
    pub gap_only_signal: Option<f64>,
    pub guidance_change: Option<f64>,
    pub revenue_surprise: Option<f64>,
    pub signal: Option<f64>,
}

/// Compute Section 4B small-cap earnings underreaction baseline strictly using
/// bars, filings, and EPS series observable at or before `input.as_of`.
pub fn compute_earnings_baseline(input: &EarningsBaselineInput) -> EarningsBaseline {
    let mut causal_bars: Vec<&OhlcvBar> = input
        .bars
        .iter()
        .filter(|b| b.at <= input.as_of && b.close.is_finite() && b.close > 0.0)
        .collect();
    causal_bars.sort_by_key(|b| b.at);
    causal_bars.dedup_by_key(|b| b.at);

    let pre_bars: Vec<&OhlcvBar> = causal_bars
        .iter()
        .copied()
        .filter(|b| b.at < input.release_at)
        .collect();
    let post_bar = causal_bars.iter().copied().find(|b| b.at >= input.release_at);

    let contemp_price = causal_bars.last().map(|b| b.close);
    let contemp_at = causal_bars.last().map(|b| b.at);
    let small_cap = small_cap_membership(
        input.shares_outstanding,
        input.shares_known_at,
        contemp_price,
        contemp_at,
        input.as_of,
    );

    let pre_event_vol = if pre_bars.len() >= 10 {
        let tail = &pre_bars[pre_bars.len().saturating_sub(21)..];
        let rets: Vec<f64> = tail
            .windows(2)
            .filter_map(|w| {
                let r = (w[1].close / w[0].close).ln();
                r.is_finite().then_some(r)
            })
            .collect();
        if rets.len() >= 5 {
            let m = rets.iter().sum::<f64>() / rets.len() as f64;
            let v = rets.iter().map(|r| (r - m).powi(2)).sum::<f64>() / (rets.len() - 1) as f64;
            Some(v.sqrt() * (252.0_f64).sqrt())
        } else {
            None
        }
    } else {
        None
    };

    let initial_gap = pre_bars.last().zip(post_bar).and_then(|(pre, post)| {
        let open_px = if post.open.is_finite() && post.open > 0.0 {
            post.open
        } else {
            post.close
        };
        let g = open_px / pre.close - 1.0;
        g.is_finite().then_some(g)
    });
    let gap_only_signal = initial_gap.map(|g| (g / 0.05).clamp(-1.0, 1.0));

    let release = input
        .raw_8k_text
        .as_deref()
        .map(parse_earnings_release_8k);
    let guidance_change = release.as_ref().and_then(|r| r.guidance_change);

    let sue = compute_seasonal_sue(&input.quarters, input.as_of);

    // Revenue seasonal surprise using the same strict >= 8-quarter rule
    let rev_quarters: Vec<QuarterlyEpsRecord> = input
        .quarters
        .iter()
        .filter_map(|q| {
            q.revenue_actual.map(|rev| QuarterlyEpsRecord {
                period_end: q.period_end.clone(),
                period_start: q.period_start.clone(),
                filed_at: q.filed_at,
                eps_diluted_gaap: rev,
                is_gaap: q.is_gaap,
                is_standalone_quarter: q.is_standalone_quarter,
                split_factor_to_decision: 1.0,
                revenue_actual: None,
            })
        })
        .collect();
    let revenue_surprise = compute_seasonal_sue(&rev_quarters, input.as_of).map(|r| r.sue);

    let signal = sue.as_ref().map(|s| s.signal);
    EarningsBaseline {
        small_cap,
        release,
        sue,
        pre_event_vol,
        initial_gap,
        gap_only_signal,
        guidance_change,
        revenue_surprise,
        signal,
    }
}

/* ========================================================================== */
/* Workspace Baseline Evaluation & Persistence (Strictly Causal / Read-Only)  */
/* ========================================================================== */

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BaselineDocumentFinding {
    pub key: String,
    pub issuer_id: String,
    pub ticker: String,
    pub form: String,
    pub usable_at: i64,
    pub family: String,
    pub signal: Option<f64>,
    pub quarantined: bool,
    pub repeated_or_duplicate: bool,
    pub abstained: bool,
    pub requires_manual_review: bool,
    pub summary: String,
    #[serde(default, skip_serializing)]
    pub security_targets: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BaselineStudyReport {
    pub as_of: i64,
    pub documents_scanned: usize,
    pub litigation_evaluated: usize,
    pub footnote_evaluated: usize,
    pub earnings_evaluated: usize,
    pub quarantined_count: usize,
    pub duplicate_or_repeated_count: usize,
    pub abstained_count: usize,
    pub manual_review_required_count: usize,
    pub findings: Vec<BaselineDocumentFinding>,
}

fn resolve_members_for_cik_at(
    c: &rusqlite::Connection,
    cik: &str,
    as_of: i64,
) -> R<Vec<crate::archive_schema::Member>> {
    let mut from_map = BTreeMap::<String, (i64, crate::archive_schema::Member)>::new();
    if let Ok(mut stmt) = c.prepare(
        "SELECT security_id, cik, class, ticker, sector, size_group, aliases, subsidiaries, known_at
         FROM issuer_map
         WHERE cik=?1 AND known_at<=?2 AND effective_from<=?2 AND (effective_to IS NULL OR ?2<effective_to)
         ORDER BY known_at DESC",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![cik, as_of], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(8)?,
                crate::archive_schema::Member {
                    cik: r.get(1)?,
                    ticker: r.get(3)?,
                    sector: r.get(4)?,
                    size: r.get(5)?,
                    class: r.get(2)?,
                    aliases: r.get(6)?,
                    subsidiaries: r.get(7)?,
                },
            ))
        }) {
            for row in rows.flatten() {
                from_map.entry(row.0).or_insert((row.1, row.2));
            }
        }
    }
    if !from_map.is_empty() {
        let mut members: Vec<_> = from_map.into_values().map(|(_, m)| m).collect();
        members.sort_by(|a, b| a.ticker.cmp(&b.ticker));
        return Ok(members);
    }
    let book: Vec<_> = crate::archive_schema::book_at(c, as_of)?
        .into_iter()
        .filter(|m| m.cik == cik)
        .collect();
    Ok(book)
}

fn load_causal_splits(c: &rusqlite::Connection, as_of: i64) -> Vec<crate::backtest::CorporateAction> {
    let mut out = Vec::new();
    let Ok(mut stmt) = c.prepare("SELECT body FROM actions WHERE known<=?1 ORDER BY known, id") else {
        return out;
    };
    let Ok(rows) = stmt.query_map([as_of], |r| r.get::<_, String>(0)) else {
        return out;
    };
    for raw in rows.flatten() {
        if let Ok(act) = serde_json::from_str::<crate::backtest::CorporateAction>(&raw) {
            if act.known_at.unwrap_or(act.effective_at) <= as_of
                && matches!(act.kind.as_str(), "split" | "forward_split" | "reverse_split")
            {
                out.push(act);
            }
        }
    }
    out
}

fn split_ratio_from_action(a: &crate::backtest::CorporateAction) -> Option<f64> {
    if let Some(f) = a.factor.filter(|&x| x.is_finite() && x > 0.0) {
        return Some(f);
    }
    let note_val: Value = serde_json::from_str(&a.note).ok()?;
    let new_r = note_val["new_rate"].as_f64().or_else(|| note_val["new_rate"].as_str()?.parse().ok())?;
    let old_r = note_val["old_rate"].as_f64().or_else(|| note_val["old_rate"].as_str()?.parse().ok())?;
    if new_r.is_finite() && old_r.is_finite() && new_r > 0.0 && old_r > 0.0 {
        Some(new_r / old_r)
    } else {
        None
    }
}

/// Scan archived SEC documents, issuer mappings, company facts, and causal stock
/// samples in SQLite up to `as_of` and compute Litigation, Footnote, and Earnings
/// baselines without modifying verification status or Alpaca Paper tables.
pub fn evaluate_workspace(c: &rusqlite::Connection, as_of: i64) -> R<BaselineStudyReport> {
    let mut stmt = c
        .prepare(
            "SELECT d.k, d.hash, d.retrieved, d.parsed, f.t, f.v
             FROM documents d JOIN filings f USING(k)
             WHERE f.t > 0 AND f.t <= d.retrieved AND d.retrieved <= d.parsed AND d.parsed <= ?1
             ORDER BY d.retrieved ASC, d.k ASC",
        )
        .map_err(crate::store::err)?;
    let mut rows = stmt.query([as_of]).map_err(crate::store::err)?;

    struct DocMeta {
        key: String,
        hash: String,
        cik: String,
        form: String,
        items: Vec<String>,
        usable_at: i64,
    }
    let mut by_cik: BTreeMap<String, Vec<DocMeta>> = BTreeMap::new();

    while let Some(r) = rows.next().map_err(crate::store::err)? {
        let key: String = r.get(0).map_err(crate::store::err)?;
        let hash: String = r.get(1).map_err(crate::store::err)?;
        let retrieved: i64 = r.get(2).map_err(crate::store::err)?;
        let parsed: i64 = r.get(3).map_err(crate::store::err)?;
        let seen: i64 = r.get(4).map_err(crate::store::err)?;
        let meta_raw: String = r.get(5).map_err(crate::store::err)?;
        let meta: Value = serde_json::from_str(&meta_raw).unwrap_or(Value::Null);
        let accepted = meta["accepted"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp());
        let usable_at = accepted
            .unwrap_or(retrieved)
            .max(seen)
            .max(retrieved)
            .max(parsed);
        if usable_at > as_of {
            continue;
        }
        let cik = key.split('/').next().unwrap_or("").to_string();
        let form = meta["type"].as_str().unwrap_or("").to_string();
        let items = meta["items"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        by_cik.entry(cik).or_default().push(DocMeta {
            key,
            hash,
            cik: meta["cik"].as_str().unwrap_or("").to_string(),
            form,
            items,
            usable_at,
        });
    }
    drop(rows);
    drop(stmt);

    let all_splits = load_causal_splits(c, as_of);

    let mut report = BaselineStudyReport {
        as_of,
        documents_scanned: 0,
        litigation_evaluated: 0,
        footnote_evaluated: 0,
        earnings_evaluated: 0,
        quarantined_count: 0,
        duplicate_or_repeated_count: 0,
        abstained_count: 0,
        manual_review_required_count: 0,
        findings: Vec::new(),
    };

    for (cik, mut docs) in by_cik {
        docs.sort_by_key(|d| (d.usable_at, d.key.clone()));
        let facts_json = crate::archive_schema::company_facts_at(c, &cik, as_of);

        let mut prior_lit_texts: Vec<PriorDisclosure> = Vec::new();
        let mut prior_lit_max: Option<f64> = None;
        // (usable_at, base_form, extracted_footnote_text)
        let mut prior_10q_k: Vec<(i64, String, String)> = Vec::new();
        let mut prior_release_hashes: Vec<String> = Vec::new();
        let mut prior_disclosed_amounts: Vec<f64> = Vec::new();

        for doc in &docs {
            let bytes: Vec<u8> = match c.query_row(
                "SELECT raw FROM documents WHERE k=?1",
                [&doc.key],
                |r| r.get(0),
            ) {
                Ok(b) => b,
                Err(_) => continue,
            };
            if crate::ops::digest(&bytes) != doc.hash {
                continue;
            }
            report.documents_scanned += 1;
            let raw_text = String::from_utf8_lossy(&bytes).into_owned();

            // Resolve active issuer mapping & all share classes causally at `doc.usable_at`.
            let members = resolve_members_for_cik_at(c, &cik, doc.usable_at)?;
            let primary = members.first();
            let issuer_id = primary.map_or_else(|| cik.clone(), |m| m.id());
            let ticker = primary.map_or_else(|| cik.clone(), |m| m.ticker.clone());
            let security_targets: Vec<(String, String)> = if members.is_empty() {
                vec![(issuer_id.clone(), ticker.clone())]
            } else {
                members.iter().map(|m| (m.id(), m.ticker.clone())).collect()
            };
            let mut aliases: Vec<String> = Vec::new();
            let mut subsidiaries: Vec<String> = Vec::new();
            for m in &members {
                if m.ticker != ticker && !aliases.contains(&m.ticker) {
                    aliases.push(m.ticker.clone());
                }
                for a in m.aliases.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if !aliases.iter().any(|x| x == a) {
                        aliases.push(a.to_string());
                    }
                }
                for s in m.subsidiaries.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if !subsidiaries.iter().any(|x| x == s) {
                        subsidiaries.push(s.to_string());
                    }
                }
            }

            let base_form = doc.form.trim_end_matches("/A").to_ascii_uppercase();
            let mkt_cap_usd = causal_workspace_mkt_cap(c, &issuer_id, &ticker, doc.usable_at);
            let lagged_assets_usd = facts_json
                .as_ref()
                .and_then(|fj| parse_companyfacts_assets(fj, doc.usable_at));

            // 1. Litigation baseline (Section 4A)
            let lit = evaluate_litigation_baseline(&LitigationBaselineInput {
                issuer_id: issuer_id.clone(),
                ticker: ticker.clone(),
                cik: if doc.cik.is_empty() { cik.clone() } else { doc.cik.clone() },
                issuer_name: ticker.clone(),
                aliases,
                subsidiaries,
                form: doc.form.clone(),
                items: doc.items.clone(),
                document_key: doc.key.clone(),
                document_hash: doc.hash.clone(),
                usable_at: doc.usable_at,
                raw_text: raw_text.clone(),
                prior_texts: prior_lit_texts.clone(),
                prior_exposure_max_usd: prior_lit_max,
                cash_usd: None,
                mkt_cap_usd,
                first_tradable_gap: None,
                concurrent_earnings: doc.items.iter().any(|i| i == "2.02"),
            });
            if lit.qualifies_scope {
                report.litigation_evaluated += 1;
                if lit.quarantined_reason.is_some() {
                    report.quarantined_count += 1;
                }
                if lit.repeated_risk_factor {
                    report.duplicate_or_repeated_count += 1;
                }
                if lit.abstained {
                    report.abstained_count += 1;
                }
                report.findings.push(BaselineDocumentFinding {
                    key: doc.key.clone(),
                    issuer_id: issuer_id.clone(),
                    ticker: ticker.clone(),
                    form: doc.form.clone(),
                    usable_at: doc.usable_at,
                    family: "legal".into(),
                    signal: lit.signal,
                    quarantined: lit.quarantined_reason.is_some(),
                    repeated_or_duplicate: lit.repeated_risk_factor,
                    abstained: lit.abstained,
                    requires_manual_review: false,
                    summary: format!(
                        "posture={} operative={} beneficiary={} novelty={:.2}",
                        lit.posture, lit.operative, lit.beneficiary, lit.novelty_score
                    ),
                    security_targets: security_targets.clone(),
                });
                if !lit.full_span.is_empty() {
                    prior_lit_texts.push(PriorDisclosure {
                        key: doc.key.clone(),
                        usable_at: doc.usable_at,
                        text: lit.full_span,
                        exposure_max_usd: lit.exposure_max_usd,
                        comparator_hash: Some(lit.comparator_hash.clone()),
                    });
                }
                if let Some(mx) = lit.exposure_max_usd {
                    prior_lit_max = Some(prior_lit_max.map_or(mx, |p| p.max(mx)));
                    prior_disclosed_amounts.push(mx);
                }
                prior_release_hashes.push(lit.comparator_hash);
            }

            // 2. Footnotes baseline (Section 4C) on 10-Q / 10-K
            if base_form == "10-Q" || base_form == "10-K" {
                let prior_comp = prior_10q_k.last().map(|(_, _, t)| t.clone());
                let prior_year = prior_10q_k
                    .iter()
                    .filter(|(u, pf, _)| {
                        let delta = doc.usable_at - *u;
                        (300 * 86400..=430 * 86400).contains(&delta) && *pf == base_form
                    })
                    .min_by_key(|(u, _, _)| (doc.usable_at - *u).abs_diff(365 * 86400))
                    .map(|(_, _, t)| t.clone());
                let fn_res = evaluate_footnote_baseline(&FootnoteBaselineInput {
                    issuer_id: issuer_id.clone(),
                    ticker: ticker.clone(),
                    form: doc.form.clone(),
                    period_end: None,
                    usable_at: doc.usable_at,
                    current_text: raw_text.clone(),
                    prior_comparable_text: prior_comp,
                    prior_year_text: prior_year,
                    prior_release_hashes: prior_release_hashes.clone(),
                    prior_disclosed_amounts_usd: prior_disclosed_amounts.clone(),
                    lagged_assets_usd,
                    mkt_cap_usd,
                });
                if !fn_res.focus_topics.is_empty() {
                    report.footnote_evaluated += 1;
                    if fn_res.duplicate_suppressed {
                        report.duplicate_or_repeated_count += 1;
                    }
                    if fn_res.requires_manual_review {
                        report.manual_review_required_count += 1;
                    }
                    report.findings.push(BaselineDocumentFinding {
                        key: doc.key.clone(),
                        issuer_id: issuer_id.clone(),
                        ticker: ticker.clone(),
                        form: doc.form.clone(),
                        usable_at: doc.usable_at,
                        family: "footnotes".into(),
                        signal: fn_res.numeric_baseline_signal,
                        quarantined: false,
                        repeated_or_duplicate: fn_res.duplicate_suppressed,
                        abstained: fn_res.numeric_baseline_signal.is_none(),
                        requires_manual_review: fn_res.requires_manual_review,
                        summary: format!(
                            "topics={} changed={:.2} removed_para={}",
                            fn_res.focus_topics.join(","),
                            fn_res.changed_token_fraction,
                            fn_res.removed_paragraphs_count
                        ),
                        security_targets: security_targets.clone(),
                    });
                    prior_release_hashes.push(fn_res.comparator_hash);
                    if let Some(res_amt) = fn_res.current_reserve_usd {
                        prior_disclosed_amounts.push(res_amt);
                    }
                }
                let compact_notes = extract_footnote_sections(&raw_text)
                    .into_values()
                    .map(|(_, body)| body)
                    .collect::<Vec<_>>()
                    .join("\nItem 4.\n");
                prior_10q_k.push((doc.usable_at, base_form.clone(), compact_notes));
                prior_10q_k.retain(|(u, _, _)| doc.usable_at - *u <= 450 * 86400);
            }

            // 3. Earnings baseline (Section 4B) on 8-K 2.02 / 10-Q / 10-K
            let rel = parse_earnings_release_8k(&raw_text);
            if doc.items.iter().any(|i| i == "2.02")
                || rel.has_item_2_02
                || rel.has_exhibit_99_1
                || base_form == "10-Q"
                || base_form == "10-K"
            {
                let mut quarters = facts_json
                    .as_ref()
                    .map(|fj| parse_companyfacts_gaap_eps(fj, doc.usable_at))
                    .unwrap_or_default();
                for split in &all_splits {
                    let known = split.known_at.unwrap_or(split.effective_at);
                    if known <= doc.usable_at
                        && split.effective_at <= doc.usable_at
                        && (split.issuer_or_ticker == issuer_id
                            || security_targets
                                .iter()
                                .any(|(sid, tkr)| split.issuer_or_ticker == *sid || split.issuer_or_ticker == *tkr))
                    {
                        if let Some(ratio) = split_ratio_from_action(split) {
                            for q in &mut quarters {
                                if q.filed_at < split.effective_at {
                                    q.split_factor_to_decision /= ratio;
                                }
                            }
                        }
                    }
                }
                let earn = compute_earnings_baseline(&EarningsBaselineInput {
                    issuer_id: issuer_id.clone(),
                    ticker: ticker.clone(),
                    as_of: doc.usable_at,
                    release_at: doc.usable_at,
                    shares_outstanding: None,
                    shares_known_at: None,
                    raw_8k_text: Some(raw_text),
                    quarters,
                    bars: Vec::new(),
                });
                if earn.sue.is_some() || rel.has_item_2_02 || rel.guidance_change.is_some() {
                    report.earnings_evaluated += 1;
                    if earn.signal.is_none() {
                        report.abstained_count += 1;
                    }
                    report.findings.push(BaselineDocumentFinding {
                        key: doc.key.clone(),
                        issuer_id: issuer_id.clone(),
                        ticker: ticker.clone(),
                        form: doc.form.clone(),
                        usable_at: doc.usable_at,
                        family: "earnings".into(),
                        signal: earn.signal,
                        quarantined: false,
                        repeated_or_duplicate: false,
                        abstained: earn.signal.is_none(),
                        requires_manual_review: false,
                        summary: format!(
                            "sue={} guidance={:?}",
                            earn.sue
                                .as_ref()
                                .map(|s| format!("{:.2}", s.sue))
                                .unwrap_or_else(|| "missing".into()),
                            earn.guidance_change
                        ),
                        security_targets,
                    });
                }
            }
        }
    }

    Ok(report)
}

/// Look up causal `mkt_cap_usd` from stored `features(family='market')` strictly at `last_input_at <= as_of`.
fn causal_workspace_mkt_cap(
    c: &rusqlite::Connection,
    issuer_id: &str,
    ticker: &str,
    as_of: i64,
) -> Option<f64> {
    let mut stmt = c
        .prepare(
            "SELECT values_json, missing_json FROM features
             WHERE (security_id=?1 OR ticker=?2) AND family='market' AND last_input_at<=?3
             ORDER BY last_input_at DESC LIMIT 1",
        )
        .ok()?;
    let (v_raw, m_raw): (String, String) = stmt
        .query_row(rusqlite::params![issuer_id, ticker, as_of], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok()?;
    let v: Value = serde_json::from_str(&v_raw).ok()?;
    let m: Value = serde_json::from_str(&m_raw).ok()?;
    if m["mkt_cap_usd"] == true {
        return None;
    }
    v["mkt_cap_usd"].as_f64().filter(|&x| x.is_finite() && x > 0.0)
}

/// Extract latest causally filed GAAP `Assets` (USD) from SEC Company Facts JSON at `filed <= as_of`.
fn parse_companyfacts_assets(company_facts: &Value, as_of: i64) -> Option<f64> {
    let arr = company_facts["facts"]["us-gaap"]["Assets"]["units"]["USD"].as_array()?;
    let mut best: Option<(i64, String, f64)> = None;
    for item in arr {
        let Some(val) = item["val"].as_f64().filter(|&x| x.is_finite() && x > 0.0) else {
            continue;
        };
        let Some(filed_str) = item["filed"].as_str() else {
            continue;
        };
        let Some(filed_at) = parse_filed_timestamp(filed_str) else {
            continue;
        };
        if filed_at > as_of {
            continue;
        }
        let end_str = item["end"].as_str().unwrap_or("");
        let replace = match &best {
            None => true,
            Some((bf, be, _)) => end_str > be.as_str() || (end_str == be.as_str() && filed_at > *bf),
        };
        if replace {
            best = Some((filed_at, end_str.to_string(), val));
        }
    }
    best.map(|(_, _, v)| v)
}

/// Persist baseline study outputs into the isolated `features` table strictly
/// keyed by `(security_id, decision_at, horizon, family, model_version)` with
/// `last_input_at = usable_at <= decision_at`. Never sets `verified = true`
/// and never writes to Alpaca Paper tables.
pub fn persist_workspace_baselines(c: &rusqlite::Connection, as_of: i64) -> R<BaselineStudyReport> {
    let report = evaluate_workspace(c, as_of)?;
    for f in &report.findings {
        let fam_key = match f.family.as_str() {
            "legal" => "baseline_litigation",
            "footnotes" => "baseline_footnotes",
            "earnings" => "baseline_earnings",
            _ => continue,
        };
        let model_key = match f.family.as_str() {
            "legal" => "litigation_baseline",
            "footnotes" => "footnotes_baseline",
            "earnings" => "earnings_sue",
            _ => continue,
        };
        let targets: Vec<(String, String)> = if f.security_targets.is_empty() {
            vec![(f.issuer_id.clone(), f.ticker.clone())]
        } else {
            f.security_targets.clone()
        };
        for (sec_id, tkr) in targets {
            crate::archive_schema::upsert_feature(
                c,
                &sec_id,
                &tkr,
                f.usable_at,
                3,
                fam_key,
                "baseline-feb2027/v1",
                f.usable_at,
                &json!({
                    "model_key": model_key,
                    "score": f.signal,
                    "quarantined": f.quarantined,
                    "repeated_or_duplicate": f.repeated_or_duplicate,
                    "abstained": f.abstained,
                    "requires_manual_review": f.requires_manual_review,
                    "source_key": f.key,
                }),
                &json!({
                    "score": f.signal.is_none(),
                }),
            )?;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section4a_litigation_tracks_posture_novelty_quarantine_and_abstention() {
        let adverse_doc = "<SEC-DOCUMENT>0000000001-27-000001\n<DOCUMENT>\n<TYPE>8-K\n<TEXT>\n\
            <p>Item 1.01 Entry into a Material Definitive Agreement. Item 2.04 Triggering Events.</p>\
            <p>Acme Corp (ACME) disclosed a judgment against ACME of $25 million in a patent lawsuit, triggering a cross-default under its credit facility.</p>\
            </TEXT></DOCUMENT></SEC-DOCUMENT>";
        let res = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["1.01".into(), "2.04".into()],
            document_key: "0000000001/0000000001-27-000001".into(),
            document_hash: "h1".into(),
            usable_at: 1_796_000_000,
            raw_text: adverse_doc.into(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: Some(50_000_000.0),
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: Some(-0.015),
            concurrent_earnings: false,
        });
        assert!(res.qualifies_scope);
        assert!(res.entity_resolved);
        assert!(res.operative);
        assert_eq!(res.posture, "judgment");
        assert_eq!(res.beneficiary, "counterparty");
        assert!(res.debt_covenant_terms.contains(&"cross-default".to_string()));
        assert_eq!(res.exposure_max_usd, Some(25_000_000.0));
        assert!((res.exposure_to_mkt_cap.unwrap() - 0.05).abs() < 1e-6);
        assert!(res.signal.unwrap() < -0.5);

        // Repeated boilerplate earns zero novelty credit (recycled 10-Q Risk Factor / Legal Proceedings and exact 8-K hash dup)
        let prior_10q_lit = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "10-Q".into(),
            items: vec![],
            document_key: "0000000001/0000000001-27-000001b".into(),
            document_hash: "h1b".into(),
            usable_at: 1_796_200_000,
            raw_text: "<SEC-DOCUMENT>0000000001-27-000001b\n<DOCUMENT>\n<TYPE>10-Q\n<TEXT>\n\
                <p>Part II Item 1. Legal Proceedings.</p>\n\
                <p>Acme Corp (ACME) disclosed a judgment against ACME of $25 million in a patent lawsuit, triggering a cross-default under its credit facility and potential covenant remedies.</p>\n\
                </TEXT></DOCUMENT></SEC-DOCUMENT>"
                .into(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: Some(50_000_000.0),
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(prior_10q_lit.qualifies_scope);

        let repeated = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "10-Q".into(),
            items: vec![],
            document_key: "0000000001/0000000001-27-000002".into(),
            document_hash: "h2".into(),
            usable_at: 1_796_500_000,
            raw_text: "<SEC-DOCUMENT>0000000001-27-000002\n<DOCUMENT>\n<TYPE>10-Q\n<TEXT>\n\
                <p>Part II Item 1. Legal Proceedings.</p>\n\
                <p>Risk Factor: Acme Corp (ACME) disclosed a judgment against ACME of $25 million in a patent lawsuit, triggering a cross-default under its credit facility and potential covenant remedies.</p>\n\
                </TEXT></DOCUMENT></SEC-DOCUMENT>"
                .into(),
            prior_texts: vec![PriorDisclosure {
                key: "0000000001/0000000001-27-000001b".into(),
                usable_at: 1_796_200_000,
                text: prior_10q_lit.matched_span.clone().unwrap(),
                exposure_max_usd: Some(25_000_000.0),
                comparator_hash: Some(prior_10q_lit.comparator_hash.clone()),
            }],
            prior_exposure_max_usd: Some(25_000_000.0),
            cash_usd: Some(50_000_000.0),
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(repeated.repeated_risk_factor);
        assert_eq!(repeated.novelty_score, 0.0);
        assert_eq!(repeated.signal, None);

        let repeated_exact = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["1.01".into(), "2.04".into()],
            document_key: "0000000001/0000000001-27-000003".into(),
            document_hash: "h2b".into(),
            usable_at: 1_796_500_100,
            raw_text: adverse_doc.into(),
            prior_texts: vec![PriorDisclosure {
                key: "0000000001/0000000001-27-000001".into(),
                usable_at: 1_796_000_000,
                text: res.matched_span.clone().unwrap(),
                exposure_max_usd: Some(25_000_000.0),
                comparator_hash: Some(res.comparator_hash.clone()),
            }],
            prior_exposure_max_usd: Some(25_000_000.0),
            cash_usd: Some(50_000_000.0),
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(repeated_exact.repeated_risk_factor);
        assert_eq!(repeated_exact.novelty_score, 0.0);
        assert_eq!(repeated_exact.signal, None);

        // Pending appeal + unresolved insurance coverage + complaint demand abstain -> vol only
        let appeal_doc = "Item 8.01 Other Events. ACME filed a notice of appeal; insurer disputes coverage under a reservation of rights for $10 million insurance recovery. Complaint seeks $40 million.";
        let abst = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["8.01".into()],
            document_key: "k3".into(),
            document_hash: "h3".into(),
            usable_at: 1_796_600_000,
            raw_text: appeal_doc.into(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: None,
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(abst.pending_appeal && abst.unresolved_coverage);
        assert_eq!(abst.insurance_or_recovery_usd, Some(10_000_000.0));
        assert!(abst.volatility_only && abst.abstained && abst.signal.is_none());

        // Ambiguous entity without identifier or alias link quarantines
        let ambig = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["8.01".into()],
            document_key: "k4".into(),
            document_hash: "h4".into(),
            usable_at: 1_796_600_100,
            raw_text: "Item 8.01. An unidentified entity settled a claim for $5 million.".into(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: None,
            mkt_cap_usd: None,
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(!ambig.entity_resolved);
        assert!(ambig.quarantined_reason.is_some() && ambig.signal.is_none());
    }

    #[test]
    fn section4c_footnote_worked_example_and_duplicate_removal_rules() {
        let prior = "Note 9. Loss Contingencies\n\
            The Company believes a loss is reasonably possible and recorded a litigation accrual of $3 million as of prior quarter.\n\
            Note 9 includes pending environmental indemnity review that remained unresolved in prior filings.\n\
            Accrual | Q3 | USD M | 3.0";
        let current = "Note 9. Loss Contingencies\n\
            The Company determined a loss is probable and increased its litigation accrual to $11 million.\n\
            Accrual | Q4 | USD M | 11.0";

        let res = evaluate_footnote_baseline(&FootnoteBaselineInput {
            issuer_id: "ISS-1".into(),
            ticker: "FICTA".into(),
            form: "10-Q".into(),
            period_end: Some("2026-12-31".into()),
            usable_at: 1_796_100_000,
            current_text: current.into(),
            prior_comparable_text: Some(prior.into()),
            prior_year_text: None,
            prior_release_hashes: vec![],
            prior_disclosed_amounts_usd: vec![],
            lagged_assets_usd: Some(800_000_000.0),
            mkt_cap_usd: Some(400_000_000.0),
        });
        assert!(res.focus_topics.contains(&"loss_contingencies".to_string()));
        assert_eq!(res.prior_reserve_usd, Some(3_000_000.0));
        assert_eq!(res.current_reserve_usd, Some(11_000_000.0));
        assert_eq!(res.reserve_change_usd, Some(8_000_000.0));
        assert!((res.accrual_change_over_mkt_cap.unwrap() - 0.02).abs() < 1e-9);
        assert!((res.reserve_change_over_lagged_assets.unwrap() - 0.01).abs() < 1e-9);
        assert!(res.wording_shifts.contains(&"reasonably_possible->probable".to_string()));
        assert!(res.requires_manual_review);
        assert!(res.removed_paragraphs_count >= 1);
        assert!(!res.duplicate_suppressed);
        assert!(res.numeric_baseline_signal.unwrap() < -0.4);

        // Duplicate suppression if the $11M amount appeared in an earlier release
        let dup = evaluate_footnote_baseline(&FootnoteBaselineInput {
            issuer_id: "ISS-1".into(),
            ticker: "FICTA".into(),
            form: "10-Q".into(),
            period_end: Some("2026-12-31".into()),
            usable_at: 1_796_100_000,
            current_text: current.into(),
            prior_comparable_text: Some(prior.into()),
            prior_year_text: None,
            prior_release_hashes: vec![],
            prior_disclosed_amounts_usd: vec![11_000_000.0],
            lagged_assets_usd: Some(800_000_000.0),
            mkt_cap_usd: Some(400_000_000.0),
        });
        assert!(dup.duplicate_suppressed);
        assert_eq!(dup.numeric_baseline_signal, None);
    }

    #[test]
    fn section4b_small_cap_seasonal_sue_requires_eight_prior_diffs_and_no_ytd_leak() {
        let sc_in = small_cap_membership(
            Some(40_000_000.0),
            Some(1_796_000_000),
            Some(15.0),
            Some(1_796_000_000),
            1_796_000_100,
        );
        assert_eq!(sc_in.mkt_cap_usd, Some(600_000_000.0));
        assert!(sc_in.eligible_small_cap);

        let sc_future = small_cap_membership(
            Some(40_000_000.0),
            Some(1_796_000_200), // future shares count must be ignored
            Some(15.0),
            Some(1_796_000_000),
            1_796_000_100,
        );
        assert!(!sc_future.eligible_small_cap);
        assert_eq!(sc_future.mkt_cap_usd, None);

        // Build 13 quarterly GAAP EPS observations (yielding 9 seasonal diffs -> 8 prior + current)
        let mut quarters = Vec::new();
        let base_year = 2023;
        for idx in 0..13 {
            let y = base_year + (idx / 4);
            let q = (idx % 4) + 1;
            let (m, d) = match q {
                1 => (3, 31),
                2 => (6, 30),
                3 => (9, 30),
                _ => (12, 31),
            };
            let end = NaiveDate::from_ymd_opt(y, m, d).unwrap();
            let start = end - chrono::Duration::days(89);
            let filed_at = end
                .succ_opt()
                .unwrap()
                .and_hms_opt(21, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp()
                + 30 * 86400;
            // Nonzero variation across the 8 prior seasonal diffs, then big positive surprise on idx == 12
            let eps = if idx < 12 {
                let jitter = [0.00, 0.01, -0.01, 0.02, 0.02, -0.02, 0.03, -0.01, 0.01, -0.03, 0.02, -0.01][idx as usize];
                0.50 + (idx / 4) as f64 * 0.05 + jitter + if idx % 2 == 0 { 0.02 } else { -0.01 }
            } else {
                0.95
            };
            quarters.push(QuarterlyEpsRecord {
                period_end: end.to_string(),
                period_start: Some(start.to_string()),
                filed_at,
                eps_diluted_gaap: eps,
                is_gaap: true,
                is_standalone_quarter: true,
                split_factor_to_decision: 1.0,
                revenue_actual: None,
            });
        }
        // Inject a YTD 9-month value and a non-GAAP record that MUST be ignored
        quarters.push(QuarterlyEpsRecord {
            period_end: "2026-03-31".into(),
            period_start: Some("2025-07-01".into()), // 273 days YTD
            filed_at: 1_770_000_000,
            eps_diluted_gaap: 9.99,
            is_gaap: true,
            is_standalone_quarter: true,
            split_factor_to_decision: 1.0,
            revenue_actual: None,
        });
        quarters.push(QuarterlyEpsRecord {
            period_end: "2026-03-31".into(),
            period_start: Some("2026-01-01".into()),
            filed_at: 1_770_000_000,
            eps_diluted_gaap: -9.99,
            is_gaap: false,
            is_standalone_quarter: true,
            split_factor_to_decision: 1.0,
            revenue_actual: None,
        });

        let as_of = quarters[12].filed_at + 10;
        let sue = compute_seasonal_sue(&quarters, as_of).unwrap();
        assert_eq!(sue.prior_diff_count, 8);
        assert!(sue.sue > 2.0);
        assert!(sue.signal > 0.5);

        // Before the 13th quarter is filed, we only have 8 seasonal diffs (7 prior) -> missing stays None
        assert!(compute_seasonal_sue(&quarters, quarters[12].filed_at - 1).is_none());
    }

    #[test]
    fn section4_fixes_prevent_false_matches_truncation_and_malformed_facts() {
        // 1. XBRL taxonomy filtering & unclosed '<' / self-closing <ix:header/> preservation
        let sub = b"<SEC-DOCUMENT>0001\n\
            <DOCUMENT><TYPE>EX-101.LAB<FILENAME>labels.xml<TEXT><label>Loss Contingencies Legal Proceedings</label></TEXT></DOCUMENT>\n\
            <DOCUMENT><TYPE>8-K<TEXT><ix:header/><p>Damages &lt; $11M. and <td>$</td><td>12.5 million</td> accrued.</p></TEXT></DOCUMENT>\n\
            </SEC-DOCUMENT>";
        let parts = parse_sec_submission(sub);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].doc_type, "8-K");
        assert!(clean_sec_markup("Exposure < $5 million remains possible.").contains("$5 million"));
        assert_eq!(
            extract_dollar_amounts_usd("Accrued $11M. and $ | 12.5 million."),
            vec![11_000_000.0, 12_500_000.0]
        );

        // 2. Word-boundary party resolution prevents false ticker ("F") and short CIK ("10") matches
        let unrelated = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000010:common".into(),
            ticker: "F".into(),
            cik: "0000000010".into(),
            issuer_name: "Ford Motor Co".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["1.01".into()],
            document_key: "k_f".into(),
            document_hash: "hf".into(),
            usable_at: 1_796_000_000,
            raw_text: "<p>Item 1.01. An unidentified entity entered an agreement of 10 years in order to satisfy covenant obligations for $5 million.</p>".into(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: None,
            mkt_cap_usd: None,
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(!unrelated.entity_resolved);
        assert_ne!(unrelated.posture, "partial_ruling");

        // 3. Long (>600 char) disclosure repetition detection preserves full_span novelty comparison
        let long_body = format!(
            "<p>Item 8.01 Other Events.</p><p>ACME disclosed a $15 million settlement against ACME. {}</p>",
            "Background litigation details repeated verbatim across filings. ".repeat(18)
        );
        let first_long = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "8-K".into(),
            items: vec!["8.01".into()],
            document_key: "kl1".into(),
            document_hash: "hl1".into(),
            usable_at: 1_796_000_000,
            raw_text: long_body.clone(),
            prior_texts: vec![],
            prior_exposure_max_usd: None,
            cash_usd: None,
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(first_long.full_span.len() > 600);
        let repeat_long = evaluate_litigation_baseline(&LitigationBaselineInput {
            issuer_id: "0000000001:common".into(),
            ticker: "ACME".into(),
            cik: "0000000001".into(),
            issuer_name: "Acme Corp".into(),
            aliases: vec![],
            subsidiaries: vec![],
            form: "10-Q".into(),
            items: vec![],
            document_key: "kl2".into(),
            document_hash: "hl2".into(),
            usable_at: 1_796_100_000,
            raw_text: format!("<p>Part II Item 1. Legal Proceedings.</p><p>Risk Factor: ACME disclosed a $15 million settlement against ACME. {}</p>", "Background litigation details repeated verbatim across filings. ".repeat(18)),
            prior_texts: vec![PriorDisclosure {
                key: "kl1".into(),
                usable_at: 1_796_000_000,
                text: first_long.full_span.clone(),
                exposure_max_usd: first_long.exposure_max_usd,
                comparator_hash: Some(first_long.comparator_hash.clone()),
            }],
            prior_exposure_max_usd: first_long.exposure_max_usd,
            cash_usd: None,
            mkt_cap_usd: Some(500_000_000.0),
            first_tradable_gap: None,
            concurrent_earnings: false,
        });
        assert!(repeat_long.repeated_risk_factor);
        assert_eq!(repeat_long.signal, None);

        // 4. Negation guards in wording shifts & reserve extraction + non-GAAP separation + malformed Assets recovery
        let shifts = detect_wording_shifts("loss is remote", "loss is not probable and no accrual recorded");
        assert!(shifts.is_empty());
        assert_eq!(extract_reserve_or_accrual_usd("No accrual was recorded for the $200 million demand."), None);
        let rel = parse_earnings_release_8k("Item 2.02. We report Non-GAAP adjusted EPS of $1.50 and raised guidance.");
        assert!(!rel.mentions_gaap);
        assert!(rel.mentions_non_gaap);
        let assets = parse_companyfacts_assets(
            &json!({
                "facts": {"us-gaap": {"Assets": {"units": {"USD": [
                    {"val": null, "filed": "2026-01-15", "end": "2025-12-31"},
                    {"val": 800000000.0, "filed": "2026-02-01", "end": "2025-12-31"}
                ]}}}}
            }),
            1_796_000_000,
        );
        assert_eq!(assets, Some(800_000_000.0));
    }
}
