#!/bin/bash
# Build and package DeepGreen for Apple Silicon (macOS 13+, ONNX Runtime 1.22.1).
set -euo pipefail
cd "$(dirname "$0")"

if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    echo 'Run Package-macOS.sh on an Apple Silicon Mac.' >&2
    exit 1
fi

ORT_WHL_URL='https://files.pythonhosted.org/packages/48/70/ca2a4d38a5deccd98caa145581becb20c53684f451e89eb3a39915620066/onnxruntime-1.22.1-cp312-cp312-macosx_13_0_universal2.whl'
ORT_WHL_SHA='a938d11c0dc811badf78e435daa3899d9af38abee950d87f3ab7430eb5b3cf5a'
ORT_LIB_SHA='8fef8cd3fc4f41fc5f369b864ca88327cd6722b16d33a8a7bbd1936c9d5410b3'

cache_dir="$(pwd)/target/ort-cache"
mkdir -p "$cache_dir"
ort_whl="$cache_dir/ort.whl"
ort_lib="$cache_dir/libonnxruntime.dylib"

if [[ -n "${DG_ORT_LIBRARY:-}" && -f "${DG_ORT_LIBRARY:-}" ]]; then
    cp -f "$DG_ORT_LIBRARY" "$ort_lib"
fi

if [[ ! -f "$ort_whl" ]] || [[ "$(shasum -a 256 "$ort_whl" | awk '{print $1}')" != "$ORT_WHL_SHA" ]]; then
    echo 'Downloading official ONNX Runtime 1.22.1 macOS wheel...'
    curl -fsSL "$ORT_WHL_URL" -o "$ort_whl"
    actual_whl="$(shasum -a 256 "$ort_whl" | awk '{print $1}')"
    if [[ "$actual_whl" != "$ORT_WHL_SHA" ]]; then
        echo "ONNX wheel checksum mismatch: $actual_whl" >&2
        exit 1
    fi
fi

if [[ ! -f "$ort_lib" ]] || [[ "$(shasum -a 256 "$ort_lib" | awk '{print $1}')" != "$ORT_LIB_SHA" ]]; then
    unzip -p "$ort_whl" 'onnxruntime/capi/libonnxruntime.1.22.1.dylib' > "$cache_dir/libonnxruntime.universal2.dylib"
    xcrun lipo "$cache_dir/libonnxruntime.universal2.dylib" -thin arm64 -output "$ort_lib"
    rm -f "$cache_dir/libonnxruntime.universal2.dylib"
fi

actual_lib="$(shasum -a 256 "$ort_lib" | awk '{print $1}')"
if [[ "$actual_lib" != "$ORT_LIB_SHA" ]]; then
    echo "ONNX dylib checksum mismatch: $actual_lib" >&2
    exit 1
fi
chmod 755 "$ort_lib"

export DG_ORT_LIBRARY="$ort_lib"
./Build-macOS.sh

version="$(awk -F'"' '/^version =/{print $2; exit}' Cargo.toml)"
commit="$(git rev-parse --short HEAD 2>/dev/null || echo 'local')"
rustc_ver="$(rustc --version)"
sysroot="$(rustc --print sysroot)"

pkg_name="DeepGreen_Apple_Silicon"
stage="dist/$pkg_name"
zip_out="dist/${pkg_name}.zip"
rm -rf "$stage" "$zip_out"
mkdir -p "$stage/examples" "$stage/notices/onnxruntime" "$stage/notices/rust" "$stage/notices/crates"

