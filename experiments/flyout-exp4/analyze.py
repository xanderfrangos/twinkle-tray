"""Compare the captures from flyout-exp4 (standard library only).

usage: python analyze.py <shots dir> [sample x y w h] [--sheet]

The sample rectangle is where Quick Settings shows only its material (no tiles
or text), in pixels from the top-left of the Quick Settings capture. The same
rectangle is used for the card and the DWM window, which are plain material.
--sheet writes side-by-side PNGs: Quick Settings | card | DWM acrylic.
"""
import os
import struct
import sys
import zlib

BGS = ["black", "gray25", "gray50", "gray75", "white", "red", "green", "blue"]
SOURCES = ["qs", "card", "dwm"]


def read_bmp(path):
    with open(path, "rb") as f:
        data = f.read()
    w, h = struct.unpack_from("<ii", data, 18)
    h = abs(h)
    px = data[54:]
    return w, h, px  # top-down BGRA


def write_png(path, w, h, rows):
    raw = b"".join(b"\x00" + r for r in rows)
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


def rgb_row(w, px, y, x0=0, x1=None):
    x1 = w if x1 is None else x1
    out = bytearray()
    for x in range(x0, x1):
        i = (y * w + x) * 4
        out += bytes((px[i + 2], px[i + 1], px[i]))
    return bytes(out)


def sheet(d, name, scale_gap=10):
    imgs = [read_bmp(os.path.join(d, f"{s}_{name}.bmp")) for s in SOURCES]
    h = imgs[0][1]
    total = sum(i[0] for i in imgs) + scale_gap * (len(imgs) - 1)
    rows = []
    for y in range(h):
        r = bytearray()
        for k, (w, hh, px) in enumerate(imgs):
            r += rgb_row(w, px, y) if y < hh else bytes(3 * w)
            if k < len(imgs) - 1:
                r += bytes((255, 0, 255)) * scale_gap
        rows.append(bytes(r))
    write_png(os.path.join(d, f"side_{name}.png"), total, h, rows)


def stats(px, w, rect):
    x, y, rw, rh = rect
    n = 0
    s = [0.0, 0.0, 0.0]
    s2 = [0.0, 0.0, 0.0]
    for yy in range(y, y + rh):
        for xx in range(x, x + rw):
            i = (yy * w + xx) * 4
            for c in range(3):
                v = px[i + 2 - c]  # R, G, B
                s[c] += v
                s2[c] += v * v
            n += 1
    mean = [s[c] / n for c in range(3)]
    sd = [max(0.0, s2[c] / n - mean[c] ** 2) ** 0.5 for c in range(3)]
    return mean, sd


def grain(px, w, rect):
    """Noise of the brightness: spread, correlation with the next pixel to the right
    (about 0 for pixel-sized grain, near 1 for coarse grain), and the histogram."""
    x, y, rw, rh = rect
    lum = [[0.299 * px[((yy * w + xx) * 4) + 2] + 0.587 * px[((yy * w + xx) * 4) + 1] + 0.114 * px[(yy * w + xx) * 4]
            for xx in range(x, x + rw)] for yy in range(y, y + rh)]
    flat = [v for row in lum for v in row]
    m = sum(flat) / len(flat)
    var = sum((v - m) ** 2 for v in flat) / len(flat)
    if var == 0:
        return 0.0, 0.0, {}
    cov = sum((row[i] - m) * (row[i + 1] - m) for row in lum for i in range(len(row) - 1)) / sum(len(r) - 1 for r in lum)
    hist = {}
    for v in flat:
        k = round(v - m)
        hist[k] = hist.get(k, 0) + 1
    return var ** 0.5, cov / var, dict(sorted(hist.items()))


def edge_width(px, w, h, rect):
    """Average 10%-90% rise width (px) of the blurred stripe edges along one row."""
    x, y, rw, rh = rect
    yy = y + rh // 2
    lum = []
    for xx in range(0, w):
        i = (yy * w + xx) * 4
        lum.append(0.299 * px[i + 2] + 0.587 * px[i + 1] + 0.114 * px[i])
    seg = lum[x:x + rw]
    lo, hi = min(seg), max(seg)
    return round(lo, 1), round(hi, 1), round(hi - lo, 1)


