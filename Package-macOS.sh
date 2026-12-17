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

# Render DeepGreen.icns cleanly from the DeepGreen vector logo in ui/logo.svg
icns_out="$cache_dir/AppIcon.icns"
if [[ ! -f "$icns_out" || "ui/logo.svg" -nt "$icns_out" ]]; then
    echo 'Generating AppIcon.icns from DeepGreen vector logo...'
    iconset_dir="$cache_dir/DeepGreen.iconset"
    rm -rf "$iconset_dir"
    mkdir -p "$iconset_dir"
    master_png="$cache_dir/icon_512.png"
    python3 - ui/logo.svg "$iconset_dir" "$master_png" <<'PY'
import math, os, re, struct, sys, zlib

svg_path, iconset_dir, out_512 = sys.argv[1], sys.argv[2], sys.argv[3]
svg = open(svg_path, "r", encoding="utf-8").read()
assert "<svg" in svg, "DeepGreen SVG logo missing in ui/logo.svg"

def parse_color(c):
    c = (c or "").strip()
    if c.startswith("#"):
        if len(c) == 7:
            return (int(c[1:3], 16), int(c[3:5], 16), int(c[5:7], 16), 255)
        if len(c) == 4:
            return (int(c[1] * 2, 16), int(c[2] * 2, 16), int(c[3] * 2, 16), 255)
    return (0, 0, 0, 0)

def parse_subpaths(d):
    tokens = re.findall(r'[MLCQZmlcqz]|[-+]?\d*\.?\d+(?:[eE][-+]?\d+)?', d)
    subpaths, cur = [], []
    cx = cy = sx = sy = 0.0
    i, n, cmd = 0, len(tokens), None
    while i < n:
        t = tokens[i]
        if t.isalpha():
            cmd = t
            i += 1
            if cmd in ('Z', 'z'):
                if cur:
                    subpaths.append((cur, True))
                    cur = []
                cx, cy = sx, sy
            continue
        if cmd in ('M', 'm'):
            if cur:
                subpaths.append((cur, False))
            x, y = float(tokens[i]), float(tokens[i + 1])
            if cmd == 'm':
                x += cx; y += cy
            cx = sx = x; cy = sy = y
            cur = [(cx, cy)]
            i += 2
            cmd = 'L' if cmd == 'M' else 'l'
        elif cmd in ('L', 'l'):
            x, y = float(tokens[i]), float(tokens[i + 1])
            if cmd == 'l':
                x += cx; y += cy
            cx, cy = x, y
            cur.append((cx, cy))
            i += 2
        elif cmd in ('C', 'c'):
            x1, y1, x2, y2, x3, y3 = map(float, tokens[i:i + 6])
            if cmd == 'c':
                x1 += cx; y1 += cy; x2 += cx; y2 += cy; x3 += cx; y3 += cy
            x0, y0 = cx, cy
            for k in range(1, 25):
                u = k / 24.0; mt = 1.0 - u
                cur.append((
                    mt**3 * x0 + 3 * mt**2 * u * x1 + 3 * mt * u**2 * x2 + u**3 * x3,
                    mt**3 * y0 + 3 * mt**2 * u * y1 + 3 * mt * u**2 * y2 + u**3 * y3,
                ))
            cx, cy = x3, y3
            i += 6
        elif cmd in ('Q', 'q'):
            x1, y1, x2, y2 = map(float, tokens[i:i + 4])
            if cmd == 'q':
                x1 += cx; y1 += cy; x2 += cx; y2 += cy
            x0, y0 = cx, cy
            for k in range(1, 19):
                u = k / 18.0; mt = 1.0 - u
                cur.append((
                    mt**2 * x0 + 2 * mt * u * x1 + u**2 * x2,
                    mt**2 * y0 + 2 * mt * u * y1 + u**2 * y2,
                ))
            cx, cy = x2, y2
            i += 4
        else:
            i += 1
    if cur:
        subpaths.append((cur, False))
    return subpaths

def sample_grad(grad, x, y):
    dx, dy = grad[2] - grad[0], grad[3] - grad[1]
    denom = dx * dx + dy * dy
    t = 0.0 if denom == 0 else max(0.0, min(1.0, ((x - grad[0]) * dx + (y - grad[1]) * dy) / denom))
    stops = grad[4]
    if t <= stops[0][0]:
        return stops[0][1]
    if t >= stops[-1][0]:
        return stops[-1][1]
    for idx in range(len(stops) - 1):
        t0, c0 = stops[idx]; t1, c1 = stops[idx + 1]
        if t0 <= t <= t1:
            f = (t - t0) / max(t1 - t0, 1e-6)
            return tuple(c0[k] + (c1[k] - c0[k]) * f for k in range(4))
    return stops[-1][1]

