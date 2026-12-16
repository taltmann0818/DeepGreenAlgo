# AGENTS.md — DeepGreen Research, Backtesting & Engineering Guide

This guide documents how local agents, MCP clients, and human contributors run experiments against the DeepGreen backtesting engine and safely edit the Rust/UI codebase. All behavioral details align with [DeepGreen_Implementation_Notes.md](DeepGreen_Implementation_Notes.md).

---

## 1. Project Background & Architecture

**DeepGreen** (`deepgreen` `0.3.0` in [Cargo.toml](Cargo.toml)) is a local-first Rust workstation for public-company event research, prospective collection & evidence archiving, point-in-time historical backtesting, and Alpaca Paper-only long stock and option execution.

### Core Principles & Boundaries
1. **No External Runtime Dependencies**: SQLite (`rusqlite` bundled), the native `iced` (`0.14`) Apple Liquid Glass workstation GUI (`src/desktop/mod.rs`, `src/desktop/glass.rs`, `src/desktop/views.rs`, vector/icon assets in [ui/](ui/)), and CRR option pricing are compiled into a single executable (`DeepGreen` on macOS Apple Silicon, `DeepGreen.exe` on Windows x64). Only ONNX Runtime (`1.22.1`) and local Ollama (`127.0.0.1:11434`) are loaded externally when used.
2. **Legacy Python Modules Are Isolated**: Directories such as [Components/](Components/), [Models/](Models/), [invocationAML-TFT/](invocationAML-TFT/), and [ml_prediction_processor/](ml_prediction_processor/) are historical references. The Rust binary never imports or executes Python code; it only embeds [Models/Tempus_tft/onnx_bundle/config.yaml](Models/Tempus_tft/onnx_bundle/config.yaml) and loads [Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx](Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx) (verified by byte length `8,530,836` and SHA-256).
3. **Three Strictly Separate Result Ledgers**:
   - **Underlying Research**: Cross-sectional Spearman IC and top-minus-bottom quintile spreads in stock basis points ([src/research/engine.rs](src/research/engine.rs), [src/research/backtest.rs](src/research/backtest.rs)).
   - **Contract Study & Historical Backtest**: Side-by-side `$500`-capped vs. uncapped historical contract simulation stored in isolated SQLite tables (`backtest_runs`, `backtest_trades`, `event_archive`, `quote_archive`).
   - **Alpaca Paper**: Real-time broker-reconciled `orders`, `fills`, `intents`, and `equity_history` ([src/execution/alpaca.rs](src/execution/alpaca.rs)). **Historical simulated fills must never enter Alpaca Paper tables.**
4. **No Live Trading & Read-Only Agent Surface**: There is no live broker endpoint. Paper writes require `DG_ALPACA_PAPER_KEY`, `DG_ALPACA_PAPER_SECRET`, `DG_PAPER_ORDERS=1`, and (for scheduled orders) `DG_PAPER_AUTOMATION=1` plus explicit permission in Settings. Neither the local Ollama agent nor the MCP server has broker, order, preference-mutation, network-fetch, or evidence-approval tools.
5. **MNPI / Public-Data Discipline**: Only use independently collected public data. Never include non-public, employer, or restricted materials in prompts, datasets, or logs.

### Module Map