def main():
    d = sys.argv[1]
    rect = None
    if len(sys.argv) >= 6 and sys.argv[2] != "--sheet":
        rect = tuple(int(v) for v in sys.argv[2:6])
    if "--sheet" in sys.argv:
        for name in BGS + ["stripes"]:
            if os.path.exists(os.path.join(d, f"qs_{name}.bmp")):
                sheet(d, name)
        print("sheets written")
    if rect is None:
        return
    print(f"sample rect {rect}")
    print(f"{'background':<10} {'source':<5} {'mean R,G,B':<22} {'grain (sd)':<18} {'diff from QS'}")
    worst = {s: 0.0 for s in SOURCES}
    qs_means = {}
    for name in BGS:
        res = {}
        for s in SOURCES:
            w, h, px = read_bmp(os.path.join(d, f"{s}_{name}.bmp"))
            res[s] = stats(px, w, rect)
        qs_means[name] = res["qs"][0]
        for s in SOURCES:
            mean, sd = res[s]
            diff = max(abs(mean[c] - res["qs"][0][c]) for c in range(3))
            worst[s] = max(worst[s], diff)
            print(f"{name:<10} {s:<5} {','.join(f'{v:5.1f}' for v in mean):<22} {','.join(f'{v:4.1f}' for v in sd):<18} {diff:5.1f}")
    print("RESULT worst channel difference from Quick Settings: " + ", ".join(f"{s}={worst[s]:.1f}" for s in SOURCES if s != "qs"))

    # Fit Quick Settings as a plain tint over the backdrop: out = (1-a)*bg + a*T, per channel.
    bg_rgb = {"black": (0, 0, 0), "gray25": (64, 64, 64), "gray50": (128, 128, 128), "gray75": (192, 192, 192), "white": (255, 255, 255),
              "red": (200, 30, 30), "green": (30, 160, 40), "blue": (30, 60, 200)}
    for label, names in (("grays", BGS[:5]), ("all", BGS)):
        fits = []
        for c in range(3):
            xs = [bg_rgb[n][c] for n in names]
            ys = [qs_means[n][c] for n in names]
            m = len(xs)
            mx, my = sum(xs) / m, sum(ys) / m
            sxx = sum((x - mx) ** 2 for x in xs)
            slope = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sxx
            icpt = my - slope * mx
            resid = max(abs(y - (slope * x + icpt)) for x, y in zip(xs, ys))
            fits.append((slope, icpt, resid))
        a = 1 - sum(f[0] for f in fits) / 3
        tint = [f[1] / a if a > 0 else 0 for f in fits]
        print(f"RESULT fit_{label} slopes={','.join(f'{f[0]:.3f}' for f in fits)} worst_residual={max(f[2] for f in fits):.1f} "
              f"=> tint alpha={a * 255:.0f} rgb={','.join(f'{t:.0f}' for t in tint)}")
    for name in ("gray50", "red"):
        for s in ("qs", "card"):
            w, h, px = read_bmp(os.path.join(d, f"{s}_{name}.bmp"))
            sd, corr, hist = grain(px, w, rect)
            share = {k: round(100 * v / sum(hist.values()), 1) for k, v in hist.items()} if hist else {}
            print(f"RESULT grain {name} {s}: spread={sd:.2f} next_pixel_correlation={corr:.2f} histogram%={share}")
    if os.path.exists(os.path.join(d, "qs_stripes.bmp")):
        for s in SOURCES:
            w, h, px = read_bmp(os.path.join(d, f"{s}_stripes.bmp"))
            print(f"RESULT stripes {s}: luminance min,max,swing = {edge_width(px, w, h, rect)}")


if __name__ == "__main__":
    main()


def grain_zoom(d, rect, out_name="grain_zoom.png", zoom=6, size=(60, 14)):
    """Magnified, contrast-stretched crops of the sample strip: Quick Settings above,
    the card below, for each background. +/-6 levels around the mean fill 0-255."""
    rows_out = []
    for name in ("gray50", "red"):
        for s in ("qs", "card"):
            w, h, px = read_bmp(os.path.join(d, f"{s}_{name}.bmp"))
            x, y = rect[0], rect[1]
            vals = [[[px[((y + j) * w + x + i) * 4 + 2 - c] for c in range(3)] for i in range(size[0])] for j in range(size[1])]
            means = [sum(v[c] for r in vals for v in r) / (size[0] * size[1]) for c in range(3)]
            for r in vals:
                line = bytearray()
                for v in r:
                    line += bytes(max(0, min(255, int(128 + (v[c] - means[c]) * 128 / 6))) for c in range(3)) * zoom
                for _ in range(zoom):
                    rows_out.append(bytes(line))
            for _ in range(4):
                rows_out.append(bytes((255, 0, 255)) * size[0] * zoom)
    write_png(os.path.join(d, out_name), size[0] * zoom, len(rows_out), rows_out)


if __name__ == "__main__" and "--zoom" in sys.argv:
    grain_zoom(sys.argv[1], tuple(int(v) for v in sys.argv[2:6]))
    print("grain_zoom.png written")
