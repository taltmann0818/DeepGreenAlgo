#!/bin/bash
# Native Apple Silicon build, run from a checkout on an arm64 Mac.
set -euo pipefail
cd "$(dirname "$0")"
if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    echo 'Use a native Apple Silicon terminal on macOS.' >&2
    exit 1
fi
export MACOSX_DEPLOYMENT_TARGET=13.0
target=aarch64-apple-darwin
cargo test --locked --target-dir target --target "$target"
cargo build --release --locked --target-dir target --target "$target"
exe="target/$target/release/DeepGreen"
if [[ -f "target/ort-cache/libonnxruntime.dylib" && ! -f "$(dirname "$exe")/libonnxruntime.dylib" ]]; then
    cp "target/ort-cache/libonnxruntime.dylib" "$(dirname "$exe")/libonnxruntime.dylib"
fi
xcrun lipo "$exe" -verify_arch arm64
/usr/bin/codesign --verify --strict "$exe"
"$exe" --self-test
if [[ -n "${DG_ORT_LIBRARY:-}" || -f "$(dirname "$exe")/libonnxruntime.dylib" ]]; then
    "$exe" --tft-check Models/Tempus_tft
    "$exe" --no-env --tft-v31-check Models/Tempus_tft
    "$exe" --no-env --tft-v32-check Models/Tempus_tft
    if [[ -f Models/Kronos-small.safetensors && -f Models/chronos-bolt-small.safetensors ]]; then
        "$exe" --models-check Models >/dev/null
    fi
fi
/usr/bin/shasum -a 256 "$exe"
printf 'Run ./%s to open the DeepGreen desktop app.\n' "$exe"