def render_squircle_icon(W, lim_ratio=0.845, fg_ratio=0.66, stroke_boost=1.0, min_stroke_weight=0.0):
    vb_m = re.search(r'viewBox="([^"]+)"', svg)
    vb = [float(v) for v in vb_m.group(1).split()] if vb_m else [0.0, 0.0, 512.0, 512.0]
    grads = {}
    for gm in re.finditer(r'<linearGradient\b([^>]*)>(.*?)</linearGradient>', svg, re.S):
        attrs, body = gm.group(1), gm.group(2)
        gid = re.search(r'id="([^"]+)"', attrs).group(1)
        def ga(name, d):
            m = re.search(rf'\b{name}="([^"]+)"', attrs)
            return float(m.group(1)) if m else d
        stops = []
        for sm in re.finditer(r'<stop\b([^>]*)/?>', body):
            sa = sm.group(1)
            om = re.search(r'offset="([^"]+)"', sa)
            off_s = om.group(1) if om else "0"
            off = float(off_s.rstrip('%')) / 100.0 if off_s.endswith('%') else float(off_s)
            cm = re.search(r'stop-color="([^"]+)"', sa)
            opm = re.search(r'stop-opacity="([^"]+)"', sa)
            r, g, b, a = parse_color(cm.group(1)) if cm else (255, 255, 255, 255)
            if opm:
                a = int(round(a * float(opm.group(1))))
            stops.append((off, (r, g, b, a)))
        stops.sort(key=lambda s: s[0])
        grads[gid] = (ga("x1", 0.0), ga("y1", 0.0), ga("x2", vb[2]), ga("y2", vb[3]), stops)

    H = W
    buf = bytearray(W * H * 4)
    half = W / 2.0
    lim = half * lim_ratio
    n_exp = 5.0
    for y in range(H):
        ty = y / H
        dy = abs(y + 0.5 - half) / lim
        for x in range(W):
            tx = x / W
            dx = abs(x + 0.5 - half) / lim
            r_norm = (dx**n_exp + dy**n_exp) ** (1.0 / n_exp)
            dist_px = (r_norm - 1.0) * lim
            alpha = max(0.0, min(1.0, 0.5 - dist_px))
            if alpha <= 0.0:
                continue
            diag = 0.52 * tx + 0.48 * ty
            radial = max(0.0, 1.0 - math.hypot((tx - 0.34) * 1.15, (ty - 0.24) * 1.15))
            r = 7 + 16 * (1.0 - diag) + 14 * (radial**1.7)
            g = 34 + 54 * (1.0 - diag) + 40 * (radial**1.7)
            b = 26 + 40 * (1.0 - diag) + 28 * (radial**1.7)
            rim_w = 2.8 * (W / 512.0)
            if -rim_w < dist_px <= 0.0:
                rim_t = max(0.0, 1.0 - abs(dist_px + 1.1 * (W / 512.0)) / (1.7 * (W / 512.0)))
                vert = max(0.0, 1.0 - ty * 1.15) ** 1.4
                rim_shine = rim_t * (0.06 + 0.28 * vert)
                r += (235 - r) * rim_shine
                g += (255 - g) * rim_shine
                b += (246 - b) * rim_shine
            idx = (y * W + x) * 4
            buf[idx] = int(max(0, min(255, round(r))))
            buf[idx + 1] = int(max(0, min(255, round(g))))
            buf[idx + 2] = int(max(0, min(255, round(b))))
            buf[idx + 3] = int(max(0, min(255, round(alpha * 255))))

    fg_size = W * fg_ratio
    scale = fg_size / max(vb[2], vb[3])
    ox = (W - fg_size) * 0.5 - vb[0] * scale
    oy = (W - fg_size) * 0.5 - vb[1] * scale
    layer = [[0.0, 0.0, 0.0, 0.0] for _ in range(W * H)]

    def blend_px(px, py, c, cov):
        idx = py * W + px
        dr, dg, db, da = layer[idx]
        sa = (c[3] / 255.0) * cov
        out_a = sa + da * (1.0 - sa)
        if out_a > 1e-6:
            layer[idx][0] = ((c[0] / 255.0) * sa + dr * da * (1.0 - sa)) / out_a
            layer[idx][1] = ((c[1] / 255.0) * sa + dg * da * (1.0 - sa)) / out_a
            layer[idx][2] = ((c[2] / 255.0) * sa + db * da * (1.0 - sa)) / out_a
            layer[idx][3] = out_a

    def resolve_paint(paint):
        if not paint or paint == "none":
            return None
        gm = re.match(r'url\(#([^)]+)\)', paint)
        if gm and gm.group(1) in grads:
            return ("grad", grads[gm.group(1)])
        return ("solid", parse_color(paint))

    for em in re.finditer(r'<(path|circle)\b([^>]*)/?>', svg):
        tag, attrs = em.group(1), em.group(2)
        def attr(name):
            m = re.search(rf'\b{name}="([^"]+)"', attrs)
            return m.group(1) if m else None
        if tag == "circle":
            fp = resolve_paint(attr("fill"))
            if not fp:
                continue
            cx = float(attr("cx")) * scale + ox
            cy = float(attr("cy")) * scale + oy
            rad = float(attr("r")) * scale
            for py in range(max(0, int(cy - rad - 2)), min(H, int(cy + rad + 3))):
                for px in range(max(0, int(cx - rad - 2)), min(W, int(cx + rad + 3))):
                    cov = max(0.0, min(1.0, 0.5 - (math.hypot(px + 0.5 - cx, py + 0.5 - cy) - rad)))
                    if cov > 0.0:
                        c = sample_grad(fp[1], (px + 0.5 - ox) / scale, (py + 0.5 - oy) / scale) if fp[0] == "grad" else fp[1]
                        blend_px(px, py, c, cov)
            continue

        d = attr("d")
        if not d:
            continue
        subpaths = parse_subpaths(d)
        fp = resolve_paint(attr("fill"))
        if fp:
            polys = [[(p[0] * scale + ox, p[1] * scale + oy) for p in pts] for pts, _ in subpaths if len(pts) >= 3]
            if polys:
                min_y = max(0, int(min(p[1] for poly in polys for p in poly)))
                max_y = min(H - 1, int(math.ceil(max(p[1] for poly in polys for p in poly))))
                for py in range(min_y, max_y + 1):
                    yc = py + 0.5
                    events = []
                    for poly in polys:
                        m = len(poly)
                        for k in range(m):
                            ax, ay = poly[k]; bx, by = poly[(k + 1) % m]
                            if ay <= yc < by:
                                events.append((ax + (yc - ay) * (bx - ax) / (by - ay), 1))
                            elif by <= yc < ay:
                                events.append((ax + (yc - ay) * (bx - ax) / (by - ay), -1))
                    events.sort(key=lambda e: e[0])
                    wind = 0; span_start = None
                    for xp, delta in events:
                        pw = wind; wind += delta
                        if pw == 0 and wind != 0:
                            span_start = xp
                        elif pw != 0 and wind == 0 and span_start is not None:
                            for px in range(max(0, int(math.floor(span_start))), min(W, int(math.ceil(xp)))):
                                c = sample_grad(fp[1], (px + 0.5 - ox) / scale, (yc - oy) / scale) if fp[0] == "grad" else fp[1]
                                blend_px(px, py, c, 1.0)
                            span_start = None

        sw_raw = float(attr("stroke-width") or "0")
        sp = resolve_paint(attr("stroke"))
        if sp and sw_raw >= min_stroke_weight and sw_raw > 0.0:
            half_r = sw_raw * stroke_boost * scale * 0.5
            segs = []
            minx = miny = 1e9; maxx = maxy = -1e9
            for pts, closed in subpaths:
                tpts = [(p[0] * scale + ox, p[1] * scale + oy) for p in pts]
                if closed and len(tpts) > 1:
                    tpts.append(tpts[0])
                for k in range(len(tpts) - 1):
                    ax, ay = tpts[k]; bx, by = tpts[k + 1]
                    segs.append((ax, ay, bx, by, min(ax, bx) - half_r - 1.5, min(ay, by) - half_r - 1.5, max(ax, bx) + half_r + 1.5, max(ay, by) + half_r + 1.5))
                    minx = min(minx, ax, bx); miny = min(miny, ay, by)
                    maxx = max(maxx, ax, bx); maxy = max(maxy, ay, by)
            x0 = max(0, int(math.floor(minx - half_r - 1.5))); x1 = min(W - 1, int(math.ceil(maxx + half_r + 1.5)))
            y0 = max(0, int(math.floor(miny - half_r - 1.5))); y1 = min(H - 1, int(math.ceil(maxy + half_r + 1.5)))
            for py in range(y0, y1 + 1):
                yc = py + 0.5
                rsegs = [s for s in segs if s[5] <= yc <= s[7]]
                if not rsegs:
                    continue
                for px in range(x0, x1 + 1):
                    xc = px + 0.5
                    best2 = 1e18
                    for ax, ay, bx, by, sx0, _, sx1, _ in rsegs:
                        if sx0 <= xc <= sx1:
                            vx, vy = bx - ax, by - ay
                            wx, wy = xc - ax, yc - ay
                            l2 = vx * vx + vy * vy
                            t = 0.0 if l2 <= 1e-12 else max(0.0, min(1.0, (wx * vx + wy * vy) / l2))
                            dx, dy = xc - (ax + t * vx), yc - (ay + t * vy)
                            d2 = dx * dx + dy * dy
                            if d2 < best2:
                                best2 = d2
                    cov = max(0.0, min(1.0, 0.5 - (math.sqrt(best2) - half_r)))
                    if cov > 0.0:
                        c = sample_grad(sp[1], (xc - ox) / scale, (yc - oy) / scale) if sp[0] == "grad" else sp[1]
                        blend_px(px, py, c, cov)

    for p in range(W * H):
        fr, fg_c, fb, fa = layer[p]
        if fa <= 0.0:
            continue
        idx = p * 4
        if buf[idx + 3] == 0:
            continue
        br, bg_c, bb = buf[idx] / 255.0, buf[idx + 1] / 255.0, buf[idx + 2] / 255.0
        buf[idx] = int(max(0, min(255, round((fr * fa + br * (1.0 - fa)) * 255))))
        buf[idx + 1] = int(max(0, min(255, round((fg_c * fa + bg_c * (1.0 - fa)) * 255))))
        buf[idx + 2] = int(max(0, min(255, round((fb * fa + bb * (1.0 - fa)) * 255))))
    return buf

