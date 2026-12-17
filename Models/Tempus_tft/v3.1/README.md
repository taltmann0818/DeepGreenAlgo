# Tempus v3.1 · T2-17

This package provides opt-in CPU inference for daily files. The graph is the unchanged export from the latest expanding fold of the 164-symbol study. Seed 17 had a separate fit for each fold. Fold 3 used the most training history, with 59,282 training rows through July 3, 2018. Validation selected epoch 13 of 18 before early stopping. The final validation label was available on the reconstructed clock on October 17, 2018.

The [manifest](manifest.json) pins the graph, source checkpoint and ordered input features. The Rust loader checks the 286,758-byte graph against its own SHA-256 constant before creating the ONNX Runtime session. The weights are self-contained. CPU ONNX Runtime 1.22.1 is the only model runtime required.

## Use from the repository root

```sh
./DeepGreen --no-env --tft-v31-check Models/Tempus_tft
./DeepGreen --no-env --tft-v31-run Models/Tempus_tft daily.json forecast.json
./DeepGreen --no-env --generate-signals-v31 daily.json ensemble.json Models
```

The first command compares a synthetic history with a numerical reference. The second runs only Tempus. The third uses v3.1 for the TFT component of the existing file-based ensemble and records `tempus-v3.1-t2-17` in `models_used`. To select v3 use `--generate-signals-v3` with the original model directory. The app, scheduled jobs and `--generate-signals` now use [v3.2 NextGen](../v3.2/README.md). Historical enrichment retains v3. The original `--tft-run` accepts prepared v3 tensors and uses a different output contract.

## Input and timing

Use a `SignalStudyInput` JSON object with an integer Unix timestamp `as_of` and a `tickers` array. Supply 1–256 unique tickers. Each entry needs `ticker` and `bars`. Each bar needs `at` (scheduled NYSE close in Unix seconds), `open`, `high`, `low`, `close` and `volume`. Use consistent split-adjusted daily bars available by the decision time. Verify issuer identity, corporate actions and receipt times upstream. A close timestamp alone cannot establish availability.

Set `as_of` to exactly 60 seconds after the last close, after the validation cutoff and no later than the current time. The adapter ignores future bars, sorts the rest and requires 128 consecutive sessions ending at that close. Missing, duplicate, off-close or invalid bars in the window fail the batch. The built-in exchange calendar includes explicit overrides for the December 5, 2018 and January 9, 2025 closures. Check future exceptional closures and early closes before use.

## Tensor and output contract

The Rust adapter computes technical indicators over the trailing 128 sessions, then standardizes each feature over the final 30 encoder rows using population moments and clips z-scores to ±5. The length column is 30. Event channels are zero. The three decoder rows carry only length and standardized future trading weekdays. Sector, external scalers and v3 target scales do not enter the graph.

The graph consumes float32 `x[n,33,27]` and returns float32 `log_return[n,3,7]`. The output already includes the training scale. Each row of `log_return_by_horizon` gives cumulative log returns from the last close to session 1, 2 or 3, ordered by quantile (2%, 10%, 25%, 50%, 75%, 90%, 98%). Convert a quantile to price with `last_close * exp(q)`. The ensemble takes the session-3 median directly and estimates three-session sigma as `max(0.0001, (q98 - q02) / 4.107497821263645)`. Nonfinite or crossed quantiles fail the batch. No fallback to another graph occurs.

## Evidence and limits

On 8,578 development forecasts across 63 sessions from October 25, 2018 through January 28, 2019, Rust preprocessing and CPU inference reproduced the saved PyTorch outputs within 5.22 × 10⁻⁸ absolute log return. There were no session-3 median rank reversals outside a 10⁻⁷ tie tolerance.

The [exploratory run](https://forge.coreweave.com/wandb/taltmann0818-wake-forest-university/DeepGreen/runs/ebd5a7f2) used reconstructed clocks. Seed selection followed inspection of the results. In fold 3, the nominal 80% and 96% bands covered 64.8% and 88.8% of outcomes. Across seeds and folds, both the RankIC and net spread improvement intervals included zero. The locked dates remain sealed. Review current data availability, calibration, independent validation and contract replay before considering automated use.
