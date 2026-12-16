# DeepGreen 0.3.0 · Data Collection & Evidence Archive

## Start the January pilot

1. Stop any earlier instance. Back up the existing data directory before upgrading. From the checkout, run `./Build-macOS.sh` or use the Apple Silicon package. Run only one instance against an account.
2. Keep a private `.env` beside `Start-Collection.command`. Use `.env.example` as a template. Set `DG_SEC_USER_AGENT` to your name and contact email or enter it in Settings. Massive reconciliation uses `DG_MASSIVE_API_KEY`. Market capture uses Alpaca Paper credentials for contract metadata and the market data pair if present. Check your provider's retention terms before recording.
3. Run the commands below. The launcher forces both paper write switches off. The environment check prints configuration status only. The optional `--check-universe` command previews coverage for the forecast screen or a comma-separated list. It uses the SEC contact in the environment or the Massive key. The Massive fallback can take several minutes. The optional AAPL check tests Massive, IEX, indicative option snapshots and corporate actions. Both checks are read-only.

```bash
./Start-Collection.command --check-env
./Start-Collection.command --check-universe UNIVERSE
./Start-Collection.command --check-collection 320193 AAPL
./Start-Collection.command
```

On Windows, run `.\target\release\DeepGreen.exe --env-file .env` with both paper switches set to 0 or use the Monitor launcher. For a single index page use `DeepGreen --env-file .env --fetch massive-filings AAPL index.json` or supply a CIK in place of the symbol.

## Configure the cohort

Under **Settings**, leave **Signal watchlist** at `UNIVERSE` and **Resolve CIKs from the signal watchlist** checked. Enter your SEC contact if needed. Enable **Monitor SEC submissions**, **Archive complete filings** and the desired feeds. Save. No manual CIKs, forecast run or paper orders are required.

The first SEC check uses the forecast screen of up to 150 equities. Every selected symbol is included before price-history, model and portfolio filters. `*` and `ALL` use the same screen. A custom signal list can contain up to 1,500 symbols. Live forecast runs save their selection for the next SEC check. After an hour without a fresh selection, the collector runs the screen independently. Without Alpaca access it uses the forecast's core list.