cp -f target/aarch64-apple-darwin/release/DeepGreen "$stage/DeepGreen"
cp -f "$ort_lib" "$stage/libonnxruntime.dylib"
cp -f Start-Paper.command "$stage/Start-Paper.command"
cp -f .env.example "$stage/.env.example"
cp -f examples/*.json "$stage/examples/"

cat > "$stage/Launch-DeepGreen.command" <<'EOF'
#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
exec ./DeepGreen "$@"
EOF

chmod 755 "$stage/DeepGreen" "$stage/libonnxruntime.dylib" "$stage/Start-Paper.command" "$stage/Launch-DeepGreen.command"
/usr/bin/codesign --force --sign - "$stage/DeepGreen" >/dev/null
/usr/bin/codesign --verify --strict "$stage/DeepGreen"
xcrun lipo "$stage/DeepGreen" -verify_arch arm64
xcrun lipo "$stage/libonnxruntime.dylib" -verify_arch arm64

# Collect third-party notices
unzip -p "$ort_whl" 'onnxruntime/LICENSE' > "$stage/notices/onnxruntime/LICENSE"
unzip -p "$ort_whl" 'onnxruntime/ThirdPartyNotices.txt' > "$stage/notices/onnxruntime/ThirdPartyNotices.txt"
printf 'SQLite is in the public domain.\nhttps://www.sqlite.org/copyright.html\n' > "$stage/notices/sqlite.txt"
if [[ -f "$sysroot/share/doc/rust/COPYRIGHT-library.html" ]]; then
    cp -f "$sysroot/share/doc/rust/COPYRIGHT-library.html" "$stage/notices/rust/"
fi
if [[ -d "$sysroot/share/doc/rust/licenses" ]]; then
    cp -R "$sysroot/share/doc/rust/licenses" "$stage/notices/rust/"
fi

cargo metadata --locked --offline --filter-platform aarch64-apple-darwin --format-version 1 > "$cache_dir/meta.json"
python3 - "$stage/notices/crates" "$cache_dir/meta.json" <<'PY'
import json, os, shutil, sys
out_root, meta_path = sys.argv[1], sys.argv[2]
with open(meta_path, "r", encoding="utf-8") as fh:
    meta = json.load(fh)
for pkg in meta.get("packages", []):
    if pkg.get("source") is None:
        continue
    manifest_dir = os.path.dirname(pkg["manifest_path"])
    if not os.path.isdir(manifest_dir):
        continue
    files = [
        f for f in os.listdir(manifest_dir)
        if any(f.upper().startswith(p) for p in ("LICENSE", "LICENCE", "COPYING", "NOTICE"))
        and os.path.isfile(os.path.join(manifest_dir, f))
    ]
    if files:
        dest = os.path.join(out_root, f"{pkg['name']}-{pkg['version']}")
        os.makedirs(dest, exist_ok=True)
        for f in files:
            shutil.copy2(os.path.join(manifest_dir, f), os.path.join(dest, f))
PY

cat > "$stage/START_HERE.txt" <<EOF
DeepGreen ${version}  |  Apple Silicon  |  Alpaca Paper only

First launch on macOS 13 or later
Extract this archive, open Terminal, and run:

    cd ~/Downloads/${pkg_name}
    shasum -a 256 -c SHA256SUMS.txt
    ./DeepGreen --self-test && ./DeepGreen

Or double-click Launch-DeepGreen.command in Finder (if macOS warns about an
unidentified developer, right-click -> Open or run from Terminal).
If the browser stays closed, open http://127.0.0.1:47631/
Keep Terminal open. Press Control+C to stop the server.

DeepGreen stores local data in ~/Library/Application Support/DeepGreen.
For a separate study, run: ./DeepGreen --data "\$HOME/DeepGreenStudy"
Use Explore sample in the browser for an isolated trial without credentials.

Historical backtesting engine (CLI & Dashboard)
Open the Backtest tab in the dashboard, or run from Terminal:

    ./DeepGreen --backtest examples/backtest.json backtest-report.json
    ./DeepGreen --backtest-verify examples/backtest.json
    ./DeepGreen --backtest-example my-study.json

Read-only MCP server & local Ollama research agent
Any local MCP host can launch the read-only research server over stdio:

    ./DeepGreen --mcp

In the dashboard under Local agent, use Backtest audit (MCP) with local Ollama
(ollama pull qwen3:4b) to run read-only backtest and pricing tools. No broker
or order routing tools are exposed to MCP or Ollama.

Optional TFT check on macOS 13.3 or later
Keep libonnxruntime.dylib beside DeepGreen (ONNX Runtime 1.22.1 arm64).
Adjust the path below to point to your Models/Tempus_tft checkout directory:

    ./DeepGreen --tft-check "\$HOME/DeepGreenAlgo/Models/Tempus_tft"

Alpaca Paper trading
Stop any running instance, then run ./Start-Paper.command Monitor (or Confirm /
Automatic after reviewing DeepGreen_Implementation_Notes.md). Credentials are
entered in the terminal only or stored privately via ./DeepGreen --init-env.

Build provenance
Built natively on Apple Silicon (${rustc_ver}, commit ${commit}).
Ad hoc code signature, no Apple notarization. See notices/ for licenses.
EOF

(
    cd "$stage"
    /usr/bin/shasum -a 256 DeepGreen libonnxruntime.dylib Start-Paper.command Launch-DeepGreen.command > SHA256SUMS.txt
    /usr/bin/shasum -a 256 -c SHA256SUMS.txt
)

xattr -cr "$stage" 2>/dev/null || true
(
    cd dist
    /usr/bin/zip -r -q -X "${pkg_name}.zip" "$pkg_name"
)

echo "Packaged: $stage and $zip_out"
/usr/bin/shasum -a 256 "$zip_out"
