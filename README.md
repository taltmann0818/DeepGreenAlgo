# DeepGreen 2027

**DeepGreen** runs a local dashboard for public-company research and Alpaca Paper options. Rust owns the schedule, screens, SQLite database and broker connection. A local Ollama model writes daily and weekend reviews. Only the Alpaca paper endpoint accepts orders. The sample is isolated and cannot transact.

[Implementation notes](DeepGreen_Implementation_Notes.md) · [Example observations](examples/study.json) · [Forecast input](examples/tft.json)

## Run on Apple Silicon

Extract the Mac archive into Downloads. In Terminal, run

```bash
cd ~/Downloads/DeepGreen_Apple_Silicon
shasum -a 256 -c SHA256SUMS.txt
./DeepGreen --self-test && ./DeepGreen
```

The dashboard targets macOS 13+. The optional bundled TFT runtime needs macOS 13.3+. Select **Explore sample** for ten fictional instruments. No keys or model downloads are needed. If the browser stays closed, open [the dashboard](http://127.0.0.1:47631/). Keep Terminal running until you press Ctrl+C. Use `--headless` to skip opening a browser.

To build from source, install Xcode Command Line Tools and [Rust](https://rustup.rs/) 1.88+ for Apple Silicon. In a native arm64 Terminal, run these commands from the checkout root.

```bash
./Build-macOS.sh
./target/aarch64-apple-darwin/release/DeepGreen
```

The script runs the test suite with locked dependencies, builds the binary, checks its architecture and signature and runs the offline self-test. For an optional graph check, set `DG_ORT_LIBRARY` to the absolute path of a trusted arm64 `libonnxruntime.dylib` before building.

## Run on Windows x64

Use a current [Rust toolchain](https://rustup.rs/) with its Windows C++ build tools. From the repository root, run the following in PowerShell.

```powershell
.\Build.ps1
.\target\release\DeepGreen.exe
```

The build script runs the tests and the executable’s offline self-test. Alternatively use `cargo test --locked` and `cargo build --release --locked`. For a prebuilt copy, open `DeepGreen.exe` directly. The dashboard opens at [127.0.0.1:47631](http://127.0.0.1:47631/). Leave the console open. **Explore sample** has ten fictional symbols. No keys, model download or Python environment are needed to inspect it.

## Connect one service at a time

1. For local inference, install [Ollama for macOS](https://docs.ollama.com/macos) or [Windows](https://docs.ollama.com/windows), run `ollama pull qwen3:4b`, then use **Local agent → Check model**. Enable scheduled briefs in Settings. The model has no tools or order permissions.
2. To collect SEC filing links, enter an identifying contact with email and up to 20 issuer CIKs in Settings. The app collects metadata. Review source documents before supplying signed signals.
3. For the broker, stop the app and run `./Start-Paper.command Monitor` on Mac or `.\Start-Paper.ps1 -Mode Monitor` on Windows from the source checkout. Enter a dedicated **Alpaca Paper** key ID and secret locally. Enable paper synchronization in Settings and verify the account, positions and orders. Use `Confirm` only when ready for individual paper orders. `Automatic` also requires a separate in-app opt-in. See the guide for quote entitlements, controls, exit timing and recovery.
4. **Signals → Import JSON** accepts normalized observations and later peer-relative returns. Use a separate `--data` directory for fictional examples. A fresh verified option candidate with positive base and stress estimates is needed to open an order. There is no built-in, end-to-end signal generator.

The app uses system curl. Data lives in `~/Library/Application Support/DeepGreen` on macOS or `%LOCALAPPDATA%\DeepGreen` on Windows. Use `--data PATH` to override it. Never commit local data or keys. The console must remain running for monitoring and scheduled actions. Check Alpaca directly for pending orders, missing fills or failed exits.

## Run the original TFT

The native runner embeds the [inference configuration](Models/Tempus_tft/onnx_bundle/config.yaml). It requires Rust 1.88 or later to build. The optional CPU ONNX Runtime library is loaded only for model execution. The archives include `libonnxruntime.dylib` for Mac or the runtime DLLs for Windows. For a source build, place the matching CPU runtime (1.22.1) beside the executable or point `DG_ORT_LIBRARY` to its absolute path. Keep the [original graph](Models/Tempus_tft/tft_20250803_152503_b5ce4d.onnx) in `Models/Tempus_tft`.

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

