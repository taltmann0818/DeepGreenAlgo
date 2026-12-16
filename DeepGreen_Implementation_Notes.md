# Project DeepGreen | Rust operations and Alpaca Paper

**Spring 2027 · Apple Silicon and Windows x64 · 0.3.0 · December 15, 2026**

Run `DeepGreen` on Apple Silicon or `DeepGreen.exe` on Windows x64. It opens a native desktop window, records research in SQLite and runs scheduled work while the process stays open. **Alpaca Paper is the only execution venue and the authority for order status, fills, positions, cash and equity.** A local Ollama model reviews evidence and writes reports. It has no broker tools. The program contains no live trading route.

The first experiment asks whether a newly disclosed litigation reserve predicts a three-session move after the disclosure could have been verified. Measure that effect against comparable stocks. Then ask whether the move was large enough to pay the option spread, time decay and change in implied volatility. Record the cost of passing on unaffordable contracts. **The $500 trial has a $10 opening budget including a $1 reserve.** That permits a maximum quoted ask of $0.09 per share for a standard 100-share contract. Many sessions may produce zero eligible orders. A 5× or 10× target plays no part in sizing or model selection.

[Start](#1-local-build) · [Data](#2-data-and-costs) · [Events](#3-event-ledger) · [Signals](#4-signal-design) · [Models](#5-models-and-ranking) · [Options](#6-contract-selection-and-pricing) · [Alpaca](#7-automation-and-execution) · [Validation](#8-validation-and-rollout)

## 1. Local build

### What runs today

| Capability | Rust application | Work still required |
|---|---|---|
| Daily desk | Broker reconciliation, local desktop alerts, entry pause, export and an independent read-only scheduler watcher | Run the watcher separately and allow OS notifications |
| Filing discovery & baselines | EDGAR monitoring, Massive index reconciliation, complete submissions including embedded exhibits and XML, XBRL `company_facts` caching, and deterministic Section 4A/4B/4C baselines (`src/research/baselines.rs`) for litigation/debt posture & novelty, small-cap seasonal SUE, and footnote materiality diffs | External federal court docket APIs (RECAP/PACER) and multi-month prospective sample accumulation |
| Research & replay | JSON observations, six signed inputs, causal Section 5 baselines (`Zero`, `Gap-only`, `Sector momentum`), 3- vs 10-session continuation comparison, rank statistics, weekly snapshot, native TFT scoring on prepared tensors and panel conversion | Larger multi-quarter historical sample size for cross-sectional statistical power |
| Agent | Local structured daily and Saturday reports, optional public evidence, model digest and prompt hash | Evidence verification stays with the operator. No unattended model promotion |
| Execution & capture | Long stock or one long option, live chain discovery, paired IEX/option capture with `<= 2s` skew & `$10` feed-separated quantification (`prospective_capture`), optimized stock targets, confirmation or opt-in scheduling | Operator supervision of unresolved orders, partial fills, unfilled exits and exercise risk |
| Valuation | American option tree, midpoint IV calibration and base, stressed and no-bid sensitivities | Independent model validation, discrete dividends and empirical scenario distributions |

### Install and run

Use an accurate system clock and system curl (`/usr/bin/curl` on macOS or `%SystemRoot%\System32\curl.exe` on Windows). The binary includes SQLite and the native `iced` interface. The app has no Python, Node.js, Azure Functions or WSL runtime requirement. Model weights and Ollama are separate so models can be updated without rebuilding the application.

#### Apple Silicon

The Mac dashboard targets macOS 13 or later. Use macOS 13.3 or later for the bundled arm64 ONNX Runtime. After unzipping in Downloads, open Terminal and run

```bash
cd ~/Downloads/DeepGreen_Apple_Silicon
shasum -a 256 -c SHA256SUMS.txt
./DeepGreen.app/Contents/MacOS/DeepGreen --self-test
open DeepGreen.app
```

The native Mac build uses an ad hoc signature and has no Apple notarization. To build locally, install Xcode Command Line Tools and [Rust](https://rustup.rs/) 1.88+ for Apple Silicon. From the checkout root, run `./Build-macOS.sh` and then `./target/aarch64-apple-darwin/release/DeepGreen`. The script checks the architecture, signature and offline sample. With a runtime supplied it also runs the graph check in section 5.

DeepGreen stores local state in `~/Library/Application Support/DeepGreen`. Use `./DeepGreen.app/Contents/MacOS/DeepGreen --data "$HOME/DeepGreenStudy"` for a separate study. In examples below, `./DeepGreen` refers to that executable or the binary in the release directory. For the pricing and forecast import examples, run `./DeepGreen` with forward slashes in file paths on Mac. Use `--headless` to run the background scheduler without opening the native desktop window.

#### Windows x64

For an existing executable, open it directly or run the following commands from its folder. For a source build, install [Rust](https://rustup.rs/) 1.88 or later with the Windows C++ build tools, then run `.\Build.ps1` at the repository root. The equivalent manual build is `cargo test --locked` followed by `cargo build --release --locked`. The default Windows output is `target\release\DeepGreen.exe`. The distributed build targets [Windows GNU x64](https://doc.rust-lang.org/rustc/platform-support/windows-gnu.html). The [Cargo lockfile](https://doc.rust-lang.org/cargo/commands/cargo-build.html) pins dependencies.

```powershell
.\DeepGreen.exe --self-test
.\DeepGreen.exe
```

#### First launch on either platform

1. Open `DeepGreen` (or `DeepGreen.exe` on Windows) directly to launch the native Apple Liquid Glass desktop window. Close the window to stop the process, or use `--headless` from a terminal when running headlessly.
2. Select **Explore sample**. Advance the sample clock and inspect **Signals**, **Research** and **Activity**. The ten-symbol sample is held in memory. It cannot send orders or record broker fills. The regular desk continues running in the background while you view the sample.
3. On Windows, use `.\DeepGreen.exe --data "$env:LOCALAPPDATA\DeepGreenStudy"` for a separate disposable study. On Mac, use the study directory above. Select **Signals → Import JSON** and choose `examples/study.json` from the source checkout. The five fictional observations have outcomes and no contracts. Keep test observations out of the account workspace.
4. Return to the normal directory by restarting without `--data`. Connect the model, SEC watchlist and broker individually. Start Alpaca in monitoring mode and inspect its snapshot before allowing any orders. Section 7 covers all switches.

### Local hardware and process ownership

Budget 16 GB system RAM for a small watchlist and short local prompts, preferably 32 GB for concurrent analysis. On Apple Silicon, budget for model weights and the operating system together in unified memory. On Windows, an existing 4070 or 5070 class GPU is a reasonable starting point for a quantized 4B model. Use actual memory and latency measurements before increasing context or model size. Run one generation at a time. Reserve disk space for weights, source documents, SQLite and backups. Use these as planning estimates until the machine has been benchmarked.

| Rust module | Responsibility |
|---|---|
| `src/main.rs`, `src/desktop/mod.rs`, `src/desktop/glass.rs`, `src/desktop/views.rs` | Native `iced` Apple Liquid Glass desktop UI, task scheduling, command dispatch, isolated sample and background workers |
| `src/runtime/store.rs` | Bundled SQLite with WAL, transactional imports, local preferences, snapshots and audit events |
| `src/research/engine.rs` | Current observation per symbol, signed feature mean, entry gates, tie-aware rank statistics |
| `src/models/forecast.rs`, `src/models/tft.rs` and `src/research/pricing.rs` | Forecast conversion, native ONNX execution and the option scenario calculator |
| `src/runtime/ops.rs` | SEC metadata, Ollama calls, file inbox, daily and weekend jobs |
| `src/execution/alpaca.rs` | Paper account binding, contract and quote refresh, order reservations, REST submission and reconciliation |
| `src/execution/equity.rs`, `risk.rs`, `screen.rs` | Long stock scenarios, position sizes, risk ceilings and per-feed conversion reports |
| `src/execution/health.rs`, `notifications.rs` | Local alert journal, OS delivery and passive health checks |

### What happened to the old trading framework?

The repository retains the earlier functions and models. The executable never imports or invokes those Python modules. A deployment that was already running independently must be checked separately.

| Existing code in the repository | Original behavior | Behavior in the Rust application |
|---|---|---|
| [TFT inference](Models/Tempus_tft/inference.py) | Produces three-session medians, tails and returns, including `Predicted`, `q_low` and `q_high` | Builds causal features for the bundled graph or imports a prepared panel |
| [Alpha pipeline](Components/alpha_pipeline.py) | Scales log forecasts by uncertainty, normalizes by date, residualizes against exposures including market beta, sectors and size, then scales by idiosyncratic risk | Computes residual pure alpha and daily alpha for portfolio optimization. The dashboard also reports a separate signed feature mean |
| [Portfolio manager](Components/porfolio_manager.py) | The rebalance path calls PyPortfolioOpt with the alpha vector and diagonal variance, then allocates discrete shares. A separate Black–Litterman helper exists. The rebalance method documents its beta argument as unused | Runs constrained mean-variance optimization (MVO) with Black–Litterman estimates. A positive optimized weight sizes a stock purchase. The paper account holds one long position at a time |
| [Prediction processor](ml_prediction_processor/prediction_processor.py) | Passes ranked alpha and account inputs to the portfolio manager, with legacy Robin Stocks execution | Rust sends only paper DAY limit orders to Alpaca. No Robinhood or Azure credential is used |

Neutralization and allocation answer different questions. A residualized stock forecast can still lead to a directional option position. At a one-contract limit, a single long call or put generally cannot neutralize its own underlying beta or sector exposure. The paper desk uses the optimizer’s positive stock target as a ceiling. The realized single holding has its own directional exposure, even when the model portfolio is beta-neutral. Section 5 gives a parity test for the earlier framework.

### Research boundaries

Maintain three distinct result sets. Keep observations that never became trades.

| Record | Unit and purpose |
|---|---|
| Underlying | Peer-relative stock returns after verification, measured in basis points |
| Contract study | Hypothetical scenarios and observed quotes, split by feed and contract affordability |
| Alpaca Paper | Only broker-confirmed activity and account marks, with idle cash included |

**Judicial externship boundary.** If the placement is in federal chambers, ask the appointing judge or designated ethics contact about personal trading, outside law-related research and conflict procedures before starting this work. The [federal judicial employee code](https://www.uscourts.gov/file/42004/download) covers externs. Canons 3 and 4 address confidentiality, conflicts and outside activities. Use only independently collected public data on personal devices. Never use chambers information to select, exclude, time or label investments. Keep court work, restricted-case information and employer materials out of the system, including local prompts. Follow the placement's directions for any overlap. Paper trading alone does not resolve a confidentiality issue.

## 2. Data and costs

Use the [0.3.0 collection guide](COLLECTION.md) for setup, retention, timing, review and recovery. The [Massive index](https://massive.com/docs/rest/stocks/filings/index) supplements SEC discovery with daily reconciliation. A vendor filing date cannot establish intraday availability.

Target zero recurring API spend before hardware, electricity and account charges. Use free indicative data for plumbing tests and preserve its label. A paid feed can overwhelm a small research account. For perspective, even a hypothetical $20 per month for five months consumes 20% of $500. Verify entitlements and retention terms before collecting history.

| Source | Access and scope |
|---|---|
| [Alpaca Paper](https://docs.alpaca.markets/us/docs/paper-trading) and [options trading](https://docs.alpaca.markets/us/docs/options-trading) | Dedicated paper credentials, REST account and order records, simulated fills. Set the starting equity explicitly and check options permissions |
| [Alpaca data](https://docs.alpaca.markets/us/docs/about-market-data-api) and [option quotes](https://docs.alpaca.markets/us/reference/optionlatestquotes) | IEX underlying quotes. Select indicative explicitly for preliminary paper trials or use entitled OPRA data. Indicative quotes can be modified. They cannot establish achievable execution |
| [SEC submissions](https://www.sec.gov/search-filings/edgar-application-programming-interfaces) | Free public metadata. Supply a name and contact email. Company Facts and filing exhibits are possible extensions |
| [Ollama for macOS](https://docs.ollama.com/macos) or [Windows](https://docs.ollama.com/windows) and [Qwen3 4B](https://ollama.com/library/qwen3:4b) | Local weights downloaded separately. No paid inference API required |

**Research sources for later connectors**

| Source | Research use | Cost or limitation |
|---|---|---|
| [SEC litigation releases](https://www.sec.gov/enforcement-litigation/litigation-releases) | Capture release ID, caption, complaint, order, parties and remedies separately | Free. Coverage is limited to SEC actions |
| [CourtListener v4](https://wiki.free.law/c/courtlistener/help/api/rest/v4/search) | Optional public docket and filing search. Store court, docket, entry, source time and document availability | Eligible students can apply for a [free EDU tier](https://free.law/2026/05/07/api-included-in-memberships/) for qualifying research. Check [usage](https://wiki.free.law/c/courtlistener/help/api/rest/v4/api-usage) and [terms](https://free.law/membership/allowed-api-usage/). Coverage and posting lag vary. Do not auto-purchase PACER records |
| [SEC insider datasets](https://www.sec.gov/data-research/sec-markets-data/insider-transactions-data-sets) | Quarterly historical backfill. Use individual Form 4 XML for current events | Free. Bulk release date is distinct from individual acceptance time |
| [SEC BDC datasets](https://www.sec.gov/data-research/sec-markets-data/bdc-data-sets) | Monthly holdings backfill. Use filed schedules for timely updates | Free. [SOI specification, section 5.08](https://www.sec.gov/files/bdc_readme.pdf) describes dynamic columns and omitted custom tags |
| [FRED DGS3MO](https://fred.stlouisfed.org/series/DGS3MO) | Latest available 3-month Treasury yield divided by 100 as a short-maturity rate proxy | Free [observations API](https://fred.stlouisfed.org/docs/api/fred/series_observations.html) with key. Respect release lag and vintages. Test sensitivity to the proxy |

The SEC worker resolves the forecast watchlist automatically. It uses the latest forecast selection or runs the same screen independently when it is over an hour old. The default `UNIVERSE` screen selects up to 150 symbols. The collector caches the [SEC ticker directory](https://www.sec.gov/files/company_tickers.json) daily, with the [Massive ticker directory](https://massive.com/docs/rest/stocks/tickers/all-tickers) as a fallback when enabled. Separate share classes share a filing request. Missing and ambiguous matches appear under SEC filings. Optional manual mappings take priority. Each mapping change creates a dated version.

The worker calls `https://data.sec.gov/submissions/CIK{ten_digits}.json` once per unique monitored issuer every 30 minutes in metadata-only mode or every 10 minutes in archive mode. It scans the recent submissions array per issuer and filters for supported current, annual, quarterly, insider, late filing, beneficial ownership and N-2 forms. The first scan includes historical records. Local discovery order can differ from acceptance order. The app spaces issuer requests by at least 650 ms and throttles manual checks. Observe [SEC access guidance](https://www.sec.gov/search-filings/edgar-search-assistance/accessing-edgar-data) across all clients. A high-volume issuer may need a separate backfill.

**Other brokers.** [Robinhood Trading MCP](https://robinhood.com/us/en/support/articles/onboarding-an-external-agent/) and [Robin Stocks](https://github.com/jmfernandes/robin_stocks) remain historical design references. Neither is linked to the executable. Do not install a second broker as a fallback for a missed Alpaca response.

## 3. Event ledger

### File contract used by the executable

**Signals → Import JSON** accepts one UTF-8 object with `rows` and/or `outcomes`. The optional inbox watches the `inbox` folder under the selected data directory every second. Write to a temporary file elsewhere on the same volume, close it, then rename it into the inbox with a lowercase `.json` suffix. The app moves it to `processed` or `rejected`. Limit each batch to 4 MB and 15,000 total records. Only trusted programs and the operator should be able to write here. A verified row can start a paper order when automation is enabled.

```json
{
  "rows": [{
    "ticker": "FICTA",
    "at": 1796134500,
    "event_at": 1796134200,
    "evidence": "Fictional reserve comparison for schema testing",
    "verified": false,
    "signals": [-0.4, null, -0.2, null, null, 0.15],
    "option": {
      "expiry": "2027-01-15", "strike": 1000, "right": "put",
      "bid": 8, "ask": 9, "delta": -0.42, "size": 3, "oi": 350,
      "standard": true, "feed": "indicative",
      "quote_at": 1796134499, "spot_at": 1796134499,
      "base_net": 90, "stress_net": 15
    }
  }],
  "outcomes": [{
    "ticker": "FICTA", "at": 1796134500, "known": 1796393700, "excess_bps": -8
  }]
}
```

| Field | Meaning |
|---|---|
| `ticker`, `at` | Uppercase symbol and decision timestamp in UTC Unix **seconds**. Together these form the immutable row key. No future decisions |
| `event_at`, `evidence`, `verified` | Earliest defensible usable time at or before the decision, a public source identifier and short description up to 1,400 UTF-8 bytes, and the operator's review status. The application trusts the flag. It does not authenticate the source |
| `signals` | Exactly six entries in order of legal, earnings, footnotes, insiders, BDC and forecast. Use −1 to +1 for signed standardized evidence. Positive predicts outperformance. Use `null` for unavailable inputs and zero for an observed neutral value |
| `option` | Optional single preselected contract. Expiry is YYYY-MM-DD. Strike, bid and ask are **cents per share**. Size is the smaller quoted size in contracts. OI is open interest. Supply signed delta and a reviewed standard-deliverable flag |
| `quote_at`, `spot_at`, `feed` | Unix seconds at or before the decision. Use `indicative` for explicitly enabled paper trials or `confirmed` for entitled OPRA data. Synthetic options are rejected by the regular workspace |
| `base_net`, `stress_net` | Estimated net **cents per full contract** in the base and adverse case. These are analyst inputs. A positive value is required in both cases. Never supply placeholders to pass the check |
| `known`, `excess_bps` | When the realized three-session peer-relative stock return became observable and the signed result in basis points. Must match an existing observation, with `at < known ≤ now`. The caller computes the return and verifies the session count |

Exact duplicates are harmless. A conflicting observation or outcome rolls back the whole batch. A later review needs a new decision time. Combine all features for one decision **before** importing. Outcomes can arrive separately. Never edit a past row to add a fact learned later. A new observation replaces the current view for that symbol, while the historical row remains in SQLite.

### Target evidence archive

The following is a design for extending the current `obs`, `labels`, `filings`, `intents`, `orders`, `fills`, `equity_history`, `briefs`, `kv` and `log` tables. Version 0.3.0 implements the collection subset described in Section 2. The following table also includes longer-term research fields.

Persist the document before inference. Separate the date an event happened from when the market learned of it and when DeepGreen could use it. Keep all system timestamps timezone-aware in UTC. Convert exchange sessions with `America/New_York`.

| Dataset | Key and essential fields |
|---|---|
| `issuer_map` | Permanent issuer and security IDs, CIK, class, ticker, aliases, subsidiaries, effective interval, known-at time and mapping source |
| `documents` | Source ID, version hash, accession or docket entry, event date, public timestamp, first seen, retrieval timestamp, URL, archive path, amendment parent |
| `events` | Event ID, matter ID, issuer role, event type, stage, amount bounds, currency, comparator hash, source span, validation status and `usable_at` |
| `features` | Security, decision timestamp, horizon, family, values, missingness flags, model/version, last input availability |
| `quotes` | Contract key, underlying, exchange timestamp, receipt time, bid/ask and sizes, feed, IV, Greeks, open interest date, multiplier and adjustment flag |
| `intents` | Unique intent ID, event IDs, strategy version, decision time, expiry of proposal, scenario values, risk inputs, outcome and rejection reason |
| `orders` and `fills` | Intent ID, account alias, broker reference, status, ordered/filled quantity, trade time, fees and reconciliation time |

Set `usable_at = max(public_at, first_seen_at, parsed_at, validated_at)` when those clocks are verified. Otherwise quarantine until the missing proof is resolved. For delayed court uploads with no precise publication timestamp, use first observed public availability as a conservative bound. A docket date by itself gives no intraday entry time. In retrospective research keep simulated availability separate, e.g. the next complete session after verified EDGAR dissemination plus an explicit processing lag. Exclude cases with unknown availability from timing claims.

Keep immutable source metadata even when the license allows only temporary caching of prices. Record the limits on reproducibility that result from discarded data.

For each decision, select the last **available** version of each event. Apply withdrawals and corrections only after selecting that version. Here `event_id` links revisions of one event and `revision` breaks ties.

```sql
WITH latest AS (
    SELECT d.decision_id, d.decision_at, e.*,
           row_number() OVER (
               PARTITION BY d.decision_id, e.event_id
               ORDER BY e.usable_at DESC, e.revision DESC
           ) AS version_rank
    FROM decisions AS d
    JOIN event_versions AS e
      ON d.issuer_id = e.issuer_id AND e.usable_at <= d.decision_at
)
SELECT * FROM latest WHERE version_rank = 1 AND status = 'verified';
```

**Example.** A complaint dated Monday appears in the public archive on Thursday at 11:42 ET. The parser validates it at 11:49. It misses Thursday’s 10:15 decision and first qualifies Friday at 10:15, assuming a normal session. If an earlier 8-K already identified the same dispute, attach the complaint to the same matter and score only new information.

## 4. Signal design

Start from the forecast signal watchlist and check the resolved CIKs under SEC filings. For a later offline panel, select 50–100 US issuers before looking at outcomes. The following subsections specify upstream research. Both builds accept the resulting features as imports. Include optionable small caps, liquid control names and listed BDCs as distinct cohorts. Build a separate historical universe from dated listings and filings. A current watchlist supports a prospective pilot only. Record delistings, ticker changes, splits, mergers and companies with no eligible contracts.

### A. Litigation and obscure SEC disclosures

Parse [8-K](https://www.sec.gov/files/form8-k.pdf) Items 1.01, 1.02, 2.04, 4.02 and 8.01 plus exhibits, [10-Q](https://www.sec.gov/files/form10-q.pdf) Part II Item 1 and [10-K](https://www.sec.gov/files/form10-k.pdf) Item 3. Search debt amendments and exhibits for covenant waivers, cross-defaults, indemnification caps, remedies and funding obligations. A repeated risk factor earns no novelty credit.

- Resolve the named party to the issuer, subsidiary, guarantor, plaintiff or defendant. Require a corporate identifier or reviewed alias link. Quarantine ambiguous names and shells.
- Track allegation, motion, partial ruling, injunction, judgment, settlement, appeal and stay separately. Record whether the order is operative, who benefits, the affected claims and whether damages are specified. A demand in a complaint is not an awarded loss.
- Compare the new exposure range with the last public range, cash, market value and the business line affected. Keep insurance, indemnity and potential recoveries separate. A pending appeal or unresolved coverage can trigger abstention.
- Test the signed three- and ten-session return after a newly adverse or favorable development, controlling for the first tradable gap and concurrent earnings. If direction is unclear, test realized volatility only. Do not force a directional trade.

### B. Small-cap earnings underreaction

Use a working definition of $300 million–$2 billion in market value from the last known shares outstanding and a contemporaneous price. Check share classes and units. Recalculate membership monthly. Do not substitute today’s market cap or treat IEX-only volume as consolidated liquidity.

1. Timestamp the earliest public earnings release, often 8-K Item 2.02 and Exhibit 99.1. Use split-consistent quarterly GAAP diluted EPS. Never mix adjusted and GAAP figures or year-to-date and standalone values.
2. If no archived pre-release consensus exists, compute `d_t = EPS_t − EPS_(t−4)` and `SUE_t = d_t / sd(d_(t−8) … d_(t−1))`. Require eight valid prior differences and nonzero dispersion. Keep missing data missing. This measures a seasonal surprise, separate from analyst surprise.
3. Test continuation after the initial response over 3 and 10 sessions. Include the pre-event volatility, guidance change, revenue surprise and initial gap as separate features. Use only stock prices observed by the decision time. Compare against a simple gap-only strategy.
4. Consider calls for positive and puts for negative residual forecasts only after repricing. Measure the earnings-related volatility collapse explicitly. See [Livnat and Mendenhall on surprise definitions](https://onlinelibrary.wiley.com/doi/10.1111/j.1475-679X.2006.00196.x).

### C. Changes in financial statement footnotes

Align the filing against the immediately preceding comparable disclosure and the same period last year. Match headings and tables before using text similarity. Normalize whitespace, recurring headers and formatting. Preserve negation, currency, scale, percentages and date ranges. For tables, align row concept, period, units and footnote reference.

Focus on loss contingencies, going concern, debt maturities, related-party transactions, revenue recognition and fair-value assumptions. Compute changed-token fraction, new quantified range, reserve change divided by lagged assets and shifts in wording such as “reasonably possible” to “probable.” Do not convert those accounting terms into trading probabilities. Manually review removed paragraphs before treating silence as resolution.

An illustrative issuer increases a litigation accrual from $3 million to $11 million against $400 million of equity market value. The incremental accrual is 2% of market value. Use the 2% figure to measure materiality. Estimate any price effect separately. If the same amount appears in an earlier release, suppress the duplicate. Compare a numeric-difference baseline with the model-assisted version. [Lazy Prices](https://www.nber.org/papers/w25084) motivates the test, without establishing profitability at DeepGreen’s horizon.

### D. Insider transaction patterns

Parse [Form 4](https://www.sec.gov/files/form4.pdf) ownership XML, including the reporting owner, relationship, security title, direct or indirect ownership, transaction code, quantity, price, post-transaction holdings, plan indicator and footnotes. Use filing availability for entry. Keep transaction time for the reporting-lag feature.

- Start with direct, non-derivative common-share purchases. Code `P` can include private purchases. Check footnotes and separately label private placements. Exclude grants, gifts, tax withholding and exercise-related rows from discretionary activity.
- Aggregate distinct owners buying over the preceding ten sessions, purchase dollars relative to known market value, and change in personal ownership. Deduplicate joint filings and amendments. Count an owner once for cluster breadth.
- Compare each owner with their earlier calendar pattern. Flag disclosed trading plans and unknown status separately. Do not treat every sale as bearish. See [Decoding Inside Information](https://www.nber.org/papers/w16454).
- Test a two-owner cluster against matched one-owner purchases over 10 and 20 sessions. Initially use it as a ranking feature. If the effect needs months, reject it for short-dated options.

### E. Private credit and BDC relative value

Price discovery concerns the **listed BDC shares**. Two lenders can report different marks on an illiquid loan with no way to lock in a gain. Treat this as a relative-value hypothesis with credit, reporting and liquidity risk.

1. Ingest the SEC SOI table by accession and issuer. Map each month’s header set to borrower, facility, lien, currency, coupon, maturity, principal, cost, fair value and valuation date. Preserve raw labels. Reconcile missing custom fields to the actual schedule. Do not join solely on borrower name.
2. Keep only comparable funded debt at the same reporting date. Exclude revolver commitments, equity and nonpositive principal. Require a manually verified facility match and at least two other reporting lenders before calculating a peer median.
3. Compute `mark = fair_value / funded_principal`. For BDC *i*, estimate `peer_gap = Σ[principal_i × (median_peer_mark_ex_i − mark_i)] / last_known_net_assets_i`. Use currency-consistent amounts. Restrict inputs to disclosures available by the decision. A later peer filing can create a new event.
4. If one fund marks $10 million of principal at 98 and comparable peers mark it at 88, the hypothetical adjustment is −$1 million, or −0.5% of a $200 million NAV. Record matched-share coverage. Never extrapolate the gap across unobserved loans.
5. Combine with payment-in-kind income as a fraction of investment income, new nonaccruals, leverage, NAV trend, distributions and share-price discount to NAV. Avoid stale-dividend distortions and double-counting the same borrower.
6. Test forward NAV revisions at the next report and 20/60-session total returns against BDC peers. Keep this in the research ledger until the catalyst falls within a defensible option horizon. Thin chains or a slow catalyst often disqualify the trade.

### F. Cross-sectional ranking

Create one row per eligible security per decision time, including securities without events. Add event age, direction, severity, novelty, evidence quality and source availability to trailing momentum, realized volatility, liquidity, sector and size. Preserve missing-value flags. Separate no event from an unavailable source.

Use `y(i,t,h) = total_return(i,t,h) − peer_total_return(i,t,h)`, with entry at the first tradable observation **after** the frozen decision, and exit at the same clock time h sessions later. Build a leave-one-out sector and size peer basket with membership fixed at entry. Use a prespecified broader benchmark when peers are sparse. For daily-only history use a distinct next-open to next-open study. Do not report it as 10:15 execution.

## 5. Models and ranking

### Daily and weekend agent

Install Ollama locally. Download `qwen3:4b` once with `ollama pull qwen3:4b`. Confirm the exact tag with `ollama list`. In **Local agent**, select **Check model**, then **Daily brief**. Use **Weekend review** to inspect evidence quality, missing outcomes and a possible falsification test. The optional prompt accepts 3,500 characters of public information. Enable automatic reports only after testing.

The program checks the installed model list on `127.0.0.1:11434` and rejects remote model entries. It sends a non-streaming [chat request](https://docs.ollama.com/api/chat) with a [JSON schema](https://docs.ollama.com/capabilities/structured-outputs), temperature zero, an 8,192-token context and a 550-token generation limit. It verifies that `summary`, `risk` and `next_test` are the only fields and contain nonempty strings. Reports include the model tag, digest, time and a prompt hash. Invalid or truncated responses are logged. There is no paid fallback.

The agent receives a bounded summary with up to eight observations from each end of the ranking, eight recent filing records, portfolio state and research statistics. It may miss observations in the middle, older filings or a late material change. Inspect the complete signal list and source documents. Briefs and MCP tools cannot approve evidence, fetch links, execute code, change preferences or route orders. The separate, optional paper filing reviewer receives only archived excerpts. Keep its service on loopback and use a trusted local model. If the model is offline, independent broker monitoring continues.

**Suggested evidence task.** Paste a prior and current public disclosure with accession numbers. Ask for the change in amount, procedural posture, scope and the strongest alternative explanation. Check the answer against the named passages. A filing title or form number by itself is insufficient evidence.

### Current ranking and TFT bridge

The dashboard ranks the latest signed feature mean for each ticker. It excludes missing inputs and shows zero for an entirely missing row. A forecast by itself never counts as a verified public event. Scheduled paper entries have a separate optional fallback described in section 7. The research panel takes the earliest verified observation per ticker per UTC date, then joins only outcomes available by the analysis time. It measures each feature and the composite separately.

- Daily Spearman IC requires at least three matched names and nonconstant ranks. Equal values receive average ranks. Reported IC is an equal-weight mean across qualifying dates.
- Daily top-minus-bottom spreads use at least five matched names and `floor(n / 5)` names per tail, including cutoff ties. Overlapping cutoffs are skipped. Spreads are stock basis points, independent of Alpaca Paper P&L.
- A same-date study may contain different decision times. Use a common predeclared observation time to make cross-sectional comparisons. Inspect missing outcomes before interpreting either metric.

The Rust bridge accepts one synchronized panel with `as_of`, `model` and 2–6,000 unique symbols, using the fields in [examples/tft.json](examples/tft.json). Project the old forecast file into that JSON shape after confirming the reference close was available at decision time. The old Parquet output is not a direct input. Run the converter with a new destination outside the inbox.

```powershell
.\target\release\DeepGreen.exe --from-tft .\examples\tft.json .\forecast-review.json
```

For each ticker it recomputes `Predicted / Close − 1`, checks the quantile order and maps the cross-sectional return rank to [−1, 1] with tie averaging. Output is unverified, contains only signal six and has no contract. Review the date alignment, particularly the distinction between the forecast origin and target date. Merge reviewed forecasts and events upstream at a common decision time. An already forward-shifted target must not be shifted a second time.

### Run the original ONNX graph

The [shared config](Models/Tempus_tft/onnx_bundle/config.yaml) contains the inference fields from the supplied training run. JSON syntax keeps this YAML document readable by both Rust and the legacy PyYAML loader. The export omits run identifiers, tracking URLs, local paths and unrelated training settings. Rust embeds it at build time. Rebuild if it changes. In the checkout the graph lives at `Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx`. The legacy loader also accepts its old layout inside `onnx_bundle`.

DeepGreen checks the graph's 8,530,836-byte length and SHA-256 digest before creating a session. The accepted digest is `288a4a15d7bdafbca75f724331db0a82ca4ba6d8111996d9add0902e16ca56c0`. An incomplete download or a different export fails closed.

The Apple Silicon archive includes the arm64 library from [ONNX Runtime 1.22.1](https://pypi.org/project/onnxruntime/1.22.1/). Keep `libonnxruntime.dylib` beside `DeepGreen`. The model stays in the repository. In the extracted app folder, adjust the path to your checkout and run

```bash
model="$HOME/DeepGreenAlgo/Models/Tempus_tft"
./DeepGreen --tft-check "$model"
./DeepGreen --tft-example tft-input.json
./DeepGreen --tft-run "$model" tft-input.json tft-raw.json
```

The Windows archive includes CPU [ONNX Runtime](https://onnxruntime.ai/docs/install/) 1.22.1. Keep the DLLs beside the executable and use a trusted folder. Windows may require the Microsoft Visual C++ x64 runtime. For a separate installation, set `DG_ORT_LIBRARY` to the full trusted library path. No ONNX library is loaded for the dashboard, the ordinary self-test or the exported-panel converter.

From the repository root, the following PowerShell commands run the synthetic check and exercise the file interface. For the downloaded program, set `$exe` to its full path. The second and third commands require fresh destination filenames.

```powershell
$exe = '.\target\release\DeepGreen.exe'
& $exe --tft-check .\Models\Tempus_tft
& $exe --tft-example .\tft-input.json
& $exe --tft-run .\Models\Tempus_tft .\tft-input.json .\tft-raw.json
```

The input is one JSON panel, at most 32 MB and 1–256 unique symbols. Supply the exact `feature_names` sequence printed by the template, `as_of` in Unix seconds, `synthetic`, a versioned `preprocessing_id` and `rows`. Each row records `ticker`, `last_input_at`, `sector`, `target_scale`, `enc_cont` and `dec_cont`. Record the latest time an input became usable, including processing latency. The runner rejects declared future data, duplicate symbols, invalid scales, nonfinite tensors, unrecognized sector labels and reordered features.

| Graph input | Tensor supplied per symbol |
|---|---|
| `enc_cont` | 30 × 27 transformed float values, oldest step first. The numeric order is encoder length, 12 features declared known and 14 declared unknown |
| `dec_cont` | 3 × 27 transformed float values in the same order. Use only values available at the forecast origin and the training convention for unavailable channels |
| `enc_cat` and `dec_cat` | Rust maps the exact `sector` label to the saved `sic_sector` ID from 0 to 12 and repeats it across both windows |
| `enc_len` and `dec_len` | Rust emits integer lengths of 30 and 3. This runner uses full windows even though training permitted shorter encoders |
| `target_scale` | Two prepared numbers per symbol, the center and positive scale associated with the training log-price normalizer |

**What the test establishes.** The Linux build ran the repository graph with two synthetic symbols and returned a finite `[2, 3, 7]` tensor. On a second, nonzero synthetic batch, the Rust output matched all 42 float32 values obtained through the Python binding of the same ONNX Runtime version. This checks the runner and tensor mapping. It does not measure forecast quality or reproduce the original training dataset. With `DG_ORT_LIBRARY` set, `cargo test --locked -- --include-ignored` runs the graph regression alongside the offline tests.

**What is missing.** The upload names `StandardScaler()` for 27 features, with no fitted means and scales. The target normalizer is described as an encoder-based, centered log transform, while the legacy dataset constructor sets `target_normalizer=None`. Obtain the original fitted transforms or serialized training dataset parameters and an aligned reference batch before interpreting results. Never fit a scaler to an evaluation window to fill this gap.

**Look-ahead risk.** The decoder list includes day of week, sentiment features, ATR and stock returns. Their realized future values would leak the answer. Establish how those columns were lagged, projected or masked during training. A declared timestamp cannot prove a feature was available. Confirm the horizon at the forecast origin and compare a held-out set of model inputs and predictions with the historical pipeline before relying on them.

The CLI exports `raw_by_horizon` with the input hash, model digest and preprocessing identifier. The earlier loader assumes quantiles of 2%, 10%, 25%, 50%, 75%, 90% and 98%. The config confirms seven channels without independently identifying the quantiles. Keep raw output separate from `--from-tft` and the trading inbox until its units, coverage and timing have been validated. There is no automatic handoff to the paper broker.

### Parity study for the original alpha and optimizer

Use a frozen panel and archived outputs to compare the two designs. These steps are research specifications. They do not govern paper orders in this release.

1. Compute `log(median / close) / sigma_h` using calibrated horizon uncertainty. Reject zero-width or crossed bands. Standardize by decision across the full eligible universe and clip outliers using frozen limits.
2. Within each decision, regress the score on market beta, sector exposures and standardized negative log capitalization. Use one intercept convention, remove duplicate exposures, and check rank and sample size. Compare residuals and weighted factor moments with the old pipeline. Never fit later dates into a prior decision.
3. Convert residual units to daily expected returns using `residual × idiosyncratic_daily_vol / sqrt(3)`. Estimate volatility from lagged realized factor residuals as a separate specification. The old routine pivots forecast log returns in this step. Record the difference instead of assuming parity.
4. Reproduce the original equity allocation with its diagonal covariance and L2 penalty first. Then compare shrunk covariance, cash-aware constraints, turnover, trading costs and exposure limits. Check gross and net exposure after rounding. The old Black–Litterman function is separate from the rebalance path.
5. Track equal weights, shuffled scores, raw TFT, residualized TFT and the composite against the same tradable universe. Attribute gains to ranking, sizing, execution or chance. Do not feed target share counts directly into an options order. Reprice the contract and measure delta, vega, theta and gap exposure.

### Built-in multi-model challengers & alpha optimization

**DeepGreen runs Tempus TFT (ONNX), NeoQuasar/Kronos-small (+ Kronos-Tokenizer-base), and amazon/chronos-bolt-small natively in Rust** (`src/models/tft.rs`, `src/models/kronos.rs`, `src/models/chronos.rs`, `src/research/signals.rs`), followed by causal factor residualization (market beta, SMB, sectors), EWMA idiosyncratic volatility scaling, Black-Litterman posterior updates, and constrained MVO (`src/research/alpha.rs`). Simulated historical backtests remain strictly isolated from Alpaca Paper tables.

A fair comparison would use one dated universe, identical decision cutoffs, the same third-session labels and the same costs. Freeze model revisions, hashes and pretraining cutoffs. Store one row per model, security, origin and horizon, including missing predictions and elapsed time. Report coverage, daily rank IC, forecast calibration, cost-adjusted spreads and drawdown per model. Compare only shared observations as a sensitivity check. Signal six currently stores one forecast per row. For an exploratory comparison of supplied predictions, isolate each model in its own study directory.

| Model | Inputs and implementation | Features to test |
|---|---|---|
| [Kronos-small](https://huggingface.co/NeoQuasar/Kronos-small) | Market-specific candlestick model with 24.7M parameters. Load `NeoQuasar/Kronos-Tokenizer-base` and `NeoQuasar/Kronos-small` from the [official repository](https://github.com/shiyu-coder/Kronos). Start with 128 completed daily bars, well inside the 512-token context | Three-session forecast return and rank, disagreement across seeded forecasts, signed interaction with the event |
| [Chronos-Bolt small](https://huggingface.co/amazon/chronos-bolt-small) | General pretrained time-series challenger. Use `amazon/chronos-bolt-small` on a single log-price series indexed by trading session | Median forecast and 10th–90th percentile width. Check realized coverage by volatility regime |
| Original TFT | Rebuild point-in-time inputs and target dates. When predicting decoder step three, do not also shift an already three-day-forward target | Baseline forecast rank, quantile spread and incremental value over the simpler models |

Run foundation models only on information available at the decision. Keep their historical results exploratory whenever the pretraining cutoff or training universe is uncertain. Evaluate fresh frozen predictions prospectively. Check model and dataset terms before deployment.

### Additional ranking experiments

1. Establish zero-prediction, sector momentum, gap-only, event-only and ridge baselines. Add a CPU LightGBM regressor with shallow trees, large leaves and validation-based stopping. Fit separate 3- and 10-session models. Use one slower BDC study.
2. Fit preprocessing inside each training fold. At each decision winsorize numeric features across that day’s eligible panel, retain missingness, and compute within-sector ranks where sample size permits. Obtain out-of-fold predictions before training a stacker.
3. Compare each model with and without legal facts, then with and without pretrained forecasts. Use date-level rank correlation, extreme-decile spread after costs, turnover and drawdown. Repeat with the original portfolio optimizer switched off.
4. Select the top and bottom deciles conditional on a verified fresh event, sign agreement with the event hypothesis and an unambiguous issuer. Score every issuer before filtering on option availability. If the event sample is sparse, publish uncertainty and abstain.
5. Translate residual forecasts into **absolute** stock scenarios by adding market and peer moves. A put can lose even when a stock underperforms a rising sector. Build joint stock and implied-volatility scenarios from earlier matched events, stratified by event family and volatility regime. Without adequate matched data, report sensitivity only.

## 6. Contract selection and pricing

### Trade rules to test

Treat the parameters below as initial hypotheses. Freeze them before each evaluation window. Read the [OCC options disclosure document](https://www.theocc.com/company-information/documents-and-archives/options-disclosure-document) and [standard equity contract specifications](https://www.theocc.com/clearance-and-settlement/clearing/equity-options-product-specifications) before considering real orders.

Section 7 gives the implemented controls. The built-in generator ranks contracts after model inference. An imported decision can supply a fixed candidate. Prefer a standard 100-share equity option with 30–60 days remaining, absolute delta near 0.45 and a tight spread. Break ties by distance from 45 days to expiry. Exclude adjusted deliverables, unmodeled binary events and windows with corporate actions. Plan to leave at least 14 days to expiry at the intended exit, then review exceptions manually.

**Instrument selection precedes affordability.** Choose one contract by the fixed ranking above per event. Save the rejection even if a cheaper contract exists. For scheduled paper orders, rank the chosen contract against eligible long stocks by stressed net return per dollar committed and break ties by ticker. Do not choose the winner using a future fill.

### Repricing the exit

Use the included American binomial engine for simple sensitivity tests. For a later pricing pipeline, cross-check against an independent implementation. Capture the spot, strike, actual expiry, rates, known dividend dates, borrow assumptions and a synchronized option midpoint. Fit IV by solving for the volatility that reproduces the midpoint. Check prices against intrinsic and upper bounds. Reject invalid roots and large disagreement with a second valuation calculation. Model announced discrete dividends explicitly or exclude the window, particularly for BDCs.

For each earlier matched event, replay the joint change in underlying price and IV over the intended horizon. Match moneyness and tenor. Reprice the same contract with the remaining life. Estimate exit bid by subtracting a conservative half-spread from theoretical value and flooring at zero. For stress, double the observed spread and shift IV down a further 10 volatility points where feasible. Include a no-bid scenario with zero liquidation proceeds.

```text
entry_debit = limit_price × multiplier × contracts
scenario_net_j = (exit_bid_j − entry_limit) × multiplier × contracts − all_fees
expected_net = sum(weight_j × scenario_net_j)
```

Set weights from training observations only and normalize to one. Require positive expected net in the base and doubled-spread cases. Report the IV shock and worst-case loss separately. When using observed ask and bid, do not deduct the same spread again. An at-the-money straddle price can provide a rough move benchmark to expiry. It is not a forecast for the next three sessions.

### Worked example of a correct forecast and a losing put

A fictional issuer discloses a material litigation reserve increase. After the disclosure the stock trades at $10. A $10-strike American put has 35 days remaining, 40% IV and a $0.46/$0.49 quote. After seven calendar days the stock is down 3% at $9.70 and IV is 24%.

| Scenario | Days remaining | Stock | IV | Model value per share |
|---|---:|---:|---:|---:|
| Entry | 35 | $10.00 | 40% | $0.4764 |
| Exit if IV held | 28 | $9.70 | 40% | $0.5853 |
| Exit after IV falls | 28 | $9.70 | 24% | $0.4215 |

The values use a 1,200-step Cox–Ross–Rubinstein tree with American exercise, a flat 4% continuously compounded rate and no dividends. A hypothetical entry at $0.49 and exit bid of $0.40 loses **$9 per contract before fees**. The $500 account would reject the $49 premium at entry. Keep the example in the uncapped research ledger.

Reproduce each valuation in the compiled Rust CLI. The two outputs per command use 1,200 and 2,400 time steps. Arguments are right, spot, strike, calendar days, annual IV and annual continuously compounded rate. The CLI uses **dollars per share** for spot and strike. The import schema uses integer cents.

```powershell
.\DeepGreen.exe --price put 10 10 35 0.40 0.04
.\DeepGreen.exe --price put 9.70 10 28 0.40 0.04
.\DeepGreen.exe --price put 9.70 10 28 0.24 0.04
```

This is a no-dividend, constant-volatility sensitivity calculation. It never sends an order, fills an order, or calculates the two net estimates in the import on its own.

## 7. Automation and execution

### Connect a dedicated Alpaca Paper account

Use the [Alpaca dashboard](https://app.alpaca.markets/) in **Paper** mode. Choose a dedicated account and configure $500 of simulated equity for this experiment. Verify equity, available cash, the options trading level, active orders and positions. A larger default account would distort reported account returns. DeepGreen defaults to a $500 capital ceiling. Settings can change that ceiling without changing broker balances or the historical comparison. The app cannot reset the account or move money. Avoid resetting an account with history. A reset or a change of account calls for a new data directory.

On Mac, use [Start-Paper.command](Start-Paper.command) from the checkout or place the script beside the extracted executable. Run `./Start-Paper.command Monitor` in Terminal. The script prompts for both credentials with hidden input and explicitly turns off submissions in Monitor mode. To change modes, stop the process first and replace `Monitor` with `Confirm` or `Automatic`. Only enable these modes after reviewing the controls below.

On Windows, the optional [Start-Paper.ps1](Start-Paper.ps1) launcher prompts locally for the paper key as the username and the paper secret as the password. It looks for the built program under `target\release` or beside the script. Stop an earlier process before restarting in a different mode. Start with the first command only.

```powershell
.\Start-Paper.ps1 -Mode Monitor
# Later, for manually confirmed paper orders
.\Start-Paper.ps1 -Mode Confirm
# Only for a supervised trial of scheduled paper orders
.\Start-Paper.ps1 -Mode Automatic
```

| Launch mode | Process environment | Effect after enabling **Sync paper account** |
|---|---|---|
| Direct launch without credentials | No key pair | Local research and optional SEC/Ollama only |
| Monitor | `DG_ALPACA_PAPER_KEY` and `DG_ALPACA_PAPER_SECRET` | Reads and reconciles the account approximately every 30 seconds |
| Confirm | Also `DG_PAPER_ORDERS=1` | Adds **Buy stock** and **Buy option** on the Signals tab and **Close at bid** for supported positions. Each manual submission requests confirmation |
| Automatic | Also `DG_PAPER_AUTOMATION=1` plus the separate **Allow scheduled stock and option entries and three-session exits** checkbox | Enables deterministic scheduled submissions as well as the manual controls. Saved preferences alone cannot arm orders |

The launcher sets environment variables in the current process for the duration of the command. The Rust client passes authorization headers through a pipe to system curl, removes paper keys from the child environment and disables curl configuration-file processing. Keep the parent shell private. Process environment values are accessible to sufficiently privileged software. Never put secrets in the repository, JSON imports, model prompts, scheduled task arguments or screenshots.

Open **Settings**, enable Alpaca sync and select the quote feed. Choose **Use indicative quotes** only for an explicitly labeled trial. Leaving it off requests OPRA. A denied feed blocks the option lookup. The independent IEX stock check still runs. **Sync Alpaca** updates the view. The app stores a hash of the account ID on the first successful reconciliation. An account change blocks synchronization in that directory. Confirm the identity and funding in the broker dashboard.

### Read-only checks and evidence

From a source checkout on macOS, run the following with your private environment file. For a packaged Mac use `./DeepGreen.app/Contents/MacOS/DeepGreen`. Windows users can run the same flags with `DeepGreen.exe`.

```bash
dg=./target/aarch64-apple-darwin/release/DeepGreen
"$dg" --env-file .env --paper-check
"$dg" --env-file .env --check-options indicative AAPL,F
"$dg" --env-file .env --generate-signals-live AAPL,AMD,F,MSFT --summary --feed indicative
"$dg" --screen-report
"$dg" --paper-health
```

**Account check.** `--paper-check` reconciles in memory using the saved account binding and pending IDs. It reports permissions, market state, clock agreement, risk pause and budget. It never records an order, advances the saved heartbeat or resolves a pending ID on disk.

**Affordability.** `--check-options` accepts `opra` or `indicative` and up to 20 US roots. The diagnostic checks both rights without a model, order, workspace change or directional selection. Use it during normal market hours. Check failure counts before interpreting a zero. With the original $9 spendable and whole-cent quote rules, the only qualifying bid/ask pairs are $0.07/$0.08 and $0.08/$0.09. Each pair must still pass size, timing, open-interest, maturity, delta and scenario checks.

**Test the model pipeline.** `--generate-signals-live` accepts an output path or `--summary`. The summary prints aggregate market coverage and stock sizes before evidence review under the $500 defaults. It skips the workspace and saves no quote files. Live CLI generation defaults to OPRA. Pass `--feed indicative` explicitly to use the modified feed.

**Generate a decision.** Review an exact public passage under **SEC filings**, then run signals. For an unverified observation with a signed event feature, verify it and use **Refresh prices** in its inspector. Verification writes a new immutable observation. It drops the old stock and option prices and preserves the event time. Subsequent runs can reuse the latest operator-approved event for up to 48 hours. They rebuild the forecast, allocation and quotes. A superseding unverified observation or withdrawal invalidates the old decision. Manual purchases always use the reviewed evidence path.

### Optional evidence for scheduled paper entries

Under **Settings → Alpaca Paper**, choose how automated signal runs evaluate evidence. Both preferences default to off in new workspaces. Neither preference starts the schedule or arms orders. The local brief schedule is independent. The reviewer runs before live signal generation when Autopilot is on or scheduled orders are armed.

| Local state | Result when both preferences are on |
|---|---|
| Configured local Ollama model available | Check archived SEC passages. A current human review takes precedence. Without a supporting passage there is no model-only entry |
| Connection refused or configured tag absent | Remove unverified event features before inference. A new live run can qualify on pure alpha, signed MVO weight and forecast direction alone |
| Review abstains, model is remote, response fails validation or probe is inconclusive | Block the automated evidence path. An unsupported answer cannot authorize fallback |
| Model returns before a fallback order | Stop that request and wait for a new signal run |

**Local filing review.** Enable SEC monitoring and the document archive with current issuer mappings. The worker checks up to three recent submissions per run, skipping amendments and ambiguous security mappings. It checks the source URL, accession, checksum, acceptance and retrieval times, then sends bounded excerpts to the configured loopback model without tools. A directional finding needs a verbatim passage, an event family and an explicit positive or negative change. Machine classification can be wrong even when the quotation matches. Inspect **Activity** and the signal inspector. Local assessments and abstentions are stored in `paper_reviews`. They never mark a row human-verified or create an event in the historical archive. A human review supersedes the machine assessment. An amendment can invalidate a prior assessment.

**Offline fallback.** Enable **Allow pure alpha and MVO entries when the local model is unavailable** to permit model-only candidates. The last daily bar must be from the current or previous exchange session. A recent human rejection or local abstention blocks fallback on that ticker. Unverified imports, demo data, old decisions and manual orders cannot use this permission. Saving preferences clears pending automated evidence, so run signals again.

**Direction and reservation.** Both new paths require agreement among signed pure alpha, optimized weight and forecast. A positive direction permits long stock or a long call. A negative direction permits only a long put. The model never sets quantities or broker instructions. The desk ranks eligible instruments by stressed net return per dollar, rechecks account state, evidence and limits under the reservation lock, and records the decision basis alongside the audit trail. The 15-minute decision window, quote refresh, position limit, risk pauses and exit rules still apply.

**Inspect the screen.** After inference the app checks all names on panels up to 20. Larger panels prioritize current human and local reviews, then use optimized weight and forecast strength to fill the first ten slots. All current reviewed names on the modeled panel are checked even if there are more than ten. An explicit refresh comes first. Each live decision uses that symbol’s receipt time. The contract screen records exclusions such as missing Greeks, quote skew, spreads and open interest. It selects by smallest spread, proximity to 0.45 absolute delta, proximity to 45 days, then strike, before considering affordability. Live scenarios fit IV to the observed midpoint and include the calendar days consumed by three trading sessions.

**Track results.** `--screen-report` summarizes saved symbol runs by feed and includes `prospective_capture` quantifying both how many timestamp- and liquidity-qualified contracts fit the `$10` opening budget (`$9` spendable, `ask <= $0.09`) and how many pre-affordability-selected contracts fit, strictly separated between `opra` and `indicative` (`<= 5s` quote freshness and `<= 2s` IEX skew). Repeated scans count separately. `--baselines-report` evaluates causal Section 4A litigation, Section 4B small-cap SUE, and Section 4C footnote baselines read-only without verifying unreviewed rows. Separate fields show affordability under the settings at each run, stock outcomes and linked paper order statuses and fills. Prepared inputs have a separate bucket. The export includes the individual screen reports and paper alert history. The standalone diagnostic never contributes to those totals.

### Broker interface

| Operation | Host and route | How the desk uses it |
|---|---|---|
| [Account](https://docs.alpaca.markets/us/reference/getaccount-1), [positions](https://docs.alpaca.markets/us/reference/getallopenpositions) | `paper-api.alpaca.markets/v2/account` and `/v2/positions` | Position and balance authority, account flags, level, cash, previous equity and high-water tracking |
| [Orders](https://docs.alpaca.markets/us/reference/getallorders-1) | `GET /v2/orders` with open and all filters, then [lookup by client ID](https://docs.alpaca.markets/us/reference/getorderbyclientorderid) | Up to 500 open and 100 recent orders per query. Resolve locally pending IDs separately |
| [Fills](https://docs.alpaca.markets/us/docs/account-activities) | `GET /v2/account/activities/FILL` | Descending pages of 100, deduplicated by activity ID. Stops at known history or a short page. An unresolved backlog after ten full pages fails the sync |
| Session | `GET /v2/clock` and `GET /v2/calendar` | Require an open market and a broker timestamp within 30 seconds of the local clock. Use exchange dates for the scheduled exit |
| [Stock asset](https://docs.alpaca.markets/us/docs/fractional-trading) | `GET /v2/assets/{symbol}` and refreshed IEX bid/ask | Check tradability and fractional support. A fractional order cannot be rounded up to a whole share |
| Contract and quotes | `GET /v2/options/contracts/{symbol}` on paper, then `data.alpaca.markets/v2/stocks/quotes/latest` and `/v1beta1/options/quotes/latest` | Verify terms, open interest and IEX/option timestamps. Build a standard option symbol from expiry, right and strike |
| [Submission](https://docs.alpaca.markets/us/reference/postorder) | `POST https://paper-api.alpaca.markets/v2/orders` | One long stock allocation or one option contract, DAY limit, `buy_to_open` at the refreshed ask or `sell_to_close` at the refreshed bid, with a reserved client ID |

The latest broker view, recent orders, fill activity, compact positions and a per-minute equity history are cached locally. These requests are successive observations. They do not form an atomic broker snapshot. Use a single writer and a dedicated account. The UI flags snapshots older than 90 seconds. Treat stale state as unknown and verify any discrepancy in Alpaca. The export contains stored orders, fills, intents, equity marks, research and recent review material. It is not a broker statement or tax record.

### Position sizing and risk settings

**Settings → Paper risk** applies to manual and scheduled entries. Keep the original defaults for the $500 study unless intentionally running a different trial. Higher capital, entry, daily loss or drawdown limits and lower cash reserves require explicit confirmation against the saved values. Lowering a limit leaves existing orders and holdings alone. Broker cash, equity and restrictions always apply. Historical backtests use their own configuration.

| Parameter | Default | Effect |
|---|---:|---|
| Capital ceiling | $500 | Use the least of available cash, equity and this ceiling |
| Per entry | 2% | Round the resulting budget down to whole cents |
| Cash reserve per entry | $1 | Deduct from the budget before buying. The reserve is separate from actual charges |
| Daily loss pause | $10 | Block entries when equity is down at least this much from previous equity |
| Peak drawdown pause | 6% | Block entries when flat cash capped at equity is at or below 94% of the observed equity peak |

**Long stock.** Require positive pure alpha, a positive MVO weight, a positive signed score and positive base and stressed net. The stock target is `floor(capped_capital_cents × (1 − optimizer_reserve_fraction) × opt_weight)`. The optimizer reserve defaults to 2%. Use the lesser of the target and spendable budget. Divide by the observed ask and round down to nine decimal places for a fractionable asset or whole shares otherwise. Targets below $1 are rejected. For example a 1% weight on $500 gives a $4.90 target, or 0.049 shares at $100. A 10% weight is capped at $9, or 0.09 shares. An improving ask cannot increase the approved quantity. Changing optimizer settings requires a fresh stock decision.

The stock base scenario uses the smaller of the absolute model log-return forecast and the residual projection over three sessions, bounded to ±0.35. Stress subtracts one horizon-scaled idiosyncratic standard deviation and doubles the spread. The estimated exit bid is rounded down. The modeled net is the price difference times quantity, rounded down to cents. Broker fees and actual fills can differ.

**Long option.** One standard call or put costs `ask_cents × 100`. It must fit the spendable budget and have positive base and stressed net estimates. Default stress uses a 10-point IV reduction and twice the spread. Stock weights never scale up the number of contracts.

### What must pass before entry

1. Require an active, unrestricted, flat paper account, no working or unresolved order, no entry pause and an open session. Options also require trading level 2 or higher.
2. Require a decision within 15 minutes and after the last fill. Require signed reviewed evidence at most 48 hours old unless the scheduled offline fallback applies. The original quotes must be valid at decision time. **Check quote** can indicate a decision eligible for a fresh check. Any failed original quote requires a new decision.
3. Confirm a stock is active and tradable and that fractional support still matches the order. An option must have a simple root, matching strike, expiry and right, American style and size 100. Check deliverables when supplied. Require 30–60 days to expiry, at least 100 open contracts with an interest date within seven days, and absolute delta between 0.30 and 0.60 aligned with the score and right.
4. Require positive bid, higher ask, sufficient size, and a spread within $0.05 and 15% of midpoint. Refresh immediately before reservation. No quote may be over five seconds old. The option and IEX timestamps must agree within two seconds. The limit cannot exceed the researched ask. An option keeps the decision’s delta and scenario estimates.
5. Recheck settings, broker state, current decision, event revision and age, budget, pending reservations and quote times inside the reservation transaction. The desk never falls back to a market order.

### Automatic paper rules and failure handling

Starting full automation schedules signals and monitoring. It cannot grant scheduled order permission. Select the separate Settings switch for stock and option entries and exits. Older options-only preferences need fresh approval. Both process switches are still required, and the **Pause entries** control blocks buys while preserving exits.

When flat, the desk compares every eligible stock and option on the latest observations. It divides stressed net cents by committed cents, then breaks ties alphabetically by ticker and action. The highest-ranked candidate gets a fresh check. A failed check may leave the account flat. One entry or exit reservation that UTC day blocks further automatic entries, including after cancellation. Both buy paths use the same observation ID to prevent duplicate entry.

An automatic exit requires one long position with an exact, available quantity and a matching locally reserved filled purchase in recent broker orders. It targets the third trading date after the fill, at or after the original UTC time of day. An early close, DST shift, unavailable quote or offline computer can change the holding period. The next eligible open session can trigger the check. At most one scheduled sell attempt is reserved per UTC date. This includes holdings entered in confirmation mode. A manual close remains available during an entry pause.

| Failure or intervention | Result and operator response |
|---|---|
| Timeout or rejection with unknown broker state | The intent was written before POST. On sync, match the original client ID. Unknown IDs block orders. Check Alpaca before taking further action. Do not delete the reservation, change IDs to resubmit or assume a 404 proves no fill |
| Restart after submission | The pending intent survives. Reconnect the same paper account and reconcile. An accepted request has no P&L until broker records change |
| Partial fill, unavailable bid, missed exit or near expiration | Check the broker directly, handle working orders and confirm position quantity. The application has no cancel, roll, exercise or do-not-exercise command. A limit order may remain unfilled |
| Need to stop entries | Use **Signals → Pause entries**. This leaves existing orders and scheduled exits in place. Cancel open orders in Alpaca if required. To stop scheduled submissions, disable automation and restart in Monitor |
| Lost data source, prolonged outage or mismatched holdings | Stop automatic operations. Check Alpaca directly, reconcile each ID and compare the exported ledger with the dashboard. Outstanding DAY orders may remain active after shutdown |

### Daily and weekend routine

| Timing while running | Action |
|---|---|
| Every second | Check the optional inbox for completed files |
| Approximately every 30 seconds | Reconcile Alpaca if enabled and check schedule thresholds. Busy workers skip overlapping starts |
| Every 10 or 30 minutes | Poll opted-in SEC issuers and preserve new accessions |
| Every 60 minutes by default with full automation enabled | Generate signals, optimize allocations and refresh quotes. Settings accepts intervals from 5 to 1,440 minutes |
| Monday–Friday at or after 13:00 UTC | One scheduled local agent brief if enabled, 8 a.m. Eastern standard time or 9 a.m. Eastern daylight time |
| Saturday at or after 15:00 UTC | Store the latest weekly research snapshot. If enabled, generate one agent review, 10 a.m. Eastern standard time or 11 a.m. Eastern daylight time |
| Sunday or on demand | Review source excerpts, missing data and broker discrepancies. Export before the next snapshot replaces the previous one |

An application start later on the same day can catch that day's threshold. Missed days are not replayed. A failed scheduled model run may need a manual retry. Reports can run on exchange holidays. Order checks separately require an open Alpaca clock. No missed report or job is a reason to backdate an order.

During a 9–5 workday, use the morning review to inspect overnight filings, stale inputs and existing exposure. Check the broker directly after work for unfilled orders and any option approaching expiration. Avoid an automatic position if you cannot supervise a failure. Keep the machine awake and connected for scheduled work.

**Desktop alerts.** Enable notifications under Settings and allow system notifications. The first reconciliation establishes the history baseline. New broker fills and negative order transitions enter the local journal. Subsequent polls suppress repeated notices for the same incident. Check **Alpaca Paper → Paper alerts** for partial fills, working exits, an unlinked holding, a missed exit session, an option with 14 or fewer days remaining, feed problems or risk pauses. Notifications contain fixed text and stay on the local computer. A successful OS handoff cannot prove the notification was displayed or read. The calendar estimate is advisory. Actual exits use the broker’s clock and dates.

**Independent check.** Run `--watch-paper [--data PATH]` in a separate terminal for local desktop warning and recovery messages if the workspace becomes inaccessible or the scheduler heartbeat exceeds 90 seconds. It checks every 15 seconds and stops with Ctrl+C. `--paper-health` prints credential-free JSON and returns nonzero when attention is needed, including a disabled or stale sync. Neither command starts the trading loop or changes the workspace. The watcher cannot warn during sleep, a power loss or its own shutdown.

An optional [Windows Task Scheduler](https://learn.microsoft.com/en-us/windows/win32/taskschd/task-scheduler-start-page) logon trigger can start `DeepGreen.exe --headless` as the current user. Use one instance, a fixed working directory and the same data path. This suppresses the desktop window. It does not supply credentials or install a Windows service. Use the interactive launcher for broker sessions unless a trusted local secret manager injects credentials at startup.

### Data protection and recovery

The native application trusts the signed-in operating system account. SQLite is unencrypted. Use a private user profile, disk encryption and restricted directories. Keep the dashboard off network shares and public tunnels. Stop the app and copy the entire data directory including any WAL files before migrations. Restore to a separate path in monitoring mode, verify the bound account, then review the first sync against Alpaca. Never let two installations operate the same account.

## 8. Validation and rollout

### First weekend

1. Build and run `--self-test`. Inspect the isolated sample, issue a local daily and weekend report, and verify the agent returns evidence gaps. Test JSON import and duplicate rejection in a disposable directory.
2. Connect a dedicated account in Monitor. Compare cash, equity, prior equity, working orders, positions and fills with Alpaca. Confirm the selected data feed, quote latency and paper option permissions. Keep execution disabled until the account matches.
3. Inspect two comparable public filings and manually prepare an evidence record. Save the observed decision time and missing values. Add the outcome after the third session. Check that future outcomes cannot appear in the earlier study.
4. Run the three pricing scenarios in section 6. Reconcile a supervised paper order only if a genuinely eligible candidate exists. Verify the client ID, acceptance, eventual fill or cancellation and restart recovery before testing automatic mode.
5. Compare the dated export against the prior week. Document how many names failed evidence, affordability or liquidity checks. Treat no eligible trade as a valid result.

### Historical replay

The executable supports point-in-time historical replay from the sample, uploaded JSON or workspace archive. Check chronology for the actual study and inspect coverage. The sample clock is a UI fixture.

The replay specification is to stream decision-time versions in order, freeze the eligible universe, run each model against the same cutoffs, and apply a separate historical execution model to time-stamped quotes. Preserve missing quotes, unfilled limits, partial fills, feed, fees, corporate actions, cash, open exposure and exercise handling. Historical simulated fills belong in a separate research dataset. They must never enter the Alpaca order or fill tables. Historical coverage and [paper execution assumptions](https://docs.alpaca.markets/us/docs/paper-trading) limit any inference about live performance.

### Evidence required before using capital

- **Chronology.** Test late filings, revised EPS, missing timestamps, daylight-saving changes, early closes, renamed tickers and revised borrower matches. Append future data and verify earlier features and order intents remain byte-identical.
- **Extraction.** Blind-review at least 100 changed and unchanged examples before trusting automated classification. Report counts, precision, recall and abstention by event family. Target at least 95% precision on high-severity flags and no unsupported financial amounts accepted. Sparse categories stay under manual review.
- **Walk-forward research.** For data-rich families start with 24 months of training, three of validation and three of testing, rolling quarterly. Purge every training label whose holding interval overlaps the next fold. Keep related matter versions together or exclude spillovers. Apply an additional gap when shared inputs or labels warrant it. Use longer windows for sparse BDC events.
- **Random controls.** Run at least 1,000 shuffled or matched portfolios preserving sector, date, volatility, liquidity, holding period, position count and approximate turnover. Keep the same optimizer and transaction-cost rules. Compare with equal weighting, broad market, matched peers and the original TFT. Revisit the earlier DeepGreen result in which random signals sometimes won.
- **Uncertainty.** Report date-block bootstrap intervals with blocks at least as long as overlapping holds, concentration by issuer and matter, and sensitivity to the best five events. Record all variants tried. A few selected winners do not establish an edge. See [Bailey et al. on backtest overfitting](https://escholarship.org/uc/item/4hn4t174).
- **Execution.** Show gross and net P&L, premium loss, drawdown, costs, unfilled exits, approval delay and rejection counts. Break down the conversion from verified events to optionable issuers, liquid contracts, affordable contracts and fills. Separate account P&L from research expenses and show their combined effect.
- **Prospective check.** Freeze rules before live observation. Require positive net results versus controls across multiple windows, resilience to delayed fills and wider spreads, and no unresolved order-state failures. If the sample is too small or the uncertainty interval includes zero, continue paper trading. Five months can be insufficient.

### January–May 2027 milestones

| Month | Deliverable | Continue only if |
|---|---|---|
| January | Timed filing ledger, hand-labeled examples and dedicated Alpaca Paper account | Every event links to evidence and old decisions replay correctly |
| February | Litigation, footnote and earnings baselines, prospective quote capture | Timestamp and feed tests pass. Quantify how many contracts fit $10 |
| March | Form 4 clusters, BDC matching and pretrained challengers | Each added component improves held-out performance or remains experimental |
| April | Frozen shadow portfolio and fault-injection tests | Stale data, repeated messages, restarts and missing acknowledgments cannot duplicate exposure |
| May | Independent review of the three ledgers | Separate a useful research signal from a viable trade and a viable $500 account |

**Decision for the summer.** If the underlying signal survives but options underperform, retain the signal and retire the option overlay. If options work only in the uncapped ledger, report the capital constraint. If randomized controls remain competitive, stop optimizing the execution layer and revisit the event labels. Keep the account in cash whenever the evidence is inconclusive.