| File | Responsibility |
|---|---|
| [src/main.rs](src/main.rs) | CLI dispatch (`--self-test`, `--models-check`, `--generate-signals*`, `--enrich-backtest`, `--backtest*`, `--mcp`, `--azure-*`, `--tft-*`, `--from-tft`, `--price`, `--fetch`, `--*-env`), autopilot scheduler, `--headless` loop, isolated in-memory sample workspace, and native desktop UI launch |
| [src/runtime/azure.rs](src/runtime/azure.rs), [sql/azure_ops_schema.sql](sql/azure_ops_schema.sql) | Optional Azure SQL Database (`ops.*`) remote operations telemetry publisher over TLS-encrypted TDS (`tiberius`), incremental watermarks, and schema/views; strictly excludes raw collected filings, documents, quote samples, and raw bars |
| [src/research/signals.rs](src/research/signals.rs), [src/research/alpha.rs](src/research/alpha.rs) | End-to-end multi-model signal generator (Tempus TFT + Kronos-small + Chronos-Bolt-small), causal 27-feature preparation, live connectors (Alpaca, Massive, FRED, CourtListener, SEC, Tradier), beta/sector/SMB neutralization, EWMA idiosyncratic volatility, Black-Litterman + constrained MVO, and Section 6 option pricing |
| [src/models/kronos.rs](src/models/kronos.rs), [src/models/chronos.rs](src/models/chronos.rs), [src/models/safetensors.rs](src/models/safetensors.rs) | Native Rust inference engines for `NeoQuasar/Kronos-small` (+ `Kronos-Tokenizer-base`) and `amazon/chronos-bolt-small` loaded from `.safetensors` |
| [src/research/engine.rs](src/research/engine.rs) | `Row`, `Quote`, `Outcome`, `Batch`, `Book`, deterministic option entry `gate()`, Spearman IC & quintile spread `research()`, 10-symbol `fixtures()` |
| [src/research/baselines.rs](src/research/baselines.rs) | Section 4A litigation/obscure-filing extractor, Section 4B small-cap seasonal SUE & Company Facts GAAP EPS parser, Section 4C footnote materiality diff & duplicate suppression, causal workspace runner (`--baselines-report`) |
| [src/research/calendar.rs](src/research/calendar.rs) | `America/New_York` DST offset math (`et_offset_secs`), NYSE holiday schedule (`is_nyse_holiday`), early-close sessions, `SessionCalendar::target_exit` |
| [src/research/pricing.rs](src/research/pricing.rs) | CRR binomial `american()` tree, arbitrage-checked bisection `implied_vol()`, and Section 6 `evaluate_scenario()` repricer |
| [src/research/backtest.rs](src/research/backtest.rs) | Point-in-time `EventVersion` resolution, `IssuerMapping` renames, `CorporateAction` exclusions, contract selection before affordability, dual capped/uncapped `simulate_ledger()`, purged/embargoed walk-forward CV, matched random controls, date-block bootstrap CIs, concentration, sensitivity grid, `verify_chronology()`, `residualize_cross_section()`, and CLI runner |
| [src/runtime/mcp.rs](src/runtime/mcp.rs) | Read-only MCP JSON-RPC 2.0 stdio server (`--mcp`), shared tool registry (`call_tool`, `tool_definitions_for_ollama`), and read-only MCP resources |
| [src/runtime/store.rs](src/runtime/store.rs) | SQLite WAL store, transactional `save_batch`, isolated backtest/archive tables, `variants_tried` trial counter |
| [src/runtime/ops.rs](src/runtime/ops.rs) | SEC EDGAR / Massive submissions orchestration, JSON file `inbox` scanner, local Ollama `brief()` (`daily`, `research`, and MCP-enabled `backtest` audit) |
| [src/collection/universe.rs](src/collection/universe.rs), [src/collection/ingest.rs](src/collection/ingest.rs), [src/collection/archive.rs](src/collection/archive.rs), [src/collection/archive_schema.rs](src/collection/archive_schema.rs), [src/collection/market.rs](src/collection/market.rs) | Watchlist CIK resolution, complete SEC submission archiving, manual passage review queue, session quote/option sampling, and daily backups |
| [src/execution/alpaca.rs](src/execution/alpaca.rs) | Paper-only REST client via piped headers to system `curl`, reconciliation, and `plan()` / `run_order()` |
| [src/execution/equity.rs](src/execution/equity.rs), [src/execution/risk.rs](src/execution/risk.rs), [src/execution/screen.rs](src/execution/screen.rs) | Long-only stock sizing, shared paper risk parameters, per-feed selection and rejection reports |
| [src/execution/health.rs](src/execution/health.rs), [src/execution/notifications.rs](src/execution/notifications.rs) | Read-only scheduler health checks, local alert journal and desktop delivery |
| [src/models/tft.rs](src/models/tft.rs), [src/models/forecast.rs](src/models/forecast.rs) | Native ONNX TFT graph runner (`ort` dynamic load) and legacy panel converter (`--from-tft`) |
| [src/runtime/environment.rs](src/runtime/environment.rs), [src/collection/sources.rs](src/collection/sources.rs) | Explicit `.env` allowlist loader, `strip_env()` child scrubber, and read-only `--fetch` connector |
| [src/desktop/mod.rs](src/desktop/mod.rs), [src/desktop/glass.rs](src/desktop/glass.rs), [src/desktop/views.rs](src/desktop/views.rs), [ui/](ui/) | Native cross-platform `iced` (`0.14`) Apple Liquid Glass desktop UI, spring/drag physics, native `rfd` open/save file dialogs, all 9 tabs (including **Backtest** and **Local agent**), and vector/icon assets (`logo.svg`, `icon_64.rgba`, `deepgreen.ico`) |
| [src/tests/](src/tests/), [tests/dotenv.rs](tests/dotenv.rs), [tests/paper_health.rs](tests/paper_health.rs) | Offline unit/integration test suite with simulated broker transport and `.env` isolation checks |

---

## 2. How to Run Backtest Experiments

### A. Read-Only MCP Server (Recommended for Local Agents)

