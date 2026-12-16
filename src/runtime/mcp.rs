//! Read-only Model Context Protocol (MCP) server & in-process research tool registry.
//! Exposes backtesting, chronology verification, scenario pricing, and research metrics.
//! Contains NO broker, order, preference, network, or evidence-approval tools.
use crate::{
    backtest::{
        run_backtest, verify_chronology, BacktestConfig, BacktestDataset, BacktestReport,
    },
    engine::{research, R},
    pricing::{evaluate_scenario, ScenarioInput},
    store::err,
    App,
};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Write},
    sync::Arc,
};

pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "run_backtest",
            "description": "Run the point-in-time historical replay backtester with Section 8 validation (dual $500 capped vs uncapped ledgers, conversion funnel, walk-forward purged CV, matched random controls, date-block bootstrap CI, concentration, sensitivity, and chronology check). Never touches Alpaca orders or fills.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "string",
                        "enum": ["sample", "workspace", "inline"],
                        "description": "Dataset source: 'sample' (built-in 16-session fictional study), 'workspace' (SQLite research archive), or 'inline' (supply dataset object)."
                    },
                    "dataset": {
                        "type": "object",
                        "description": "Inline BacktestDataset JSON when source is 'inline'."
                    },
                    "config": {
                        "type": "object",
                        "description": "Optional BacktestConfig overrides (cap_cents, budget_pct as a fraction such as 0.02 for 2%, reserve_cents, max_open_positions, hold_sessions, random_controls, bootstrap_iters, approval_delay_secs, spread_multiplier, research_expense_cents, fee_cents_per_contract, feed_filter)."
                    }
                }
            }
        },
        {
            "name": "verify_backtest_chronology",
            "description": "Verify Section 8 point-in-time prefix invariance by comparing replay outputs up to cutoff T against the full dataset containing post-cutoff events, revisions, and outcomes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "string",
                        "enum": ["sample", "workspace", "inline"]
                    },
                    "dataset": { "type": "object" },
                    "cutoff": {
                        "type": "integer",
                        "description": "Optional UTC Unix seconds cutoff timestamp."
                    }
                }
            }
        },
        {
            "name": "list_backtest_runs",
            "description": "List saved historical backtest runs from the isolated SQLite backtest_runs table.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                }
            }
        },
        {
            "name": "get_backtest_run",
            "description": "Fetch full saved backtest report details and simulated research trades by run_id.",
            "inputSchema": {
                "type": "object",
                "required": ["run_id"],
                "properties": {
                    "run_id": { "type": "string" }
                }
            }
        },
        {
            "name": "price_option_scenario",
            "description": "Run the American CRR binomial option calculator, invert implied volatility from midpoint if entry_iv is omitted, and compute exit scenarios (IV held, -10 vol point crush, doubled-spread stress, zero-bid worst case).",
            "inputSchema": {
                "type": "object",
                "required": ["right", "entry_spot", "exit_spot", "strike", "entry_days", "exit_days", "entry_bid", "entry_ask"],
                "properties": {
                    "right": { "type": "string", "enum": ["put", "call"] },
                    "entry_spot": { "type": "number" },
                    "exit_spot": { "type": "number" },
                    "strike": { "type": "number" },
                    "entry_days": { "type": "integer", "minimum": 1 },
                    "exit_days": { "type": "integer", "minimum": 0 },
                    "entry_bid": { "type": "number" },
                    "entry_ask": { "type": "number" },
                    "entry_iv": { "type": "number" },
                    "rate": { "type": "number" },
                    "iv_shock": { "type": "number" },
                    "spread_multiplier": { "type": "number" },
                    "fees_cents": { "type": "integer" }
                }
            }
        },
        {
            "name": "read_wandb_skill",
            "description": "Read bundled W&B guidance only. Omit document to list IDs. Pass an exact returned ID and optional character offset to read a page. No filesystem, code execution or API access.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "document": {"type":"string"},
                    "offset": {"type":"integer", "minimum":0}
                },
                "additionalProperties": false
            }
        },
        {
            "name": "get_research_summary",
            "description": "Read current cross-sectional Spearman IC, top-minus-bottom spreads, and observation counts from the research ledger.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "as_of": { "type": "integer" }
                }
            }
        },
        {
            "name": "get_credit_summary",
            "description": "Read archived credit spreads, corporate bond breadth and Treasury futures positioning known by a Unix cutoff. Market context only.",
            "inputSchema": {
                "type": "object",
                "properties": {"as_of": {"type":"integer"}},
                "additionalProperties": false
            }
        },
        {
            "name": "get_quote_capture_summary",
            "description": "Read prospective quote capture quantification strictly separated by feed (OPRA vs indicative), including timestamp freshness, IEX skew, quality rejections, and how many contracts fit the $10 budget (ask <= $0.09).",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "run_baseline_audit",
            "description": "Read-only Section 4A/4B/4C evaluation of Litigation, Financial Statement Footnotes, and Earnings SUE baselines across archived SEC documents up to as_of. Never verifies filings or touches Alpaca Paper.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "as_of": { "type": "integer" }
                }
            }
        }
    ])
}

