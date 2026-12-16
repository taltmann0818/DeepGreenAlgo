# Do credit markets improve Tempus TFT forecasts?

**Proposed study · 16 December 2026 · No training or performance claims**

Test whether spreads, bond breadth and Treasury positioning improve three-session forecasts. A shared series can affect issuer ranks through interactions. Measure calibration and ranking separately.

## Prepare the evidence

Use [the collection guide](../COLLECTION.md#credit-markets) and open this file under **Local agent → Open Markdown → Start experiment plan**. Export the plan. Preflight checks existing replay only. Refit and evaluate offline.

Freeze universe, features, prices, delistings, sectors, release evidence, snapshot hash, code and cutoffs. Use permitted public data locally. FRED's [ICE series notes](https://fred.stlouisfed.org/series/BAMLH0A0HYM2) describe a three-year window. Use verified vintages or wait for prospective coverage.

## Construct the panel

For each encoder session at 10:15 ET select the latest successful `credit_snapshots` row per source with `known_at <= cutoff`, ordered by known_at and id descending. Corrections enter at receipt. A report date alone never proves availability. For external vintages use the latest of public release, first availability to the study and processing time. Quarantine unknown clocks. Never reconstruct earlier snapshots from today's change field.

| Input block | Encoder values | Guard |
|---|---|---|
| FRED | Investment-grade and high-yield OAS in bp, their two changes, HY minus IG | Multiply source percent by 100 once. Use the gap only on matching dates. |
| FINRA TRACE | All-securities net breadth, change in breadth, log(1 + reported volume) | Breadth is (advances − declines) / (advances + declines). Check stable volume units and exclude subgroup rows. |
| CFTC TFF | Leveraged funds net position divided by open interest, change in this ratio | Use only 043602 Treasury note futures. Treat as rates exposure. No CDS inference. |

Changes compare consecutive available provider observations in the saved snapshot. Carry the latest reading until its report date is over five UTC calendar days old for FRED and FINRA or fourteen for CFTC. Add ten missing flags and four report ages in days. Cap ages at the respective limit plus one and use that cap for absent feeds. Fit scaling on training dates once per date, then fill missing standardized values with zero. Exclude all credit channels from future decoder inputs.

## Freeze comparisons before scoring

Keep the pinned 27-feature ONNX graph unchanged as a reference. Refit a control using the same 30-session encoder, three horizons, log-normalized Close target, sector encoding and seven verified quantiles. Use only completed bars known by the cutoff. Match preprocessing and pinball loss. Use AdamW at 0.0003, 30 epochs maximum, patience five and seeds 17, 29, 43. Record any reconstruction of training settings.

| Arm | Inputs beyond the refit control |
|---|---|
| A | None |
| B | Missing flags and ages alone |
| C, D, E | B plus FRED, FINRA or CFTC respectively |
| F | B plus all ten values, giving 51 continuous encoder inputs |

Pair every arm by seed and fold. Run one offline smoke batch first. Assert tensor order, finite outputs and identical prefixes after adding a future correction, a delayed report and an outage. Test a zero denominator, unmatched spread dates and a holiday. Stop on leakage or changed prefixes. Export candidates separately and require worker and ONNX median log-price agreement within 0.00001 on frozen examples.

## Decide once on unseen dates

Require 252 initial fitting sessions, 63 validation sessions, three successive 63-session development folds and a final untouched 126-session block. Reserve additional boundary dates. Expand training chronologically, purge overlapping labels and embargo three sessions at each split. Keep all issuers on one date together. Use only labels available at fit time. Require each feed fresh on at least 80% of dates per block. Below that threshold report coverage and defer the full comparison. Keep missing rows in every arm.

Primary loss is H3 mean pinball across quantiles on log closes, averaged over issuers within date, then dates and paired seeds. Compare F against A and B. Require at least 1% lower loss versus each on the locked block, with both paired 97.5% intervals for loss reduction above zero using 5,000 moving-block resamples of ten consecutive dates. Require positive improvement in at least two development folds against each. Report H1 and H2 loss, quantile coverage, crossings, daily Spearman IC and quintile spread in stock bp against peer-relative H3 returns. Reject if mean IC falls by more than 0.01 against A. Break down results by training-defined spread quartiles, sector and stale feeds. Treat C through E as diagnostic only.

Cap development at 54 fits plus 18 locked fits. Record failures, variants, costs, coverage and hashes locally. For optional replay use [run_trial](wandb_backtest.py) only with authorized tracking. Return one issuer_id, at, known_at and bounded option_signal per decision using the same frozen forecast conversion. Keep issuer evidence fixed. If tracking is authorized, log aggregate metrics, source coverage and hashes to W&B. Exclude licensed rows and credentials. Require chronology.passed, inspect quarantines, dual ledgers, matched controls, costs, concentration and delayed or widened quotes. Keep paper tables untouched. Replicate before deployment.