def area_downsample(src, sw, sh, dw, dh):
    out = bytearray(dw * dh * 4)
    rx, ry = sw / dw, sh / dh
    for dy in range(dh):
        sy0, sy1 = dy * ry, (dy + 1) * ry
        iy0, iy1 = int(math.floor(sy0)), min(sh - 1, int(math.floor(sy1 - 1e-9)))
        for dx in range(dw):
            sx0, sx1 = dx * rx, (dx + 1) * rx
            ix0, ix1 = int(math.floor(sx0)), min(sw - 1, int(math.floor(sx1 - 1e-9)))
            ar = ag = ab = aa = ws = 0.0
            for sy in range(iy0, iy1 + 1):
                wy = min(sy + 1.0, sy1) - max(float(sy), sy0)
                if wy <= 0.0:
                    continue
                for sx in range(ix0, ix1 + 1):
                    wx = min(sx + 1.0, sx1) - max(float(sx), sx0)
                    if wx <= 0.0:
                        continue
                    w = wx * wy
                    idx = (sy * sw + sx) * 4
                    a = src[idx + 3] / 255.0
                    ar += (src[idx] / 255.0) * a * w
                    ag += (src[idx + 1] / 255.0) * a * w
                    ab += (src[idx + 2] / 255.0) * a * w
                    aa += a * w
                    ws += w
            oidx = (dy * dw + dx) * 4
            if aa > 1e-6 and ws > 0.0:
                out[oidx] = int(max(0, min(255, round((ar / aa) * 255))))
                out[oidx + 1] = int(max(0, min(255, round((ag / aa) * 255))))
                out[oidx + 2] = int(max(0, min(255, round((ab / aa) * 255))))
                out[oidx + 3] = int(max(0, min(255, round((aa / ws) * 255))))
    return out

