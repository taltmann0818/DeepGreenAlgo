# DeepGreen 0.3.0 · Data Collection & Evidence Archive

## Start the January pilot

1. Stop any earlier instance. Back up the existing data directory before upgrading. From the checkout, run `./Build-macOS.sh` or use the Apple Silicon package. Run only one instance against an account.
2. Keep a private `.env` beside `Start-Collection.command`. Use `.env.example` as a template. Set `DG_SEC_USER_AGENT` to your name and contact email or enter it in Settings. Massive reconciliation uses `DG_MASSIVE_API_KEY`. Market capture uses Alpaca Paper credentials for contract metadata and the market data pair if present. Check your provider's retention terms before recording.
3. Run the commands below. The launcher forces both paper write switches off. The environment check prints configuration status only. The optional network check uses the supplied public CIK and ticker to test Massive, IEX, indicative option snapshots and corporate actions. It does not place orders or save a study.

```bash
./Start-Collection.command --check-env
./Start-Collection.command --check-collection 320193 AAPL
./Start-Collection.command
```

On Windows, run `.\target\release\DeepGreen.exe --env-file .env` with both paper switches set to 0 or use the Monitor launcher. For a single index page use `DeepGreen --env-file .env --fetch massive-filings 320193 index.json`.

## Configure the cohort

Under **Settings**, enter up to 20 CIKs and the corresponding issuer mappings. Enable **Monitor SEC submissions**, **Archive complete filings** and the feeds you want. Mappings are operator-reviewed. Enter one line per security in this order.

```text
CIK | ticker | sector | size group | share class | aliases | subsidiaries
```

For example, `320193 | AAPL | Technology | Large | common`. Keep the same class across a ticker rename. Supply sector and size groups before collecting outcomes. A change creates a new dated mapping. The model watchlist is independent of the collection list.

Select **Use indicative quotes** for the indicative feed or leave it off for entitled OPRA access. Enable **Sync paper account** only for the dedicated paper account. Reconcile cash, permissions, open orders, positions and fills in Monitor mode. Save. Check **SEC filings** for coverage, failed downloads, the review queue and backups. Full automation, model weights and Ollama are optional for collection. Keep the machine awake and the process running.

## Coverage

| Job | Timing and limitations |
|---|---|
| Discovery | Check the SEC recent array every 10 minutes with archiving enabled. The optional [Massive EDGAR index](https://massive.com/docs/rest/stocks/filings/index) reconciles daily with a two-day overlap. Its checkpoint advances after the final page. The default document history window is 365 days. Both sources use the supported forms in Section 2 of the implementation notes. |
| Evidence | Fetch up to 40 complete public SEC submissions per pass, newest first. Files include embedded exhibits and ownership XML. Store raw bytes, SHA-256, URL, source sightings and UTC clocks. Failed downloads retry with backoff. The single-file limit is 128 MB. Very large or unavailable submissions need follow-up. |
| Stocks | Sample IEX approximately every five minutes during regular sessions, increasing to about every 30 seconds from 10:13 to 10:30 ET. Freeze the daily panel on the first pass from 10:15 up to 10:20 ET. Report missed sessions. |
| Contracts | During the same 10:13–10:30 window, request [contract metadata](https://docs.alpaca.markets/us/reference/get-options-contracts) and [chain snapshots](https://docs.alpaca.markets/us/reference/optionchain) about once a minute, one pass at a time. Capture 14–60 days to include exits. Entry selection requires 30–60 days. Keep both sides, sizes, feed, receipt and source times, Greeks, open interest, contract terms, missing snapshots and expensive contracts. Sequential requests and stale data can leave no eligible contract. |
| Outcomes | Use a fixed sector and size group with at least two other issuers or the prespecified SPY fallback. Sample the first available IEX midpoint strictly after the decision and the same Eastern time three sessions later. Allow at most 180 seconds per leg. A missing leg or detected corporate action leaves a gap. Check [corporate actions](https://docs.alpaca.markets/us/reference/corporateactions-1) before writing labels. Late provider corrections need review. The job covers the fixed daily panel. Imported decisions need matching outcomes. |

## Review and replay

Open **SEC filings → Review queue**. Select an exact source passage. Choose a family and finding. Supply a signed score for changed disclosures, a public note and, if applicable, the original CIK/accession key for an amendment. Use **All documents** to revisit a filing.

A filing title has no score. The review stores a normalized text span and the original document hash. A successful public document retrieval conservatively bounds publication time. Only verified timing plus manual review can produce a prospective event. Ambiguous examples, missing timestamps and filings reviewed more than 48 hours after acceptance stay in quarantine. New revisions apply only from their availability time. Run **Backtest → Workspace → Verify chronology** before interpreting results.

## Backup and recovery

The dashboard export is a summary. The full SQLite snapshot includes evidence, reviews, mapping versions, samples and the account ledger. The app uses `VACUUM INTO` and verifies the copy with `quick_check`. Keep space for the working database and backups. Two automatic daily snapshots are retained under `backups/`. Manual snapshots are separate. Protect the unencrypted data and keep an independent backup.

To restore, stop the process, leave the original directory intact, and copy a verified snapshot into an empty private directory as `deepgreen.sqlite3`. Start with `./Start-Collection.command --data PATH`. Check coverage, paper identity and workspace chronology. Never mix an old WAL with a restored database.
