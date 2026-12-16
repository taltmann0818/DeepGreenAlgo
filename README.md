# DeepGreen 0.3.0 · Data Collection & Evidence Archive

**DeepGreen** runs a local dashboard for public-company research and long stock and option trades on Alpaca Paper. Rust owns the schedule, screens, SQLite database and broker connection. A local Ollama model writes daily and weekend reviews. Only the Alpaca paper endpoint accepts orders. The sample is isolated and cannot transact.

[Implementation notes](DeepGreen_Implementation_Notes.md) · [Example observations](examples/study.json) · [Historical backtest example](examples/backtest.json) · [Forecast input](examples/tft.json)

## January collection

Follow the [collection and recovery guide](COLLECTION.md). Use `./Start-Collection.command` from the checkout after building or from the extracted package. It reads a local `.env` beside the launcher and disables paper submissions. Set the SEC contact and desired feeds in Settings. CIKs follow the forecast signal watchlist automatically. Monitor coverage and review exact evidence on **SEC filings**. Collection runs independently of model automation.

## Run on Apple Silicon

Extract the Mac archive into Downloads. In Terminal, run

```bash
cd ~/Downloads/DeepGreen_Apple_Silicon
shasum -a 256 -c SHA256SUMS.txt
./Start-Collection.command --self-test && ./Start-Collection.command
```

DeepGreen opens directly in its native Apple Liquid Glass desktop window on macOS 13+ (optional bundled TFT runtime needs macOS 13.3+). Select **Explore sample** for ten fictional instruments. No keys or model downloads are needed. Close the window to quit, or pass `--headless` to run the scheduler in Terminal without opening a GUI window.

