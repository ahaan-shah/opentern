"""Draws the scene on the New Year What's new card (0.4.2):
crates/app/assets/whatsnew/newyear.svg, a city of candlesticks over calm water
at night. The fireworks are painted over it in the app (`BURSTS` in
crates/app/src/festive/newyear.rs); the greeting is greeting.py's. Change it here,
run it, and look at it with `OPENTERN_STILL=whatsnew:newyear`.

    python3 scripts/festive-cards/newyear.py
"""

import math
import pathlib
import random

OUT = pathlib.Path(__file__).resolve().parents[2] / "crates/app/assets/whatsnew/newyear.svg"
W, H, SHORE = 504, 180, 143
random.seed(27)
o = []


def f(v):
    return (f"{v:.1f}".rstrip("0").rstrip(".") or "0").replace("-0", "0") if abs(v) < 0.05 else f"{v:.1f}".rstrip("0").rstrip(".")


def attrs(k):
    return "".join(f' {a.replace("_", "-")}="{v}"' for a, v in k.items())


def rect(x, y, w, h, rx, fill, **k):
    return f'<rect x="{f(x)}" y="{f(y)}" width="{f(w)}" height="{f(h)}" rx="{f(rx)}" fill="{fill}"{attrs(k)}/>'


def path(d, fill="none", **k):
    return f'<path d="{d}" fill="{fill}"{attrs(k)}/>'


def lin(i, *stops, **k):
    s = "".join(f'<stop offset="{p}" stop-color="{c}" stop-opacity="{a}"/>' for p, c, a in stops)
    return f'<linearGradient id="{i}" x1="0" y1="0" x2="0" y2="1"{attrs(k)}>{s}</linearGradient>'


def rad(i, *stops, **k):
    s = "".join(f'<stop offset="{p}" stop-color="{c}" stop-opacity="{a}"/>' for p, c, a in stops)
    return f'<radialGradient id="{i}"{attrs(k)}>{s}</radialGradient>'


o.append(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}"><defs>')
o.append(lin("sky", (0, "#0a0e2e", 1), (0.42, "#181a52", 1), (0.72, "#3a2a6c", 1), (0.9, "#74407f", 1), (1, "#b0607f", 1)))
o.append(rad("dusk", (0, "#ffc08a", 0.75), (0.45, "#f08a86", 0.3), (1, "#f08a86", 0)))
o.append(lin("sea", (0, "#8a4d80", 1), (0.25, "#4a326f", 1), (1, "#14163f", 1)))
o.append(lin("up", (0, "#8ff5d2", 1), (0.5, "#37c29c", 1), (1, "#1c8a80", 1)))
o.append(lin("down", (0, "#ffb3a6", 1), (0.5, "#f0697c", 1), (1, "#b83f6e", 1)))
o.append(lin("sink", (0, "#fff", 0.62), (1, "#fff", 0.04), gradientUnits="userSpaceOnUse").replace('y1="0" x2="0" y2="1"', f'y1="{SHORE}" x2="0" y2="174"'))
o.append(f'<mask id="m" maskUnits="userSpaceOnUse" x="0" y="{SHORE}" width="{W}" height="40"><rect x="0" y="{SHORE}" width="{W}" height="40" fill="url(#sink)"/></mask>')
o.append("</defs>")

# ---- the night sky, its last warmth low over the city
o.append(rect(0, 0, W, SHORE + 1, 0, "url(#sky)"))
o.append(f'<ellipse cx="330" cy="{SHORE}" rx="290" ry="46" fill="url(#dusk)"/>')
for _ in range(70):
    x, y = random.uniform(4, W - 4), 112 * random.random() ** 1.4 + 4
    r = random.choice([0.45, 0.55, 0.7, 0.95])
    o.append(f'<circle cx="{f(x)}" cy="{f(y)}" r="{r}" fill="#fff" opacity="{random.uniform(0.25, 0.8) * (1 - y / 150):.2f}"/>')

# ---- the city: two rows of low roofs in the haze, then the candles
city = []


