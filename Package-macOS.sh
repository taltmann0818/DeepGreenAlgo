#!/bin/bash
# Build and package DeepGreen as a macOS .app bundle for Apple Silicon (macOS 13+, ONNX Runtime 1.22.1).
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

# Render DeepGreen.icns cleanly from the embedded DeepGreen vector logo in ui/index.html
icns_out="$cache_dir/AppIcon.icns"
if [[ ! -f "$icns_out" || "ui/index.html" -nt "$icns_out" ]]; then
    echo 'Generating AppIcon.icns from DeepGreen vector logo...'
    iconset_dir="$cache_dir/DeepGreen.iconset"
    rm -rf "$iconset_dir"
    mkdir -p "$iconset_dir"
    master_png="$cache_dir/icon_512.png"
    python3 - ui/index.html "$master_png" <<'PY'
import bisect, math, re, struct, sys, zlib

html_path, out_png = sys.argv[1], sys.argv[2]
html = open(html_path, "r", encoding="utf-8").read()
svg_m = re.search(r'<svg class="logo"[\s\S]*?</svg>', html)
assert svg_m, "Embedded DeepGreen SVG logo missing in ui/index.html"
svg = svg_m.group(0)

# Render at 512x512 natively ( crisp Retina icon_512x512.png; upsampled cleanly to 1024 for iconset )
W = H = 512
scale = 340.0 / 375.0
pad = (W - 375.0 * scale) / 2.0

# Parse clipPath bounding boxes by ID
clip_boxes = {}
for cm in re.finditer(r'<clipPath id="([^"]+)"><path d="([^"]+)"/></clipPath>', svg):
    nums = [float(x) for x in re.findall(r'[-+]?\d*\.?\d+', cm.group(2))]
    xs, ys = nums[0::2], nums[1::2]
    clip_boxes[cm.group(1)] = (min(xs), min(ys), max(xs), max(ys))

def parse_subpaths(d):
    tokens = re.findall(r'[MLCZ]|[-+]?\d*\.?\d+', d)
    polys = []
    cur = []
    cx = cy = 0.0
    i = 0
    n = len(tokens)
    while i < n:
        t = tokens[i]
        if t == 'M':
            if len(cur) >= 3:
                polys.append(cur)
            cx, cy = float(tokens[i + 1]), float(tokens[i + 2])
            cur = [(cx * scale + pad, cy * scale + pad)]
            i += 3
        elif t == 'L':
            cx, cy = float(tokens[i + 1]), float(tokens[i + 2])
            cur.append((cx * scale + pad, cy * scale + pad))
            i += 3
        elif t == 'C':
            x1, y1 = float(tokens[i + 1]), float(tokens[i + 2])
            x2, y2 = float(tokens[i + 3]), float(tokens[i + 4])
            x3, y3 = float(tokens[i + 5]), float(tokens[i + 6])
            x0, y0 = cx, cy
            for k in range(1, 9):
                u = k / 8.0
                mt = 1.0 - u
                px = mt**3 * x0 + 3 * mt**2 * u * x1 + 3 * mt * u**2 * x2 + u**3 * x3
                py = mt**3 * y0 + 3 * mt**2 * u * y1 + 3 * mt * u**2 * y2 + u**3 * y3
                cur.append((px * scale + pad, py * scale + pad))
            cx, cy = x3, y3
            i += 7
        elif t == 'Z':
            if len(cur) >= 3:
                polys.append(cur)
            cur = []
            i += 1
        else:
            i += 1
    if len(cur) >= 3:
        polys.append(cur)
    return polys