def encode_png(w, h, rgba):
    def chunk(tag_b, data_b):
        return struct.pack(">I", len(data_b)) + tag_b + data_b + struct.pack(">I", zlib.crc32(tag_b + data_b) & 0xFFFFFFFF)
    raw_rows = b"".join(b"\x00" + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw_rows, 6)) + chunk(b"IEND", b"")

master_1024 = render_squircle_icon(1024)
sizes = {}
for sz in (512, 256, 128, 64, 32):
    sizes[sz] = area_downsample(master_1024, 1024, 1024, sz, sz)
sizes[1024] = master_1024
small_128 = render_squircle_icon(128, lim_ratio=0.93, fg_ratio=0.72, stroke_boost=1.22, min_stroke_weight=25.0)
sizes[16] = area_downsample(small_128, 128, 128, 16, 16)

for px, fname in (
    (16, "icon_16x16.png"),
    (32, "icon_16x16@2x.png"),
    (32, "icon_32x32.png"),
    (64, "icon_32x32@2x.png"),
    (128, "icon_128x128.png"),
    (256, "icon_128x128@2x.png"),
    (256, "icon_256x256.png"),
    (512, "icon_256x256@2x.png"),
    (512, "icon_512x512.png"),
    (1024, "icon_512x512@2x.png"),
):
    with open(os.path.join(iconset_dir, fname), "wb") as f:
        f.write(encode_png(px, px, sizes[px]))