pub fn tool_definitions_for_ollama() -> Value {
    let defs = tool_definitions();
    let tools: Vec<Value> = defs
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t["name"],
                    "description": t["description"],
                    "parameters": t["inputSchema"]
                }
            })
        })
        .collect();
    Value::Array(tools)
}

fn resolve_dataset(app: &App, args: &Value) -> R<BacktestDataset> {
    let source = args["source"].as_str().unwrap_or("sample");
    match source {
        "sample" => Ok(BacktestDataset::example()),
        "workspace" => {
            let t = app.time()?;
            app.db()?.workspace_backtest_dataset(t)
        }
        "inline" => {
            let ds: BacktestDataset =
                serde_json::from_value(args["dataset"].clone()).map_err(err)?;
            ds.validate()?;
            Ok(ds)
        }
        _ => Err("Use source 'sample', 'workspace', or 'inline'".into()),
    }
}

fn parse_config(args: &Value) -> R<BacktestConfig> {
    let mut cfg = BacktestConfig::default();
    if let Some(obj) = args.get("config").and_then(Value::as_object) {
        let mut merged = serde_json::to_value(&cfg).map_err(err)?;
        if let Some(m) = merged.as_object_mut() {
            for (k, v) in obj {
                m.insert(k.clone(), v.clone());
            }
        }
        cfg = serde_json::from_value(merged).map_err(err)?;
    }
    cfg.validate()?;
    Ok(cfg)
}

pub fn compact_report(report: &BacktestReport) -> Value {
    let trim_ledger = |l: &crate::backtest::PortfolioLedgerSummary| {
        json!({
            "label": l.label,
            "capped": l.capped,
            "starting_cash_cents": l.starting_cash_cents,
            "ending_cash_cents": l.ending_cash_cents,
            "ending_equity_cents": l.ending_equity_cents,
            "gross_pnl_cents": l.gross_pnl_cents,
            "net_pnl_cents": l.net_pnl_cents,
            "total_return_pct": l.total_return_pct,
            "total_fees_cents": l.total_fees_cents,
            "total_premium_deployed_cents": l.total_premium_deployed_cents,
            "premium_loss_cents": l.premium_loss_cents,
            "max_drawdown_cents": l.max_drawdown_cents,
            "max_drawdown_pct": l.max_drawdown_pct,
            "idle_cash_pct": l.idle_cash_pct,
            "trade_count": l.trade_count,
            "wins": l.wins,
            "losses": l.losses,
            "win_rate": l.win_rate,
            "profit_factor": l.profit_factor,
            "sharpe_per_trade": l.sharpe_per_trade,
            "funnel": l.funnel,
            "trades_sample": l.trades.iter().take(40).collect::<Vec<_>>(),
            "trades_truncated": l.trades.len() > 40
        })
    };
    json!({
        "id": report.id,
        "dataset_name": report.dataset_name,
        "created_at": report.created_at,
        "eval_cutoff": report.eval_cutoff,
        "resolved_decisions": report.resolved_decisions,
        "quarantined_events": report.quarantined_events,
        "underlying_research": report.underlying_research,
        "model_comparison": report.model_comparison,
        "horizon_10_comparison": report.horizon_10_comparison,
        "capped_ledger": trim_ledger(&report.capped_ledger),
        "uncapped_ledger": trim_ledger(&report.uncapped_ledger),
        "walk_forward": report.walk_forward,
        "random_controls": report.random_controls,
        "bootstrap": report.bootstrap,
        "concentration_capped": report.concentration_capped,
        "concentration_uncapped": report.concentration_uncapped,
        "sensitivity": report.sensitivity,
        "chronology": report.chronology,
        "research_expense_cents": report.research_expense_cents,
        "combined_capped_net_cents": report.combined_capped_net_cents,
        "combined_uncapped_net_cents": report.combined_uncapped_net_cents,
        "warnings": report.warnings
    })
}