Launch the stdio JSON-RPC 2.0 server against either the default workspace or an isolated study directory:

```bash
./DeepGreen --mcp --data "$HOME/DeepGreenStudy"
```

#### Exposed MCP Tools (Read-Only)
1. **`run_backtest`**
   - **Inputs**:
     - `source`: `"sample"` (built-in 16-session, 12-issuer study with versioned filings, withdrawals, ticker rename, corporate action, and `$0.09` vs `$0.49` contracts), `"workspace"` (loads `obs`, `labels`, `event_archive`, `quote_archive` from SQLite), or `"inline"` (supply `dataset` JSON).
     - `dataset`: `BacktestDataset` object (required when `source == "inline"`).
     - `config`: Optional overrides (`cap_cents`, `starting_cash_cents`, `hold_sessions`, `approval_delay_secs`, `spread_multiplier`, `fee_cents_per_contract`, `random_controls`, `bootstrap_iters`, `research_expense_cents`, `feed_filter`).
   - **Returns**: `compact_report` JSON with `resolved_decisions`, `quarantined_events`, `underlying_research`, `model_comparison`, `capped_ledger`, `uncapped_ledger`, `walk_forward`, `random_controls`, `bootstrap`, `concentration_capped`, `concentration_uncapped`, `sensitivity`, `chronology`, `combined_capped_net_cents`, `combined_uncapped_net_cents`, and `warnings`.

2. **`verify_backtest_chronology`**
   - **Inputs**: `source` (`"sample" | "workspace" | "inline"`), optional `dataset`, optional `cutoff` (Unix seconds).
   - **Returns**: `ChronologyCheck` (`passed`, `cutoff`, `prefix_hash`, `full_prefix_hash`, `checked_decisions`, `checked_intents`, `mismatches`). **Always confirm `passed == true` before interpreting any experiment.**

3. **`list_backtest_runs`** / **`get_backtest_run`**
   - Query saved historical runs from the isolated `backtest_runs` SQLite table without mutating state.

4. **`price_option_scenario`**
   - **Inputs**: `right` (`"put" | "call"`), `entry_spot`, `exit_spot`, `strike`, `entry_days`, `exit_days`, `entry_bid`, `entry_ask`, optional `entry_iv` (omitting solves American IV from midpoint via bisection), `rate` (default `0.04`), `iv_shock` (default `0.10`), `spread_multiplier` (default `2.0`), `fees_cents`.
   - **Returns**: `ScenarioOutput` (`entry_iv`, `entry_theo`, `exit_iv_held_theo`, `exit_iv_crush_theo`, `base_exit_bid`, `stress_exit_bid`, `base_net_cents`, `stress_net_cents`, `zero_bid_net_cents`).

5. **`get_research_summary`**
   - Returns cross-sectional Spearman IC/spread metrics (`engine::research`), row counts, and latest saved backtest summary.

6. **`run_baseline_audit`**
   - Read-only Section 4A (litigation/obscure filings), Section 4B (small-cap seasonal SUE from stored `company_facts`), and Section 4C (footnote materiality diff) causal baseline evaluation over workspace archives (does not mutate evidence approval or Alpaca Paper tables).

7. **`get_quote_capture_summary`**
   - Quantifies prospectively captured contracts in `samples` strictly separated by feed (`opra` vs `indicative`), reporting timestamp freshness (`<= 5s`), IEX/option sync (`<= 2s`), quality qualification, pre-affordability selection, and `$10` budget (`$9` spendable, `ask <= $0.09`) affordability.

#### Exposed MCP Resources
- `deepgreen://backtest/latest`
- `deepgreen://research/summary`
- `deepgreen://capture/summary`
- `deepgreen://implementation-notes/boundaries`

#### Example MCP Stdio Session
```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"agent","version":"1.0"}}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_backtest","arguments":{"source":"sample","config":{"cap_cents":50000,"approval_delay_secs":60,"spread_multiplier":1.5,"random_controls":1000,"bootstrap_iters":1000}}}}' \
  | ./DeepGreen --mcp --data "$HOME/DeepGreenStudy"
```

### B. Built-In Local Ollama Agent (`Local agent -> Backtest audit (MCP)`)

In the **Local agent** tab (click **Backtest audit (MCP)**), `ops::brief` runs a bounded tool-calling loop against local Ollama (`127.0.0.1:11434`, default `qwen3:4b`) using `mcp::tool_definitions_for_ollama()` and `mcp::call_tool()`, then forces a final structured `{summary, risk, next_test}` JSON schema response at `temperature: 0`, `num_ctx: 8192`, `num_predict: 550`.

### C. CLI & Dashboard Workflows

