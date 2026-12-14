# DeepGreen 2027

**DeepGreen.exe** runs a local dashboard for public-company research and Alpaca Paper options. Rust owns the schedule, screens, SQLite database and broker connection. A local Ollama model writes daily and weekend reviews. Only the Alpaca paper endpoint accepts orders. The sample is isolated and cannot transact.

[Implementation notes](DeepGreen_Implementation_Notes.md) · [Example observations](examples/study.json) · [Forecast input](examples/tft.json)

## Run on Windows x64

Use a current [Rust toolchain](https://rustup.rs/) with its Windows C++ build tools. From the repository root, run the following in PowerShell.

```powershell
.\Build.ps1
.\target\release\DeepGreen.exe
```

The build script runs the tests and the executable’s offline self-test. Alternatively use `cargo test --locked` and `cargo build --release --locked`. For a prebuilt copy, open `DeepGreen.exe` directly. The dashboard opens at [127.0.0.1:47631](http://127.0.0.1:47631/). Leave the console open. **Explore sample** has ten fictional symbols. No keys, model download or Python environment are needed to inspect it.

## Connect one service at a time

1. For local inference, install [Ollama for Windows](https://docs.ollama.com/windows), run `ollama pull qwen3:4b`, then use **Local agent → Check model**. Enable scheduled briefs in Settings. The model has no tools or order permissions.
2. To collect SEC filing links, enter an identifying contact with email and up to 20 issuer CIKs in Settings. The app collects metadata. Review source documents before supplying signed signals.
3. For the broker, stop the app and use `.\Start-Paper.ps1 -Mode Monitor`. Enter a dedicated **Alpaca Paper** key ID and secret locally. Enable paper synchronization in Settings and verify the account, positions and orders. Use `-Mode Confirm` only when ready for individual paper orders. `-Mode Automatic` also requires a separate in-app opt-in. See the guide for quote entitlements, controls, exit timing and recovery.
4. **Signals → Import JSON** accepts normalized observations and later peer-relative returns. Use a separate `--data` directory for fictional examples. A fresh verified option candidate with positive base and stress estimates is needed to open an order. There is no built-in, end-to-end signal generator.

The app uses Windows system curl for connectivity. Data lives in `%LOCALAPPDATA%\DeepGreen` unless overridden. Never commit local data or keys. The console must remain running for monitoring and scheduled actions. Check Alpaca directly for pending orders, missing fills or failed exits.

## Run the original TFT

The native runner embeds the [inference configuration](Models/Tempus_tft/onnx_bundle/config.yaml). It requires Rust 1.88 or later to build. The optional CPU ONNX Runtime library is loaded only for model execution. The Windows distribution includes the runtime DLLs. For a source build, supply the official Windows x64 CPU runtime (tested with 1.22.1) beside the executable or point `DG_ORT_LIBRARY` to its absolute path. Keep the [original graph](Models/Tempus_tft/tft_20250803_152503_b5ce4d.onnx) in `Models\Tempus_tft`.

```powershell
$exe = '.\target\release\DeepGreen.exe'
& $exe --tft-check .\Models\Tempus_tft
& $exe --tft-example .\tft-input.json
& $exe --tft-run .\Models\Tempus_tft .\tft-input.json .\tft-raw.json
```

Use new output filenames. The check runs the real graph on synthetic tensors. The example writes a synthetic input template. The last command accepts already transformed inputs and returns all three horizons and seven outputs per symbol. It never creates orders or signals. The training export describes the scalers but lacks their fitted parameters. See [section 5](DeepGreen_Implementation_Notes.md#5-models-and-ranking) before preparing real data.

## Research boundaries

The rank study uses imported outcomes. It does not simulate historical portfolios. Kronos, Chronos-Bolt, multi-model comparisons, factor neutralization and portfolio optimization remain outside the new runtime. Sections 5 and 8 of the implementation notes explain the dependencies and comparison design.

## Repository layout

| Area | Purpose |
|---|---|
| `src/main.rs`, `ui/` | Local HTTP dashboard, scheduler and task dispatch |
| `src/engine.rs`, `src/forecast.rs`, `src/tft.rs`, `src/pricing.rs` | Screens, rank studies, TFT import and inference, and American option scenarios |
| `src/alpaca.rs` | Paper-only REST client, order intents and reconciliation |
| `src/ops.rs`, `src/store.rs` | Public filing watchlist, Ollama, file inbox and persistent state |
| `src/tests.rs` | Offline tests with a simulated transport |
| `Components/`, `Models/` and Azure function directories | Original graph and inference config, plus legacy code retained for comparison |

The [previous README](https://github.com/taltmann0818/DeepGreenAlgo/blob/76ae2f9a43effdbfd56d2df10d8636167d83f06b/README.md) documents the old Azure deployment. Building the Rust project does not start those jobs, connect to Robinhood or turn off an already deployed service. Keep old broker processes separate. Review the existing Azure workflow before merging this branch into a deployment branch.

