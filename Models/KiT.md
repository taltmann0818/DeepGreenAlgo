# KiT FP8 and Tempus TFT

The default forecast gives equal weight to [Tempus v3.2 NextGen](Tempus_tft/v3.2/README.md) and KiT. Both models must produce finite three-session forecasts with positive dispersion for every ticker. Failure stops the request before optimization. The standalone TFT tools still work independently.

## Install and check

Place the exported file `KiT_step_market_284M_fp8.onnx` directly in `Models/`. It is an external weight file, excluded from Git. A source checkout needs this file before it can generate ensemble signals or build the full distribution. The macOS and Windows packagers include it and the model notices.

| Property | Expected value |
| --- | --- |
| Source | [KiT-L checkpoint and training period](https://github.com/Luciferbobo/KiT/tree/78c77f9bb44b7829162644966a2828c95c982d00) |
| Export | EMA weights from `KiT_step_market_284M.pt`, ONNX opset 19, fixed three-session velocity output |
| Source checkpoint SHA-256 | `7637d62c76ab9cce78de04a439f952b25c2a427cd46d4292d4ad9511633ed0b7` |
| File size | 292,189,890 bytes |
| SHA-256 | `9fa8f34d9245417e95674922ffe23b5a0a95d467d742641d0b6f0015c6c19fa8` |
| Archive ID | `kit-284m-fp8-us-d1-v1` |

With a trusted CPU ONNX Runtime 1.22.1 beside the executable or at the absolute path specified by `DG_ORT_LIBRARY`, run the offline check from the project root.

```sh
./DeepGreen --models-check Models
```

The check verifies both graph digests and compares synthetic model outputs with numerical references. The KiT export stores large matrices as row-scaled E4M3FN weights. Cast and multiplication nodes restore FP32 for inference. Allow memory for the expanded graph. Rust limits the process to one active KiT session and reuses it across the request.

## Forecast contract

- Supply 128 consecutive, valid US daily OHLCV bars per stock, stamped at session close and available by the decision time. The last session must have closed at least 60 seconds earlier and must follow the declared KiT training cutoff of December 31, 2025. Missing, duplicate or stale sessions fail validation.
- The first 64 bars warm up the five-session volume EMA. The final 64 produce log gap, body, upper wick, lower wick and relative volume tokens. The fixed US daily MAD scales in [kit.rs](../src/models/kit.rs) came from a small exploratory 12-stock calibration sample ending December 10, 2025. Their broader calibration remains unverified.
- KiT receives US daily calendar features for the context and the next three exchange sessions. Sector and instrument IDs are unknown. Two deterministic Gaussian draws and their opposites yield four paths. The SHA-256 counter uses seed 29, symbol and last close time. This sampler differs from NumPy's random stream. Four Euler steps integrate the predicted velocity from time one to zero.
- KiT returns the log ratio of the median terminal price to the last close. Dispersion uses the empirical 2nd to 98th percentile width of terminal log returns divided by 4.1075, floored at 0.0001. Four paths give a coarse estimate. The ensemble averages log returns and adds between-model disagreement to weighted within-model variance. The existing neutralization and optimization pipeline converts this into signal six.
- The v3 and v3.1 file switches change the TFT component only. Historical enrichment adds component and ensemble return-to-dispersion ratios for matched observations. It preserves the recorded signal slots and quotes. Standalone checks of older TFT fixtures remain possible.

## Rollout

Apply the additive [Azure schema update](../sql/azure_ops_schema.sql) before enabling telemetry on an existing installation. It retains historical forecast columns and adds nullable KiT return and dispersion columns. The offline checks do not validate trading performance. Review the upstream [AGPL-3.0 notice](notices/KIT_LICENSE) and checkpoint terms before redistribution.