```bash
# Generate an editable point-in-time historical dataset template
./DeepGreen --backtest-example my-study.json

# Run full replay & validation to a new JSON report
./DeepGreen --backtest examples/backtest.json report.json \
  --cap-cents 50000 --controls 1000 --delay-secs 0 --spread-mult 1.0 --research-cost-cents 0

# Verify point-in-time prefix invariance at an optional cutoff timestamp
./DeepGreen --backtest-verify examples/backtest.json

# Run standalone Section 6 binomial option sensitivity
./DeepGreen --price put 10 10 35 0.40 0.04
```

In the native desktop window, open the **Backtest** tab to adjust parameters, run the built-in sample or workspace archive, open a `BacktestDataset` or `Batch` JSON file (up to 16 MB), inspect conversion funnel rejections and walk-forward folds, run chronology verification, or test single-contract IV/exit scenarios.

### D. Experiment Evaluation Checklist (Section 8 Standards)
Before treating any experimental variant as promising, verify:
1. **Chronology**: `chronology.passed == true` and `quarantined_events` explained.
2. **Conversion Funnel**: Inspect `Cost limit` (capped `$500` vs. uncapped), `Liquidity`, `Maturity`, `Weak edge`, `Corporate action`, `Unfilled limit`, and `Missing quote`. Zero eligible trades can be the right answer.
3. **Random Controls & Uncertainty**: Check `random_controls.capped_p_value` / `uncapped_p_value` (`<= 0.05` target) and verify `bootstrap[*].ci95_includes_zero` is `false`.
4. **Concentration & Fragility**: Inspect `top1_issuer_share_pct`, `ex_top5_capped_net_cents`, `sensitivity` (`Delay +60s`, `Spread 1.5x`, `Spread 2.0x`), and `walk_forward.pooled_oos_*`.
5. **Combined Net & Overfitting**: Subtract `research_expense_cents` (data/API costs) and monitor `variants_tried`.

---

## 3. Guidelines for Agents Editing the Source Code

1. **Preserve Locked Dependencies & Zero Runtime Bloat**: Do not add unnecessary crates to [Cargo.toml](Cargo.toml); build and test with `--locked`.
2. **Protect Point-in-Time Invariants**:
   - Any feature, issuer mapping, corporate action, or quote lookup at decision `t` must filter strictly on `known_at <= t` / `usable_at <= t` / `quote.at <= t`.
   - Always test modifications against `backtest::verify_chronology` and `backtest::tests::event_version_selection_respects_usable_at_withdrawals_and_quarantine`.
3. **Never Mix Simulated and Paper Tables**: Simulated orders/fills belong only in `backtest_runs` / `backtest_trades` (or exported JSON reports). Never write simulated records into `orders`, `fills`, `intents`, or `equity_history`.
4. **Keep MCP & Ollama Strictly Read-Only**: Never register broker submission, order cancellation, settings mutation, or evidence-verification tools in [src/runtime/mcp.rs](src/runtime/mcp.rs) or [src/runtime/ops.rs](src/runtime/ops.rs).
5. **Preserve Security & Environment Controls**:
   - Never hardcode, log, echo, or commit API keys (keep `.env` untracked).
   - Child commands spawned by `DeepGreen` must continue calling `environment::strip_env(&mut cmd)`.
6. **Platform-Specific Guardrails**:
   - On macOS, keep `#[cfg(not(target_os = "macos"))]` around `PROCESS_ENV` in [src/models/tft.rs](src/models/tft.rs) so `ort`'s `__cxa_atexit` releases the ONNX Runtime environment cleanly before `libonnxruntime.dylib` C++ destructors run.
   - Preserve executable permissions (`chmod +x`) on [Build-macOS.sh](Build-macOS.sh), [Package-macOS.sh](Package-macOS.sh), and [Start-Paper.command](Start-Paper.command) after edits.
   - In [src/desktop/views.rs](src/desktop/views.rs), keep `TAB_TITLES` indices and tab switch checks synchronized (`Backtest` is index `5`, `Local agent` is `6`, `Activity` is `7`, `Settings` is `8`).

### Verification Commands After Any Edit

```bash
# 1. Compile all Rust targets with zero warnings
cargo check --locked --all-targets

# 2. Run offline unit and integration tests
cargo test --locked

# 3. With ONNX Runtime 1.22.1 available, run the real TFT graph smoke test too
DG_ORT_LIBRARY=/path/to/libonnxruntime.dylib cargo test --locked -- --include-ignored

# 4. Native Apple Silicon build + verification + distributable zip (on arm64 macOS)
./Build-macOS.sh
./Package-macOS.sh
```

```powershell
# 5. Native Windows x64 build + self-test + distributable zip (on 64-bit Windows)
.\Build.ps1
.\Package-Windows.ps1
```