To build from source, install Xcode Command Line Tools and [Rust](https://rustup.rs/) 1.88+ for Apple Silicon. In a native arm64 Terminal, run these commands from the checkout root.

```bash
./Build-macOS.sh
./target/aarch64-apple-darwin/release/DeepGreen
```

To build a complete distributable Apple Silicon archive (`dist/0.3.0/DeepGreen_Apple_Silicon.zip` with `DeepGreen.app`, `libonnxruntime.dylib`, bundled `Models/` weights for Tempus TFT + Kronos-small + Chronos-Bolt-small, `Start-Paper.command`, `Start-Collection.command`, `COLLECTION.md`, `.env.example`, examples, checksums, and license notices), run:

```bash
./Package-macOS.sh
```

The full package requires local `Models/Kronos-small.safetensors` and `Models/chronos-bolt-small.safetensors`. The script runs the test suite with locked dependencies, builds the binary, checks its architecture and signature and runs the offline self-test. For an optional graph check, set `DG_ORT_LIBRARY` to the absolute path of a trusted arm64 `libonnxruntime.dylib` before building.

## Run on Windows x64

Use a current [Rust toolchain](https://rustup.rs/) with its Windows C++ build tools. From the repository root, run the following in PowerShell.

```powershell
.\Build.ps1
.\target\release\DeepGreen.exe
```

To build a complete self-contained Windows x64 archive (`dist\0.3.0\DeepGreen_Windows_x64.zip` with `DeepGreen.exe`, `onnxruntime.dll`, bundled `Models\` weights, `Start-Paper.ps1`, `COLLECTION.md`, `.env.example`, examples, checksums, and license notices), run:

```powershell
.\Package-Windows.ps1
```

The build script runs the tests and the executable’s offline self-test. Alternatively use `cargo test --locked` and `cargo build --release --locked`. For a prebuilt copy, double-click `DeepGreen.exe` directly to open the native local desktop window (no browser needed). **Explore sample** has ten fictional symbols. No keys, model download or Python environment are needed to inspect it.

## Connect one service at a time

1. For local inference, install [Ollama for macOS](https://docs.ollama.com/macos) or [Windows](https://docs.ollama.com/windows), run `ollama pull qwen3:4b`, then use **Local agent → Check model**. The backtest audit has read-only research tools. Briefs and MCP tools cannot change settings, approve evidence or place orders. Scheduled paper runs have a separate opt-in SEC reviewer.
2. To collect SEC filing links, enter an identifying contact with email and enable SEC monitoring. Leave automatic CIK matching enabled for the forecast watchlist. Enable the archive to collect complete submissions and review exact passages.
3. For the broker, stop the app and run `./Start-Paper.command Monitor` on Mac or `.\Start-Paper.ps1 -Mode Monitor` on Windows from the source checkout. Enter a dedicated **Alpaca Paper** key ID and secret locally. Enable paper synchronization in Settings and verify the account, positions and orders. Use `Confirm` only when ready for individual paper orders. `Automatic` also requires a separate in-app opt-in. See the guide for quote entitlements, controls, exit timing and recovery.
4. **Signals → Import JSON & Built-in Generator** accepts normalized observations and runs the built-in end-to-end Rust pipeline (`--generate-signals` / `--generate-signals-live` / **Signals → Generate signals**): **Tempus TFT** (ONNX) + **NeoQuasar/Kronos-small** + **amazon/chronos-bolt-small** (`safetensors`), followed by cross-sectional beta/sector/SMB neutralization, Black-Litterman + constrained MVO portfolio optimization, and Section 6 option pricing. Click **Start full automation** on the dashboard Overview to continuously run signal generation, MVO optimization, local Ollama briefs, and Alpaca Paper monitoring. To schedule orders, explicitly enable stock and option entries and exits in Settings and launch with both `DG_PAPER_ORDERS=1` and `DG_PAPER_AUTOMATION=1`.

### Before the first paper order

From the checkout on Apple Silicon, use the release binary with a private configuration file. These checks never submit orders. On Windows, use `.\target\release\DeepGreen.exe` in place of the Mac executable.

```bash
dg=./target/aarch64-apple-darwin/release/DeepGreen
"$dg" --env-file .env --paper-check
"$dg" --env-file .env --check-options indicative AAPL,F
"$dg" --env-file .env --generate-signals-live AAPL,AMD,F,MSFT --summary --feed indicative
"$dg" --screen-report
"$dg" --baselines-report
"$dg" --paper-health
```

- **Account.** Check the binding, market clock, permissions, available budget, positions and unresolved orders. Preflight runs in memory. It leaves the saved sync time and pending reservations unchanged.
- **Market data.** Run the chain check in an open session. Choose `opra` for entitled quotes or explicitly request `indicative` for preliminary trials. The app never switches feeds on its own. The latest screen and export separate feed errors, stale quotes, liquidity, contract cost, stock allocations and weak edge.
- **Manual decision.** Review a public event in SEC filings and run signals, or verify a supported observation and choose **Refresh prices** in its inspector. Previous forecasts and prices are discarded. Review the exact symbol, quantity, maximum debit and reserve before choosing **Buy stock** or **Buy option**.
- **Scheduled evidence.** In **Settings → Alpaca Paper**, enable local SEC review to let the configured Ollama model classify exact archived passages during automation. Enable the separate pure alpha and MVO fallback to allow a fresh model-only decision when Ollama is unreachable or the selected local model is missing. An abstention or invalid answer cannot enable fallback. Both paths require agreement among pure alpha, optimized weight and forecast direction. Positive values permit long stock or calls. Negative values permit long puts. These preferences leave broker switches and order permission unchanged.
- **Sizing.** A long stock needs positive pure alpha and a positive optimized portfolio weight. Share quantity is rounded down to the smaller of the optimizer target and spendable cash. Long options use one standard contract. With the original $500 capital cap, 2% entry limit and $1 reserve, the maximum purchase is $9. In **Settings → Paper risk**, increasing a limit or reducing the reserve requires confirmation.
- **Scheduling.** The desk holds one long position at a time. It compares eligible stock and option candidates by stressed net return per dollar committed. Starting the signal schedule leaves the order permission unchanged. An old options-only preference requires a fresh opt-in.
- **Monitoring.** The app sends local desktop notifications for new fills and operational problems. Run `"$dg" --watch-paper` separately to detect a missing workspace or stale scheduler. The one-shot health check exits nonzero for issues such as disabled sync or a stale heartbeat. Run `--screen-report` for historical conversion and rejection counts by feed.

See [the operating rules](DeepGreen_Implementation_Notes.md#7-automation-and-execution) for exact thresholds, restart recovery and three-session exits.

The app uses system curl. Data lives in `~/Library/Application Support/DeepGreen` on macOS or `%LOCALAPPDATA%\DeepGreen` on Windows. Use `--data PATH` to override it. Never commit local data or keys. Keep the desktop window (or `--headless` process) open for monitoring and scheduled actions. Check Alpaca directly for pending orders, missing fills or failed exits.

## Work with the local agent

**On demand** lets you choose a daily brief, weekend review or backtest audit. Add a public question if needed. **Automatic reviews** shows the next scheduled window, what triggered the latest automatic review and what the agent is doing. Scheduled reviews use neither your notes nor an open proposal.

On the Paper desk, **Model & schedule** controls scheduled briefs. While DeepGreen is open, it attempts one daily brief per weekday from 13:00 UTC, and one Saturday review from 15:00 UTC on signal coverage and missing outcomes. With Autopilot and scheduled briefs enabled, a successful signal run also triggers a brief if the agent is free. Stopping Autopilot leaves scheduled briefs enabled. The sample desk runs on demand only.

**Daily brief** covers Legal, Earnings, Footnotes, Insiders, BDC, Forecast and credit markets. DeepGreen counts positive, negative and zero scores on the latest row per symbol and identifies families with no scores. Paper activity shows positions and daily P&L at the last sync, plus recorded orders and fills over the preceding 24 hours. Optimizer targets are separate from holdings. The local model interprets these figures alongside quote freshness and recent filings. Summary, Risk and Next test each allow up to 500 characters including any figures supplied by DeepGreen.

[Credit markets](COLLECTION.md#credit-markets) adds market context to reviews from FRED corporate spreads, FINRA bond breadth and CFTC Treasury futures positioning. Run `./Start-Collection.command --collect-credit` once or set `DG_CREDIT_COLLECTION=1` for six-hour refreshes. MCP exposes the archived evidence through `get_credit_summary`.

**Recent reports** shows the five newest active reports. Choose **View all** for the complete history, ten reports per page. Use **Archive** on a report or **Archive all…** in the popup to clear the active list. Under **Archived**, use **Restore** to return a report to its original place. Archiving changes local visibility only. Original reports, plan exports and telemetry records are preserved.

To save one daily brief using the latest archived evidence and your configured Ollama model, run `./Start-Collection.command --daily-brief` on macOS or `DeepGreen.exe --env-file .env --daily-brief` on Windows. This command exits without starting the scheduler. Open **Local agent** to read the result.

### Start a research experiment

1. Open **Local agent → Open Markdown…** and select the [TFT credit markets study](Research/tft_credit_markets_experiment.md), [TFT architecture and RL study](Research/tft_architecture_rl_experiment.md) or [Kronos and Chronos study](Research/deepgreen_rl_posttraining_experiment_proposal.md). Use a public UTF-8 Markdown file up to 64 KiB.
2. Choose **Start experiment plan**. DeepGreen checks historical replay on the active desk. Ollama uses guidance from the embedded W&B skills to prepare a local plan. **Browse skill catalog** lists all five guides and their references. These work without a source checkout or API key.
3. In **Recent reports**, review the replay source and chronology, then **Export plan…** to a new JSON file. The sample replay uses fictional data. A preflight cannot establish candidate performance.
4. In a separate authorized training environment, use [run_trial](Research/wandb_backtest.py) with the matching proposal, a reviewed training or scoring callback and a frozen evaluation dataset. It checks the proposal hash and logs each model's Rust replay alongside the training metrics. The proposals specify the trainer interfaces and evaluation gates. The desktop never runs Python or uploads results.

For online tracking, set `WANDB_API_KEY` privately in the worker environment or a local `.env` supplied explicitly to the helper. The defaults are `WANDB_ENTITY=taltmann0818-wake-forest-university` and `WANDB_PROJECT=DeepGreen`. Use `./DeepGreen --env-file .env --check-env` to check local key presence without testing authentication. Keep secrets out of Markdown, configs and reports.

For a local integration check, install `wandb` and `python-dotenv` in an isolated worker environment. From the checkout after a Mac build, run

```bash
DEEPGREEN_TEST_BINARY="$PWD/target/aarch64-apple-darwin/release/DeepGreen" \
  WANDB_MODE=offline python -m unittest discover -v -s tests
```

## Run the original TFT

The native runner embeds the [inference configuration](Models/Tempus_tft/onnx_bundle/config.yaml). It requires Rust 1.88 or later to build. The optional CPU ONNX Runtime library is loaded only for model execution. The archives include `libonnxruntime.dylib` for Mac or the runtime DLLs for Windows. For a source build, place the matching CPU runtime (1.22.1) beside the executable or point `DG_ORT_LIBRARY` to its absolute path. Keep the [original graph](Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx) in `Models/Tempus_tft`.

On macOS, run the following from the downloaded folder, replacing the model path with the directory in your checkout.

```bash
./DeepGreen --tft-check "$HOME/DeepGreenAlgo/Models/Tempus_tft"
```

On Windows, run these commands from the checkout.

```powershell
$exe = '.\target\release\DeepGreen.exe'
& $exe --tft-check .\Models\Tempus_tft
& $exe --tft-example .\tft-input.json
& $exe --tft-run .\Models\Tempus_tft .\tft-input.json .\tft-raw.json
```

Use new output filenames. The check runs the real graph on synthetic tensors. The example writes a synthetic input template. The last command accepts already transformed inputs and returns all three horizons and seven outputs per symbol. It never creates orders or signals. The training export describes the scalers but lacks their fitted parameters. See [section 5](DeepGreen_Implementation_Notes.md#5-models-and-ranking) before preparing real data.

## Historical backtest engine & read-only MCP server

DeepGreen includes a point-in-time historical replay engine implementing the research and validation workflow in [section 8](DeepGreen_Implementation_Notes.md#8-validation-and-rollout):

- **Dashboard**: Open the **Backtest** tab to run the built-in 16-session sample study, workspace SQLite archive, or uploaded JSON datasets, inspect capped ($500) vs. uncapped ledgers, conversion funnels, walk-forward purged CV folds, matched random controls, date-block bootstrap confidence intervals, concentration/ex-top-5 sensitivity, and the CRR American option IV/scenario calculator.
- **Max positions** sets the simultaneous holding limit for each research ledger from 1 (default) to 50. Pending approvals reserve slots. Distinct issuers can enter and exit together. A sale or entry attempt blocks another entry for that issuer for the rest of the UTC day. Paper settings are independent.
- **Entry budget (%)** sets the capped limit per entry from 0.1% to 100% of the least of equity, cash and the capital cap. **Reserve ($)** sets aside $0–$1,000 per entry within that limit. The preview shows the opening budget and maximum ask per share for a standard contract. With $500 and the default 2% and $1 reserve, the maximum ask is $0.09. To test multiple sample positions with the same $500, try 9.9%, a $0.50 reserve and 3 max positions. This allows a $0.49 opening ask. Check **Peak open positions** and the rejection counts after the run.
- **Equity curve** shows green ▲ buys and red ▼ sells. Hover a triangle to inspect all overlapping fills, including the contract, ledger, time, price and premium or net result. Open marks and expiration settlements have no sell triangle.
- **CLI**

```bash
./DeepGreen --backtest-example my-study.json
./DeepGreen --backtest examples/backtest.json backtest-report.json --max-open-positions 3
./DeepGreen --backtest-verify examples/backtest.json --max-open-positions 3
```

- **Read-only MCP, causal baselines and prospective capture**. Launch `./DeepGreen --mcp [--data PATH]` for a stdio JSON-RPC 2.0 MCP server exposing `run_backtest`, `verify_backtest_chronology`, `list_backtest_runs`, `get_backtest_run`, `price_option_scenario`, `get_research_summary`, `run_baseline_audit`, `get_quote_capture_summary` and `read_wandb_skill` (plus `deepgreen://capture/summary`). In **Local agent**, **Backtest audit** can use these tools through local Ollama. Pass `{}` to `read_wandb_skill` to list embedded documents, then request a page with `{"document":"wandb-autoresearch/SKILL.md","offset":0}`. Follow `next_offset` until null. In **Filings**, **Run baselines** evaluates Section 4A/4B/4C baselines into isolated `features` without auto-verifying rows, and **Backtest** compares 3-session vs 10-session continuation alongside Zero, Gap-only, and Sector momentum baselines. `--screen-report` includes `prospective_capture` quantifying `$10` budget (`ask <= $0.09`) contracts strictly by feed (`opra` vs `indicative`). Simulated historical fills live in isolated SQLite tables (`backtest_runs`, `backtest_trades`) and never enter Alpaca order or fill tables.

## Research boundaries

The cross-sectional **Research** tab evaluates supplied outcomes, while the **Backtest** engine simulates historical contracts and portfolios in isolated research tables separate from Alpaca Paper. Built-in Rust inference now runs **Tempus TFT**, **NeoQuasar/Kronos-small**, and **amazon/chronos-bolt-small** alongside causal beta neutralization and constrained MVO optimization (`src/research/alpha.rs`, `src/research/signals.rs`). Simulated historical backtests still never enter Alpaca order or fill tables, and agent tools remain read-only.

## Repository layout

| Area | Purpose |
|---|---|
| [src/main.rs](src/main.rs) | CLI, local application state, scheduling and command dispatch |
| [src/collection/](src/collection/) | SEC and market data collection, issuer mappings, reviews and backups |
| [src/models/](src/models/) | TFT, Kronos, Chronos, weight loading and forecast conversion |
| [src/research/](src/research/) | Signals, pure alpha, portfolio optimization, trading calendar, pricing and historical studies |
| [src/execution/](src/execution/) | Paper broker, stock sizing, contract selection, risk limits, reconciliation, health and desktop alerts |
| [src/desktop/](src/desktop/), [ui/](ui/) | Native `iced` desktop, views, visual controls and assets |
| [src/runtime/](src/runtime/) | SQLite, local jobs, environment loading, MCP, experiment planning and optional Azure telemetry |
| [src/tests/](src/tests/), [tests/](tests/) | Offline broker, research, process and configuration tests |
| `Package-macOS.sh`, `Build-macOS.sh`, `Package-Windows.ps1`, `Build.ps1` | Native macOS Apple Silicon & Windows x64 build, verification, and `.zip` release packagers |
| `Components/`, `Models/` and Azure function directories | Original graph and inference config, plus legacy code retained for comparison |

The [previous README](https://github.com/taltmann0818/DeepGreenAlgo/blob/76ae2f9a43effdbfd56d2df10d8636167d83f06b/README.md) documents the old Azure deployment. Building the Rust project does not start those jobs, connect to Robinhood or turn off an already deployed service. Keep old broker processes separate. Review the existing Azure workflow before merging this branch into a deployment branch.

## Azure SQL operational telemetry

For remote operations monitoring, DeepGreen can push ongoing operational state to an Azure SQL Database (`ops.*` schema and `ops.vw_*` views in [sql/azure_ops_schema.sql](sql/azure_ops_schema.sql)):

- **Included operational telemetry**: instance heartbeats and configuration/busy flags, live pipeline phase progress, activity logs, Alpaca Paper account/positions/orders/fills/intents/equity curve, model + MVO signal targets (`latest_alpha`), collector coverage status, missed sessions, local Ollama briefs, backtest KPI summaries, and aggregate research metrics.
- **Strictly excluded raw collected data**: complete SEC document bytes (`documents`), raw quote/option snapshots (`samples`, `quote_archive`), raw filing discovery payloads (`discoveries`, `filings`, `downloads`), raw `SignalStudyInput` bars/chains (`signal_history.inputs`), raw review passages (`reviews`, `event_archive`), and raw `obs`/`labels` rows are never pushed.

Configure `DG_AZURE_SQL_SERVER`, `DG_AZURE_SQL_DATABASE`, `DG_AZURE_SQL_USER`, `DG_AZURE_SQL_PASSWORD`, and `DG_AZURE_SQL_ENABLED=1` in `.env`, then verify with:

```bash
./Start-Collection.command --check-env
./DeepGreen --env-file .env --azure-check
./DeepGreen --env-file .env --azure-sync
```