pub fn call_tool(app: &App, name: &str, args: &Value) -> R<Value> {
    match name {
        "read_wandb_skill" => crate::experiment::read_skill(args),
        "run_backtest" => {
            let ds = resolve_dataset(app, args)?;
            let mut cfg = parse_config(args)?;
            if !app.demo {
                cfg.variants_tried = app.db()?.variants_tried()?.max(1);
            }
            let report = run_backtest(&ds, &cfg)?;
            Ok(compact_report(&report))
        }
        "verify_backtest_chronology" => {
            let ds = resolve_dataset(app, args)?;
            let cfg = parse_config(args)?;
            let cutoff = args["cutoff"].as_i64();
            let chk = verify_chronology(&ds, &cfg, cutoff)?;
            serde_json::to_value(chk).map_err(err)
        }
        "list_backtest_runs" => {
            let limit = args["limit"].as_u64().unwrap_or(10) as usize;
            let runs = app.db()?.list_backtest_runs(limit)?;
            Ok(json!({ "runs": runs }))
        }
        "get_backtest_run" => {
            let id = args["run_id"].as_str().ok_or("Missing run_id")?;
            let Some(report) = app.db()?.get_backtest_run(id)? else {
                return Err(format!("Backtest run {id} not found"));
            };
            Ok(compact_report(&report))
        }
        "price_option_scenario" => {
            let input: ScenarioInput = serde_json::from_value(args.clone()).map_err(err)?;
            let out = evaluate_scenario(&input)?;
            serde_json::to_value(out).map_err(err)
        }
        "get_research_summary" => {
            let t = args["as_of"].as_i64().unwrap_or(app.time()?);
            let db = app.db()?;
            let data = db.data()?;
            let latest_backtest = db.latest_backtest_summary()?;
            Ok(json!({
                "as_of": t,
                "sample_only": app.demo,
                "research": research(&data, t),
                "latest_backtest": latest_backtest,
                "boundary": "Read-only research summary. No broker or order tools exposed."
            }))
        }
        "get_credit_summary" => {
            let t = match args.get("as_of") {
                Some(v) => v.as_i64().ok_or("Expected Unix seconds")?,
                None => app.time()?,
            };
            crate::credit::summary(&app.db()?.conn, t)
        }
        "get_quote_capture_summary" => {
            let db = app.db()?;
            crate::screen::report(&db.conn)
        }
        "run_baseline_audit" => {
            let t = args["as_of"].as_i64().unwrap_or(app.time()?);
            let db = app.db()?;
            let rep = crate::baselines::evaluate_workspace(&db.conn, t)?;
            serde_json::to_value(rep).map_err(err)
        }
        _ => Err(format!("Unknown read-only MCP tool: {name}")),
    }
}

fn read_resource(app: &App, uri: &str) -> R<Value> {
    match uri {
        "deepgreen://backtest/latest" => {
            let db = app.db()?;
            let latest = db.latest_backtest_summary()?;
            let payload = match latest {
                Some(s) => s,
                None => json!({"note": "No saved backtest runs yet. Call run_backtest with source='sample' or 'workspace'."}),
            };
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&payload).map_err(err)?
                }]
            }))
        }
        "deepgreen://research/summary" => {
            let res = call_tool(app, "get_research_summary", &json!({}))?;
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&res).map_err(err)?
                }]
            }))
        }
        "deepgreen://capture/summary" => {
            let res = call_tool(app, "get_quote_capture_summary", &json!({}))?;
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&res).map_err(err)?
                }]
            }))
        }
        "deepgreen://implementation-notes/boundaries" => {
            let text = "DeepGreen Research Boundaries: (1) Three distinct result sets: Underlying, Contract study (uncapped & capped), and Alpaca Paper. (2) Historical simulated fills never enter Alpaca order or fill tables. (3) Local research agent & MCP server have zero broker, order, preference, or approval tools.";
            Ok(json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/plain",
                    "text": text
                }]
            }))
        }
        _ => Err(format!("Unknown MCP resource: {uri}")),
    }
}