with open(out_512, "wb") as f:
    f.write(encode_png(512, 512, sizes[512]))
PY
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
# Users may keep paper credentials next to an extracted launcher.
for previous in "$stage" "$standalone_app"; do
    if [[ -e "$previous" ]] && [[ -n "$(find "$previous" \( -name .env -o -name 'deepgreen.sqlite3*' \) -print -quit)" ]]; then
        echo 'Private configuration or paper data found in the previous package. Move it to a private location first.' >&2
        exit 1
    fi
done
rm -rf "$stage" "$standalone_app" "$zip_out"

mkdir -p \
    "$app_dir/Contents/MacOS" \
    "$app_dir/Contents/Frameworks" \
    "$app_dir/Contents/Resources/Models/Tempus_tft/onnx_bundle" \
    "$app_dir/Contents/Resources/Models/Tempus_tft/v3.1" \
    "$app_dir/Contents/Resources/Models/Tempus_tft/v3.2" \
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
    Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx \
    Models/Tempus_tft/v3.1/tempus_v3_1_t2_17.onnx \
    Models/Tempus_tft/v3.1/manifest.json \
    Models/Tempus_tft/v3.1/README.md \
    Models/Tempus_tft/v3.2/tempus_v3_2_nextgen.onnx \
    Models/Tempus_tft/v3.2/manifest.json \
    Models/Tempus_tft/v3.2/README.md \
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
    "$app_dir/Contents/MacOS/DeepGreen" --no-env --tft-v31-check "$app_dir/Contents/Resources/Models/Tempus_tft"
    "$app_dir/Contents/MacOS/DeepGreen" --no-env --tft-v32-check "$app_dir/Contents/Resources/Models/Tempus_tft"
)

cat > "$stage/START_HERE.txt" <<EOF
DeepGreen ${version} (.app Bundle)  |  Apple Silicon  |  Alpaca Paper only

First launch on macOS 13 or later
1. Extract this archive and verify checksums if desired:
       shasum -a 256 -c SHA256SUMS.txt
2. Drag DeepGreen.app to Applications (or double-click DeepGreen.app right here).
   If macOS warns about an unidentified developer, right-click DeepGreen.app -> Open.
3. DeepGreen opens its native local desktop window automatically (no browser required).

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
Choose your option feed in Settings and start with Sync paper account.
Run these read-only checks with paper credentials configured for the executable.
    ./DeepGreen.app/Contents/MacOS/DeepGreen --paper-check
    ./DeepGreen.app/Contents/MacOS/DeepGreen --check-options indicative AAPL,F
    ./DeepGreen.app/Contents/MacOS/DeepGreen --screen-report
    ./DeepGreen.app/Contents/MacOS/DeepGreen --paper-health
For independent desktop alerts if the scheduler stops, use a second terminal.
    ./DeepGreen.app/Contents/MacOS/DeepGreen --watch-paper
For scheduled orders, Settings > Alpaca Paper offers local SEC passage review
and a separate pure alpha and MVO fallback when the local model is unavailable.
For manual orders, verify evidence and refresh prices. Inspect the order
quantity and limit before confirming any paper order. Only one long stock or option
position is allowed. Increases under Settings > Paper risk need confirmation.
Start full automation runs model signals, portfolio optimization and local briefs.
Scheduled orders also require Automatic mode and separate permission in Settings.
Verify working orders, partial fills and missed exits directly in Alpaca.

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
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/tft_20250628_122613_6d872b_fp8.onnx \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.1/tempus_v3_1_t2_17.onnx \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.1/manifest.json \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.1/README.md \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.2/tempus_v3_2_nextgen.onnx \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.2/manifest.json \
        DeepGreen.app/Contents/Resources/Models/Tempus_tft/v3.2/README.md \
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