def roofs(low, high, wide, colour, lights):
    d, x, lit = f"M-2 {SHORE + 1}", -2.0, ""
    while x < W + 2:
        w, h = random.uniform(*wide), random.uniform(low, high)
        d += f"V{f(SHORE - h)}H{f(x + w)}"
        for wy in range(int(h // 4)):
            for wx in range(int((w - 3) // 3.4)):
                if random.random() < lights:
                    lit += f"M{f(x + 2.2 + wx * 3.4)} {f(SHORE - h + 2.6 + wy * 4)}h1.3v1.6h-1.3z"
        x += w
    city.append(path(d + f"V{SHORE + 1}Z", colour))
    if lit:
        city.append(path(lit, "#ffd89a", opacity=".75"))


roofs(9, 19, (9, 20), "#5b3a78", 0)

# Open and close of each, as heights over the water: a fall, a calm middle under
# the greeting, and a climb into the new year.
N, STEP, WIDE = 29, 17.2, 9.6
walk = [45, 36, 49, 40, 43, 30, 36, 23, 28, 18, 23, 15, 21, 13, 19, 12, 20, 15, 24, 19, 31, 25, 38, 32, 46, 39, 50, 44, 48, 70]
for n in range(N):
    a, b = walk[n], walk[n + 1]
    x = 11 + n * STEP
    top, low = max(a, b), min(a, b)
    c, line = ("url(#up)", "#7fe6c6") if b > a else ("url(#down)", "#ffa3a0")
    y = SHORE - top
    t, u = random.uniform(3, 8), random.uniform(4, 9)
    city.append(rect(x - 0.7, y - t, 1.4, t + 2, 0.7, line))
    city.append(rect(x - 0.7, SHORE - low - 2, 1.4, min(u, low) + 2, 0.7, line))
    city.append(rect(x - WIDE / 2, y, WIDE, top - low, 1.9, c))
    city.append(rect(x - WIDE / 2 + 1.4, y + 1.6, 1.2, max(1.2, top - low - 3.2), 0.6, "#fff", opacity=".34"))

roofs(3.5, 11, (8, 19), "#221c4f", 0.4)

# ---- its reflection, then the water's own light
o.append('<g id="c">' + "".join(city) + "</g>")
o.append(rect(0, SHORE, W, H - SHORE, 0, "url(#sea)"))
o.append(f'<g mask="url(#m)"><use href="#c" transform="translate(0 {f(SHORE * 1.62)}) scale(1 -.62)"/></g>')
dark = light = ""
for k in range(13):
    y = SHORE + 1.5 + k * 1.9
    for _ in range(9):
        x, w = random.uniform(-10, W), random.uniform(8, 30) * (0.7 + k / 14)
        d = f"M{f(x)} {f(y)}h{f(w)}"
        if random.random() < 0.72:
            dark += d
        else:
            light += d
o.append(path(dark, stroke="#1d1a4c", stroke_width="1", stroke_linecap="round", opacity=".42"))
o.append(path(light, stroke="#ffd3b8", stroke_width=".7", stroke_linecap="round", opacity=".3"))
o.append(rect(0, SHORE - 0.4, W, 0.9, 0, "#ffd9b0", opacity=".5"))

# ---- the near wave: the card itself, with two thin veils of water on it


def swell(y, high, long, turn):
    d = f"M0 {H}V{f(y + high * math.sin(turn))}"
    n = 12
    at = lambda i: (W * i / n, y + high * math.sin(turn + W * i / n / long * math.tau))
    for i in range(n):
        (x0, y0), (x1, y1) = at(i), at(i + 1)
        s = lambda i: high * math.cos(turn + W * i / n / long * math.tau) * math.tau / long * W / n / 3
        g = W / n / 3
        d += f"C{f(x0 + g)} {f(y0 + s(i))} {f(x1 - g)} {f(y1 - s(i + 1))} {f(x1)} {f(y1)}"
    return d + f"V{H}Z"


GROUND = "#010203"
o.append(path(swell(166.5, 2.2, 330, 0.6), GROUND, opacity=".3"))
o.append(path(swell(169.5, 2.0, 270, 2.6), GROUND, opacity=".5"))
o.append(path(swell(172.6, 1.7, 390, 4.4), GROUND))
o.append("</svg>")
OUT.write_text("".join(o) + "\n")
print(OUT.name, OUT.stat().st_size)