# Build RGBA canvas with macOS rounded-square evergreen backdrop
buf = bytearray(W * H * 4)
half = W / 2.0
lim = half - 28.0
corner = 92.0
aa = 1.5
for y in range(H):
    dy = abs(y + 0.5 - half)
    ty = y / H
    for x in range(W):
        dx = abs(x + 0.5 - half)
        # Signed distance to rounded square inside 512x512
        qx = max(dx - (lim - corner), 0.0)
        qy = max(dy - (lim - corner), 0.0)
        dist = math.hypot(qx, qy) + min(max(dx - (lim - corner), dy - (lim - corner)), 0.0) - corner
        if dist >= aa:
            continue
        alpha = 255 if dist <= -aa else int(255 * (0.5 - dist / (2 * aa)))
        radial = max(0.0, 1.0 - math.hypot((x - half) / W, (y - half * 0.8) / H) * 1.35)
        r = int(12 + 8 * radial + 4 * (1.0 - ty))
        g = int(46 + 44 * radial + 14 * (1.0 - ty))
        b = int(38 + 26 * radial + 10 * (1.0 - ty))
        idx = (y * W + x) * 4
        buf[idx] = r
        buf[idx + 1] = g
        buf[idx + 2] = b
        buf[idx + 3] = alpha

# Scanline-fill each path in document order respecting clipPath boxes
active_clip = (0.0, 0.0, float(W), float(H))
elements = re.finditer(r'(<g[^>]*>|</g>|<path[^>]*/>)', svg)
clip_stack = [active_clip]
for em in elements:
    tag = em.group(1)
    if tag.startswith("<g"):
        cm = re.search(r'clip-path="url\(#([^"]+)\)"', tag)
        if cm and cm.group(1) in clip_boxes:
            x0, y0, x1, y1 = clip_boxes[cm.group(1)]
            prev = clip_stack[-1]
            clip_stack.append((
                max(prev[0], x0 * scale + pad),
                max(prev[1], y0 * scale + pad),
                min(prev[2], x1 * scale + pad),
                min(prev[3], y1 * scale + pad),
            ))
        else:
            clip_stack.append(clip_stack[-1])
    elif tag == "</g>":
        if len(clip_stack) > 1:
            clip_stack.pop()
    elif tag.startswith("<path"):
        fm = re.search(r'fill:(#[0-9a-fA-F]{6})', tag)
        dm = re.search(r'\bd="([^"]+)"', tag)
        if not fm or not dm:
            continue
        hx = fm.group(1)
        cr, cg, cb = int(hx[1:3], 16), int(hx[3:5], 16), int(hx[5:7], 16)
        polys = parse_subpaths(dm.group(1))
        if not polys:
            continue
        cxmin, cymin, cxmax, cymax = clip_stack[-1]
        min_y = max(int(cymin), int(min(p[1] for poly in polys for p in poly)))
        max_y = min(int(math.ceil(cymax)), int(math.ceil(max(p[1] for poly in polys for p in poly))))
        ix0 = max(0, int(math.floor(cxmin)))
        ix1 = min(W - 1, int(math.ceil(cxmax)))
        for py in range(min_y, min(H, max_y + 1)):
            yc = py + 0.5
            events = []
            for poly in polys:
                m = len(poly)
                for k in range(m):
                    ax, ay = poly[k]
                    bx, by = poly[(k + 1) % m]
                    if ay <= yc < by:
                        events.append((ax + (yc - ay) * (bx - ax) / (by - ay), 1))
                    elif by <= yc < ay:
                        events.append((ax + (yc - ay) * (bx - ax) / (by - ay), -1))
            if not events:
                continue
            events.sort(key=lambda e: e[0])
            wind = 0
            span_start = None
            for x_pos, delta in events:
                prev_w = wind
                wind += delta
                if prev_w == 0 and wind != 0:
                    span_start = x_pos
                elif prev_w != 0 and wind == 0 and span_start is not None:
                    s = max(ix0, int(math.floor(span_start)))
                    e = min(ix1, int(math.ceil(x_pos)))
                    for px in range(s, e + 1):
                        idx = (py * W + px) * 4
                        if buf[idx + 3] > 0:
                            buf[idx] = cr
                            buf[idx + 1] = cg
                            buf[idx + 2] = cb
                    span_start = None