DeepGreen checks the [SEC ticker directory](https://www.sec.gov/files/company_tickers.json) once per Eastern calendar day. With Massive reconciliation enabled, the [Massive ticker directory](https://massive.com/docs/rest/stocks/tickers/all-tickers) is a fallback. **SEC filings** shows matched symbols, unique issuers, missing and ambiguous matches. Expand the CIK count to inspect the mapping. Separate classes keep their own market observations and share one issuer request. If the directory download fails, the previous mappings for the same watchlist remain in place.

For missing tickers, Massive reconciliation also checks the past year of filings for up to four symbols per pass. A unique CIK from a complete result qualifies for filing collection only. This keeps historical tickers out of the current market panel. Ambiguous matches require review. Rate limits can spread daily reconciliation across multiple passes.

**Optional extra CIKs and issuer overrides** accepts filing-only additions and corrections. An override takes precedence for its ticker. The format is one security per line.

```text
CIK | ticker | sector | size group | share class | aliases | subsidiaries
```

For example, `320193 | AAPL | Technology | Large | common`. Automatic matches use the forecast sector and an empty size group, so outcomes use SPY unless comparable groups are supplied. Automatic classes use `auto-<ticker>`. Keep a stable class in overrides across a known rename. Changes take effect prospectively. Disable automatic matching to use only manual entries.

Select **Use indicative quotes** for the indicative feed or leave it off for entitled OPRA access. Enable **Sync paper account** only for the dedicated paper account. Reconcile cash, permissions, open orders, positions and fills in Monitor mode. Save. Check **SEC filings** for coverage, failed downloads, the review queue and backups. Full automation, model weights and Ollama are optional for collection. Keep the machine awake and the process running.

## Coverage

| Job | Timing and limitations |
|---|---|
| Discovery | Check the SEC recent array every 10 minutes with archiving enabled. The optional [Massive EDGAR index](https://massive.com/docs/rest/stocks/filings/index) reconciles daily with a two-day overlap. Its checkpoint advances after the final page. The default document history window is 365 days. Large screens can take multiple passes to backfill. Check pending downloads, provider limits and local disk space. Both sources use the supported forms in Section 2 of the implementation notes. |
| Evidence | Fetch up to 40 complete public SEC submissions per pass, newest first. Files include embedded exhibits and ownership XML. Store raw bytes, SHA-256, URL, source sightings and UTC clocks. Failed downloads retry with backoff. The single-file limit is 128 MB. Very large or unavailable submissions need follow-up. |
| Stocks | Sample IEX approximately every five minutes during regular sessions, increasing to about every 30 seconds from 10:13 to 10:30 ET. Freeze the daily panel on the first pass from 10:15 up to 10:20 ET. Report missed sessions. |
| Contracts | During the same 10:13–10:30 window, request [contract metadata](https://docs.alpaca.markets/us/reference/get-options-contracts), [chain snapshots](https://docs.alpaca.markets/us/reference/optionchain) and a paired IEX stock quote about once a minute, one pass at a time. Capture 14–60 days to include exits. Entry selection requires 30–60 days. Keep both sides, sizes, feed, receipt and source times, Greeks, open interest, contract terms, missing snapshots and expensive contracts. Sequential requests and stale data can leave no eligible contract. |
| Company Facts | Up to 5 stale/missing issuer CIKs per SEC archive pass refresh SEC EDGAR XBRL Company Facts into the local `company_facts` table with receipt timestamps for causal GAAP EPS (`SUE`) and `Assets` lookups. |
| Capture & baselines | `--screen-report` includes `prospective_capture` quantifying qualified and pre-affordability-selected contracts fitting the `$10` budget (`$9` spendable, `ask <= $0.09`) strictly separated by feed (`opra` vs `indicative`) with `<= 5s` quote freshness and `<= 2s` IEX skew checks. `--baselines-report` evaluates Section 4A/4B/4C baselines read-only. |
| Outcomes | Use a fixed sector and size group with at least two other issuers or the prespecified SPY fallback. Sample the first available IEX midpoint strictly after the decision and the same Eastern time three sessions later. Allow at most 180 seconds per leg. A missing leg or detected corporate action leaves a gap. Check [corporate actions](https://docs.alpaca.markets/us/reference/corporateactions-1) before writing labels. Late provider corrections need review. The job covers the fixed daily panel. Imported decisions need matching outcomes. |

## Review and replay

Open **SEC filings → Review queue**. Select an exact source passage. Choose a family and finding. Supply a signed score for changed disclosures, a public note and, if applicable, the original CIK/accession key for an amendment. Use **All documents** to revisit a filing.

A filing title has no score. The review stores a normalized text span and the original document hash. A successful public document retrieval conservatively bounds publication time. Only verified timing plus manual review can produce a prospective event. Ambiguous examples, missing timestamps and filings reviewed more than 48 hours after acceptance stay in quarantine. New revisions apply only from their availability time. Run **Backtest → Workspace → Verify chronology** before interpreting results.

## Backup and recovery

The dashboard export is a summary. The full SQLite snapshot includes evidence, reviews, mapping versions, samples and the account ledger. The app uses `VACUUM INTO` and verifies the copy with `quick_check`. Keep space for the working database and backups. Two automatic daily snapshots are retained under `backups/`. Manual snapshots are separate. Protect the unencrypted data and keep an independent backup.

To restore, stop the process, leave the original directory intact, and copy a verified snapshot into an empty private directory as `deepgreen.sqlite3`. Start with `./Start-Collection.command --data PATH`. Check coverage, paper identity and workspace chronology. Never mix an old WAL with a restored database.
