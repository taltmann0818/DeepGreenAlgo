# Tempus v3.2 · NextGen (T7T8 + T11)

The Rust app uses NextGen for the Tempus component of file, desktop and scheduled forecasts. With all three models available the weights remain 40% Tempus, 30% Kronos-small and 30% Chronos-Bolt-small. Each forecast depends on the other eligible symbols in the same request. Changing the watchlist can change the forecast for a stock whose own history is unchanged.

## Check the package offline

From the repository root, with the built executable on your path and CPU ONNX Runtime 1.22.1 available, use new output paths for these commands.

```sh
DeepGreen --no-env --tft-v32-check Models/Tempus_tft
DeepGreen --no-env --generate-signals-example daily.json
DeepGreen --no-env --tft-v32-run Models/Tempus_tft daily.json forecasts.json
DeepGreen --no-env --generate-signals daily.json signals.json Models
```

The check compares a two-stock fixture with reference quantiles. The example uses synthetic bars and missing CFTC history. The standalone runner emits all horizons. The ensemble records `tempus-v3.2-nextgen` in `models_used`. A missing runtime, wrong graph, invalid peer panel or invalid output stops the default forecast. To compare saved files use `--generate-signals-v31` for T2-17 or `--generate-signals-v3` for the original graph. Each version requires its own input timing. The prepared-tensor `--tft-run` and historical `--enrich-backtest` remain on the original v3 contract.

## Prepare one decision

- Use a single `SignalStudyInput` JSON object with `as_of` in Unix seconds from 2026 onward and no later than the current clock. Include 2 to 4,096 distinct symbols in `tickers`. The standalone file limit is 128 MB.
- Each ticker needs `ticker` and `bars` with positive finite `open`, `high`, `low`, `close`, `volume` and a Unix timestamp `at` at the scheduled New York session close. Supply 128 consecutive completed sessions, including early closes, ending at the latest close at least 60 seconds before or at the decision. The adapter ignores older history and future bars. Gaps, duplicate closes and partial candles in the window invalidate a file. Provider intake excludes incomplete histories before assembling the peer set.
- Optional `cftc_043602` records carry `date` (YYYY-MM-DD), `known_at` (local receipt in Unix seconds), `value` (leveraged money long minus short divided by open interest in Treasury futures) and `change` (difference from the preceding report, in ratio units, zero if unavailable). Use contract 043602, futures only. The app reads locally archived receipts. The standalone live CLI has no workspace history and uses the missing flag.
- For each encoder close plus 60 seconds, use the latest report available by that cutoff, respecting corrections and a floor of 09:30 New York time on the Monday strictly after its report date. Reports older than 14 calendar days are stale. Missing or stale history gives `[0,0,0,1]`. The standalone runner reports the number of missing sessions and the ensemble records a warning.

## Inference contract

The [manifest](manifest.json) pins the graph, training statistics and feature order. Rust embeds it when compiling and checks the 725,511-byte ONNX graph against SHA-256 `a6e7066470eafded954906b0b6e16ac98be6dfab6e9631b7ddf1afcae510626f`. All tensors use float32. Run all peers together in one batch.

| Input | Shape | Meaning |
| --- | --- | --- |
| `x` | n × 33 × 27 | Inverse hyperbolic sine of unclipped per-symbol z-scores over 30 encoder sessions. Length stays 30. Sentiment stays zero. The next three rows contain only length and standardized trading weekday after the same transform. |
| `static` | n × 3 | Standardized logs of 20-session realized volatility, five-session relative ATR and dollar volume |
| `sigma20` | n × 1 | Root mean square of 20 daily log returns, bounded to 0.005–0.25 |
| `regime` | n × 4 | Standardized cross-sectional medians of ATR, realized volatility, trend magnitude and Bollinger width |
| `cftc` | n × 30 × 4 | Standardized positioning, change and age in days, plus missing flag |

The graph returns `log_return[n,3,7]` relative to the last close at one, two and three sessions. The quantiles are 2%, 10%, 25%, 50%, 75%, 90% and 98%. The corrected export orders the tails outward from the fixed median. Rust rejects nonfinite values and crossings at any horizon. The ensemble takes the third median directly and divides the 98%–2% width by 4.1075 for its dispersion estimate, floored at 0.0001.

## Evidence and limits

[NextGen run](https://forge.coreweave.com/wandb/taltmann0818-wake-forest-university/DeepGreen/runs/e512c01f) used seed 29, epoch 3. Training origins ran from January 2, 2024 through May 30, 2025. Validation ended in December 2025. The combined architecture uses differential attention, static scale, volatility scaling, cross-sectional attention, a mixture of experts and CFTC context. The quantile correction changed inference only.

The [2026 exploratory report](https://forge.coreweave.com/wandb/taltmann0818-wake-forest-university/DeepGreen/reports/Exploratory-2026-NextGen-TFT-architectures-vs-Seed-29-and-T2-17--VmlldzoxODQ1MzEzMg==) covers a reused period that influenced architecture selection. Its stock research simulation returned +2.54% net with 5 bp each way and 3% annual short borrow. At 10 bp each way it returned −5.39%. Paired intervals against both frozen controls included zero. Neither native options ledger had fills. The study missed its comparison gates.

The corrected replay had zero crossings in 828,199 forecasts. On Apple Silicon the Rust adapter exactly reproduced 217,350 saved quantiles across 10,350 stock-date forecasts on January 2, June 17 and December 11, 2026. This checks implementation parity. The research panel used split-adjusted SIP history and reconstructed availability. The app's watchlist, IEX coverage, CFTC receipt history, model blend and execution rules differ. Independent prospective validation with archived receipts and executable quotes remains outstanding. This package changes forecast selection only. Paper permissions and review requirements are unchanged.