def png_chunk(tag_b, data_b):
    return struct.pack(">I", len(data_b)) + tag_b + data_b + struct.pack(">I", zlib.crc32(tag_b + data_b) & 0xFFFFFFFF)

raw_rows = b"".join(b"\x00" + bytes(buf[y * W * 4:(y + 1) * W * 4]) for y in range(H))
ihdr = struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0)
idat = zlib.compress(raw_rows, 6)
with open(out_png, "wb") as f:
    f.write(b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", ihdr) + png_chunk(b"IDAT", idat) + png_chunk(b"IEND", b""))
PY
    for sz_name in \
        "16:icon_16x16.png" \
        "32:icon_16x16@2x.png" \
        "32:icon_32x32.png" \
        "64:icon_32x32@2x.png" \
        "128:icon_128x128.png" \
        "256:icon_128x128@2x.png" \
        "256:icon_256x256.png" \
        "512:icon_256x256@2x.png" \
        "512:icon_512x512.png" \
        "1024:icon_512x512@2x.png"
    do
        px="${sz_name%%:*}"
        fname="${sz_name#*:}"
        /usr/bin/sips -z "$px" "$px" "$master_png" --out "$iconset_dir/$fname" >/dev/null
    done
    python3 - "$iconset_dir" "$icns_out" <<'PY'
import os, struct, sys

iconset_dir, out_icns = sys.argv[1], sys.argv[2]
mapping = [
    (b"icp4", "icon_16x16.png"),
    (b"icp5", "icon_32x32.png"),
    (b"ic11", "icon_16x16@2x.png"),
    (b"ic12", "icon_32x32@2x.png"),
    (b"ic07", "icon_128x128.png"),
    (b"ic13", "icon_128x128@2x.png"),
    (b"ic08", "icon_256x256.png"),
    (b"ic14", "icon_256x256@2x.png"),
    (b"ic09", "icon_512x512.png"),
    (b"ic10", "icon_512x512@2x.png"),
]
chunks = bytearray()
for tag, fname in mapping:
    data = open(os.path.join(iconset_dir, fname), "rb").read()
    chunks += tag + struct.pack(">I", 8 + len(data)) + data
with open(out_icns, "wb") as f:
    f.write(b"icns" + struct.pack(">I", 8 + len(chunks)) + chunks)
PY
fi

version="$(awk -F'"' '/^version =/{print $2; exit}' Cargo.toml)"
commit="$(git rev-parse --short HEAD 2>/dev/null || echo 'local')"
rustc_ver="$(rustc --version)"
sysroot="$(rustc --print sysroot)"

pkg_name="DeepGreen_Apple_Silicon"
outdir="dist/$version"
stage="$outdir/$pkg_name"
app_name="DeepGreen.app"
app_dir="$stage/$app_name"
standalone_app="$outdir/$app_name"
zip_out="$outdir/${pkg_name}.zip"
rm -rf "$stage" "$standalone_app" "$zip_out"

mkdir -p \
    "$app_dir/Contents/MacOS" \
    "$app_dir/Contents/Frameworks" \
    "$app_dir/Contents/Resources/Models/Tempus_tft/onnx_bundle" \
    "$app_dir/Contents/Resources/Models/Kronos-Tokenizer-base" \
    "$app_dir/Contents/Resources/examples" \
    "$app_dir/Contents/Resources/notices/onnxruntime" \
    "$app_dir/Contents/Resources/notices/rust" \
    "$app_dir/Contents/Resources/notices/crates" \
    "$app_dir/Contents/Resources/notices/models" \
    "$stage/examples"

cp -f target/aarch64-apple-darwin/release/DeepGreen "$app_dir/Contents/MacOS/DeepGreen"
cp -f "$ort_lib" "$app_dir/Contents/Frameworks/libonnxruntime.dylib"
cp -f "$icns_out" "$app_dir/Contents/Resources/AppIcon.icns"
cp -f .env.example "$app_dir/Contents/Resources/.env.example"
cp -f .env.example "$stage/.env.example"
cp -f examples/*.json "$app_dir/Contents/Resources/examples/"
cp -f examples/*.json "$stage/examples/"
cp -f Start-Paper.command Start-Collection.command COLLECTION.md "$stage/"

for req in \
    Models/Tempus_tft/tft_20250803_152503_b5ce4d.onnx \
    Models/Tempus_tft/onnx_bundle/config.yaml \
    Models/Kronos-small.safetensors \
    Models/Kronos-small.config.json \
    Models/Kronos-Tokenizer-base/model.safetensors \
    Models/Kronos-Tokenizer-base/config.json \
    Models/chronos-bolt-small.safetensors \
    Models/chronos-bolt-small.config.json
do
    if [[ ! -f "$req" ]]; then
        echo "Missing required model asset: $req" >&2
        exit 1
    fi
    cp -f "$req" "$app_dir/Contents/Resources/$req"
done
if [[ -d Models/notices ]]; then
    cp -f Models/notices/* "$app_dir/Contents/Resources/notices/models/"
fi

cat > "$app_dir/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>DeepGreen</string>
    <key>CFBundleExecutable</key>
    <string>DeepGreen</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>ai.deepgreen.workstation</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>DeepGreen</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${version}</string>
    <key>CFBundleVersion</key>
    <string>${version}</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.finance</string>
</dict>
</plist>
EOF
/usr/bin/plutil -lint "$app_dir/Contents/Info.plist" >/dev/null

# Collect third-party notices into Resources/notices/
unzip -p "$ort_whl" 'onnxruntime/LICENSE' > "$app_dir/Contents/Resources/notices/onnxruntime/LICENSE"
unzip -p "$ort_whl" 'onnxruntime/ThirdPartyNotices.txt' > "$app_dir/Contents/Resources/notices/onnxruntime/ThirdPartyNotices.txt"
printf 'SQLite is in the public domain.\nhttps://www.sqlite.org/copyright.html\n' > "$app_dir/Contents/Resources/notices/sqlite.txt"
if [[ -f "$sysroot/share/doc/rust/COPYRIGHT-library.html" ]]; then
    cp -f "$sysroot/share/doc/rust/COPYRIGHT-library.html" "$app_dir/Contents/Resources/notices/rust/"
fi
if [[ -d "$sysroot/share/doc/rust/licenses" ]]; then
    cp -R "$sysroot/share/doc/rust/licenses" "$app_dir/Contents/Resources/notices/rust/"
fi

cargo metadata --locked --offline --filter-platform aarch64-apple-darwin --format-version 1 > "$cache_dir/meta.json"
python3 - "$app_dir/Contents/Resources/notices/crates" "$cache_dir/meta.json" <<'PY'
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

chmod 755 \
    "$app_dir/Contents/MacOS/DeepGreen" \
    "$app_dir/Contents/Frameworks/libonnxruntime.dylib" \
    "$stage/Start-Paper.command" "$stage/Start-Collection.command"

/usr/bin/codesign --force --sign - "$app_dir/Contents/Frameworks/libonnxruntime.dylib" >/dev/null
/usr/bin/codesign --force --sign - "$app_dir/Contents/MacOS/DeepGreen" >/dev/null
/usr/bin/codesign --force --sign - "$app_dir" >/dev/null
/usr/bin/codesign --verify --deep --strict "$app_dir"
xcrun lipo "$app_dir/Contents/MacOS/DeepGreen" -verify_arch arm64
xcrun lipo "$app_dir/Contents/Frameworks/libonnxruntime.dylib" -verify_arch arm64

# Verify the self-contained .app bundle directly with zero env overrides (discovers Resources/Models + Frameworks/libonnxruntime.dylib)
"$app_dir/Contents/MacOS/DeepGreen" --self-test
(
    unset DG_ORT_LIBRARY DG_MODELS_DIR
    "$app_dir/Contents/MacOS/DeepGreen" --models-check >/dev/null
)

cat > "$stage/START_HERE.txt" <<EOF
DeepGreen ${version} (.app Bundle)  |  Apple Silicon  |  Alpaca Paper only

First launch on macOS 13 or later
1. Extract this archive and verify checksums if desired:
       shasum -a 256 -c SHA256SUMS.txt
2. Drag DeepGreen.app to Applications (or double-click DeepGreen.app right here).
   If macOS warns about an unidentified developer, right-click DeepGreen.app -> Open.
3. Your browser opens http://127.0.0.1:47631/ automatically.

Where to keep .env credentials for DeepGreen.app
Place your optional .env file either:
  - Right beside DeepGreen.app (in this folder), OR
  - Inside ~/Library/Application Support/DeepGreen/.env

Or launch from Terminal:
    ./DeepGreen.app/Contents/MacOS/DeepGreen --self-test
    ./DeepGreen.app/Contents/MacOS/DeepGreen --models-check
    ./DeepGreen.app/Contents/MacOS/DeepGreen --data "\$HOME/DeepGreenStudy"

Collection with order submission disabled
    ./Start-Collection.command --check-env
    ./Start-Collection.command
Enter an SEC contact in Settings. CIKs follow the signal watchlist automatically.
Enable monitoring, the document archive and the desired feeds.
Review source coverage on SEC filings.

Historical backtesting & read-only MCP server
    ./DeepGreen.app/Contents/MacOS/DeepGreen --backtest examples/backtest.json backtest-report.json
    ./DeepGreen.app/Contents/MacOS/DeepGreen --backtest-verify examples/backtest.json
    ./DeepGreen.app/Contents/MacOS/DeepGreen --mcp

Bundled models (Tempus TFT + Kronos-small + Chronos-Bolt-small)
All weights and ONNX Runtime 1.22.1 arm64 are self-contained inside:
  DeepGreen.app/Contents/Resources/Models/
  DeepGreen.app/Contents/Frameworks/libonnxruntime.dylib

Alpaca Paper trading & dashboard Full Automation
Stop any running instance, then run ./Start-Paper.command Monitor (Confirm / Automatic).
Click "Start full automation" on Overview to run continuous signal generation across the
expanded equity universe, beta-neutralized MVO, local Ollama reviews, and paper monitoring.

Build provenance
Built natively on Apple Silicon (${rustc_ver}, commit ${commit}).
Ad hoc code signature, no Apple notarization. See DeepGreen.app/Contents/Resources/notices/.
EOF

(
    cd "$stage"
    /usr/bin/shasum -a 256 \
        DeepGreen.app/Contents/Info.plist \
        DeepGreen.app/Contents/MacOS/DeepGreen \
        DeepGreen.app/Contents/Frameworks/libonnxruntime.dylib \
        DeepGreen.app/Contents/Resources/AppIcon.icns \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/tft_20250803_152503_b5ce4d.onnx \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/onnx_bundle/config.yaml \
        DeepGreen.app/Contents/Resources/Models/Kronos-small.safetensors \
        DeepGreen.app/Contents/Resources/Models/Kronos-small.config.json \
        DeepGreen.app/Contents/Resources/Models/Kronos-Tokenizer-base/model.safetensors \
        DeepGreen.app/Contents/Resources/Models/Kronos-Tokenizer-base/config.json \
        DeepGreen.app/Contents/Resources/Models/chronos-bolt-small.safetensors \
        DeepGreen.app/Contents/Resources/Models/chronos-bolt-small.config.json \
        Start-Paper.command Start-Collection.command > SHA256SUMS.txt
    /usr/bin/shasum -a 256 -c SHA256SUMS.txt
)

xattr -cr "$stage" 2>/dev/null || true
ditto "$app_dir" "$standalone_app"
/usr/bin/codesign --verify --deep --strict "$standalone_app"
(
    cd "$outdir"
    /usr/bin/zip -r -y -q -X "${pkg_name}.zip" "$pkg_name"
)

echo "Packaged macOS app bundle: $standalone_app, $app_dir, and $zip_out"
/usr/bin/shasum -a 256 "$zip_out"