pub fn handle_jsonrpc(app: &App, req: &Value) -> Option<Value> {
    let method = req["method"].as_str().unwrap_or("");
    let id = req.get("id").cloned();
    // Notifications without an id require no JSON-RPC response
    if id.is_none() || id.as_ref().is_some_and(Value::is_null) {
        return None;
    }
    let id = id.unwrap();
    let params = &req["params"];
    let result: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": { "subscribe": false, "listChanged": false }
            },
            "serverInfo": {
                "name": "DeepGreen-Research-MCP",
                "version": env!("CARGO_PKG_VERSION")
            },
            "instructions": "Read-only research, historical backtest, and option scenario server. Never places orders or modifies broker state."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            let args = params.get("arguments").unwrap_or(&Value::Null);
            match call_tool(app, name, args) {
                Ok(v) => Ok(json!({
                    "content": [{ "type": "text", "text": v.to_string() }],
                    "structuredContent": v,
                    "isError": false
                })),
                Err(e) => Ok(json!({
                    "content": [{ "type": "text", "text": e }],
                    "isError": true
                })),
            }
        }
        "resources/list" => Ok(json!({
            "resources": [
                {
                    "uri": "deepgreen://backtest/latest",
                    "name": "Latest Backtest Summary",
                    "mimeType": "application/json"
                },
                {
                    "uri": "deepgreen://research/summary",
                    "name": "Cross-Sectional Research Summary",
                    "mimeType": "application/json"
                },
                {
                    "uri": "deepgreen://capture/summary",
                    "name": "Prospective Quote Capture & $10 Affordability Summary",
                    "mimeType": "application/json"
                },
                {
                    "uri": "deepgreen://implementation-notes/boundaries",
                    "name": "DeepGreen Research Boundaries",
                    "mimeType": "text/plain"
                }
            ]
        })),
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or("");
            read_resource(app, uri).map_err(|e| (-32602, e))
        }
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({ "jsonrpc": "2.0", "id": id, "result": res }),
        Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
    })
}

pub fn serve_stdio(app: &Arc<App>) -> R<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = line.map_err(err)?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_jsonrpc(app, &req),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32700, "message": format!("Parse error: {e}") }
            })),
        };
        if let Some(r) = resp {
            writeln!(out, "{r}").map_err(err)?;
            out.flush().map_err(err)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn mcp_exposes_only_readonly_tools_and_executes_backtest_and_pricing() {
        let app = App::new(PathBuf::new(), true).unwrap();
        let list = handle_jsonrpc(&app, &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})).unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"run_backtest"));
        assert!(names.contains(&"read_wandb_skill"));
        assert!(names.contains(&"verify_backtest_chronology"));
        assert!(names.contains(&"price_option_scenario"));
        assert!(names.contains(&"get_credit_summary"));
        assert!(call_tool(&app, "get_credit_summary", &json!({"as_of":"bad"})).is_err());
        assert_eq!(call_tool(&app, "get_credit_summary", &json!({})).unwrap()["fresh_feeds"], 0);
        assert!(names.contains(&"get_quote_capture_summary"));
        assert!(names.contains(&"run_baseline_audit"));
        assert!(!names.iter().any(|n| n.contains("order") || n.contains("buy") || n.contains("sell")));

        let cap_res = handle_jsonrpc(
            &app,
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": { "name": "get_quote_capture_summary", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(cap_res["result"]["isError"], false);
        assert_eq!(cap_res["result"]["structuredContent"]["prospective_capture"]["max_ask_cents"], 9);

        let base_res = handle_jsonrpc(
            &app,
            &json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": { "name": "run_baseline_audit", "arguments": {} }
            }),
        )
        .unwrap();
        assert_eq!(base_res["result"]["isError"], false);
        assert_eq!(base_res["result"]["structuredContent"]["documents_scanned"], 0);

        let price_res = handle_jsonrpc(
            &app,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "price_option_scenario",
                    "arguments": {
                        "right": "put",
                        "entry_spot": 10.0,
                        "exit_spot": 9.7,
                        "strike": 10.0,
                        "entry_days": 35,
                        "exit_days": 28,
                        "entry_bid": 0.46,
                        "entry_ask": 0.49,
                        "entry_iv": 0.40,
                        "iv_shock": 0.16
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(price_res["result"]["isError"], false);
        assert!(
            (price_res["result"]["structuredContent"]["exit_iv_crush_theo"]
                .as_f64()
                .unwrap()
                - 0.4215)
                .abs()
                < 0.002
        );

        let bt_res = handle_jsonrpc(
            &app,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "run_backtest",
                    "arguments": {
                        "source": "sample",
                        "config": { "random_controls": 10, "bootstrap_iters": 10 }
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(bt_res["result"]["isError"], false);
        assert_eq!(bt_res["result"]["structuredContent"]["chronology"]["passed"], true);
    }
}
