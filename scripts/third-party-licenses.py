#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: the licenses of everything compiled or
bundled into Opentern (Rust crates on every platform, fonts, icons, symbol
logos and the bundled Pine libraries). Adapted from Magpie's.

MIT, Apache, OFL, MPL and similar licenses ask that their notices travel
with the software, so this file ships in every release download and is
built into the app (`opentern --licenses`). Re-run after changing
dependencies or bundled assets:

    python3 scripts/third-party-licenses.py
"""

import hashlib
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
APP = "opentern"
LICENSE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE|COPYRIGHT)", re.I)


def shipped_packages(meta):
    """Packages reachable from the app through normal (non-dev, non-build)
    dependencies, on any target platform."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    pkgs = {p["id"]: p for p in meta["packages"]}
    ours = {p["name"] for p in meta["packages"] if p.get("source") is None}
    root = next(p["id"] for p in meta["packages"] if p["name"] == APP)
    seen, stack = set(), [root]
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                stack.append(dep["pkg"])
    return sorted((pkgs[i] for i in seen if pkgs[i]["name"] not in ours), key=lambda p: (p["name"], p["version"]))


def license_texts(pkg):
    d = pathlib.Path(pkg["manifest_path"]).parent
    files = sorted(f for f in d.iterdir() if f.is_file() and LICENSE_FILE.match(f.name))
    return [f.read_text(errors="replace").strip() for f in files]


def main():
    meta = json.loads(
        subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT)
    )
    groups = {}  # text hash -> (text, [package names])
    no_file = []
    for p in shipped_packages(meta):
        texts = license_texts(p)
        label = f"{p['name']} {p['version']}"
        if not texts:
            no_file.append(f"{label} ({p.get('license') or 'see crate'})")
            continue
        for text in texts:
            key = hashlib.sha256(" ".join(text.split()).encode()).hexdigest()
            groups.setdefault(key, (text, []))[1].append(label)

    out = [
        "Third-party licenses",
        "====================",
        "",
        "Opentern itself is MIT licensed (see LICENSE). It includes the following",
        "fonts, icons, logos, Pine libraries and Rust libraries, under their own",
        "licenses.",
        "",
    ]

    def section(title, text):
        out.extend(["", "-" * 78, title, "-" * 78, "", text.strip(), ""])

    fonts = ROOT / "crates" / "app" / "assets" / "fonts"
    section("Inter, Inter Display (SIL Open Font License 1.1)", (fonts / "Inter-LICENSE.txt").read_text())
    section(
        "Geist, Onest, Plus Jakarta Sans, DM Sans, Figtree, Outfit, IBM Plex Sans, JetBrains Mono (SIL Open Font License 1.1)",
        (fonts / "OFL-LICENSES.txt").read_text(),
    )
    section(
        "Noto Sans Devanagari, Noto Sans JP, Noto Sans SC, Noto Sans Math, Noto Emoji, subset (SIL Open Font License 1.1)",
        (fonts / "i18n" / "OFL.txt").read_text(),
    )
    reg = pathlib.Path(next(p for p in meta["packages"] if p.get("source"))["manifest_path"]).parents[1]
    egui_fonts = sorted(reg.glob("epaint_default_fonts-*/fonts"))
    if egui_fonts:
        f = egui_fonts[-1]
        section("Ubuntu Light (Ubuntu Font Licence 1.0), via egui", (f / "UFL.txt").read_text())
        section("Hack (MIT / Bitstream Vera License), via egui", (f / "Hack-Regular.txt").read_text())
        section("Noto Emoji (SIL Open Font License 1.1), via egui", (f / "OFL.txt").read_text())
        section("emoji-icon-font (MIT), via egui", (f / "emoji-icon-font-mit-license.txt").read_text())
    section(
        "Symbol logos (crates/app/assets/logos)",
        "Coin icons: web3icons (@web3icons/core), MIT License, https://www.npmjs.com/package/@web3icons/core\n"
        "Company marks: theSVG (@thesvg/icons), MIT License, https://www.npmjs.com/package/@thesvg/icons\n"
        "Indian company logos: Wikimedia Commons, public domain or CC0 files only.\n"
        "Logos fetched later at run time come from these sets, cryptocurrency-icons\n"
        "(CC0) and logoapi.sh. The marks are trademarks of their owners and are shown\n"
        "only to identify the symbols.",
    )
    section(
        "Exchange trading days (crates/core/src/venue_days.rs)",
        "Generated from exchange_calendars, Apache License 2.0,\n"
        "https://github.com/gerrymanoim/exchange_calendars",
    )
    section(
        "Emoji (crates/app/assets/emoji)",
        "Twemoji 17.0.3, graphics licensed under CC BY 4.0, https://creativecommons.org/licenses/by/4.0/\n"
        "Copyright Twitter, Inc and other contributors, and jdecked,\n"
        "https://github.com/jdecked/twemoji. Packed into one file, otherwise unchanged.",
    )
    section(
        "Country flags (crates/app/assets/flags)",
        "flag-icons 7.6.0, MIT License, Copyright (c) 2013 Panayiotis Lipiridis,\n"
        "https://github.com/lipis/flag-icons",
    )
    section(
        "Index member lists (crates/data/assets/overview)",
        "sp500.csv: datasets/s-and-p-500-companies, Open Data Commons Public Domain\n"
        "Dedication and License 1.0, https://github.com/datasets/s-and-p-500-companies\n"
        "(exchange column added). nifty500.csv: NSE Indices' NIFTY 500 constituent list,\n"
        "https://niftyindices.com. Both are refreshed from their sources at run time.\n"
        "S&P 500 is a trademark of S&P Dow Jones Indices; NIFTY 500 of NSE Indices.",
    )
    section(
        "Claude mark (crates/app/assets/claude.svg)",
        "Simple Icons, CC0 1.0 Universal, https://simpleicons.org\n"
        "Claude and the Claude logo are trademarks of Anthropic. OpenAI, Codex and the\n"
        "OpenAI logo are trademarks of OpenAI (the Codex mark is Phosphor's OpenAI glyph,\n"
        "MIT, listed with egui-phosphor below). They are used only to name the\n"
        "integrations with the user's own CLIs.",
    )
    section(
        "Antigravity mark (crates/app/assets/antigravity.svg)",
        'lobe-icons ("antigravity-color"), https://github.com/lobehub/lobe-icons\n\n'
        "MIT License\n\n"
        "Copyright (c) 2023 LobeHub\n\n"
        "Permission is hereby granted, free of charge, to any person obtaining a copy\n"
        'of this software and associated documentation files (the "Software"), to deal\n'
        "in the Software without restriction, including without limitation the rights\n"
        "to use, copy, modify, merge, publish, distribute, sublicense, and/or sell\n"
        "copies of the Software, and to permit persons to whom the Software is\n"
        "furnished to do so, subject to the following conditions:\n\n"
        "The above copyright notice and this permission notice shall be included in all\n"
        "copies or substantial portions of the Software.\n\n"
        'THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\n'
        "IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,\n"
        "FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE\n"
        "AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER\n"
        "LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,\n"
        "OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE\n"
        "SOFTWARE.\n\n"
        "Antigravity and the Antigravity logo are trademarks of Google LLC. The mark is\n"
        "used only to name the integration with the user's own Antigravity CLI.",
    )
    libs = ROOT / "crates" / "pine" / "libs"
    files = sorted(str(p.relative_to(libs)) for p in libs.glob("*/*.pine"))
    section(
        "Pine libraries by TradingView, PineCoders and jdehorty (Mozilla Public License 2.0)",
        "(c) TradingView, (c) PineCoders, (c) jdehorty. Bundled unmodified as source in\n"
        "crates/pine/libs/, each file keeping its MPL-2.0 header:\n"
        + "".join(f"  {f}\n" for f in files)
        + "The full license: https://mozilla.org/MPL/2.0/\n"
        "Sources:\n"
        "https://www.tradingview.com/script/Fa4lStNd-Color/\n"
        "https://www.tradingview.com/script/cZnSLls2-RelativeValue/\n"
        "https://www.tradingview.com/script/oOgZRqiM-RiskMetrics/\n"
        "https://www.tradingview.com/script/mCOgJC67-Strategy/\n"
        "https://www.tradingview.com/script/BICzyhq0-ta/\n"
        "https://www.tradingview.com/script/jDWyb5PG-TechnicalRating/\n"
        "https://www.tradingview.com/script/FjIfbP3i-ValueAtTime/\n"
        "https://www.tradingview.com/script/bzIRuGXC-ZigZag/\n"
        "https://www.tradingview.com/script/ukFhL5WK-Alerts/\n"
        "https://www.tradingview.com/script/9l0ZpuQU-ConditionalAverages/\n"
        "https://www.tradingview.com/script/Bn7QkdZR-getSeries/\n"
        "https://www.tradingview.com/script/UxiDkNg0-lower-tf/\n"
        "https://www.tradingview.com/script/rYX3lueB-Strings/\n"
        "https://www.tradingview.com/script/tyeeNU9I-Time/\n"
        "https://www.tradingview.com/script/j7vCseM2-VisibleChart/\n"
        "https://www.tradingview.com/script/e0Ek9x99-KernelFunctions/\n"
        "https://www.tradingview.com/script/ia5ozyMF-MLExtensions/\n"
        "Pine Script and TradingView are trademarks of TradingView, Inc.",
    )

    for text, names in sorted(groups.values(), key=lambda g: g[1][0]):
        section("Used by: " + ", ".join(names), text)
    if no_file:
        section(
            "Packages without a license file (license as declared on crates.io)",
            "\n".join(no_file),
        )
    OUT.write_text("\n".join(out).rstrip() + "\n")
    print(f"wrote {OUT.relative_to(ROOT)}: {len(groups)} license texts, {OUT.stat().st_size // 1024} KiB")


if __name__ == "__main__":
    main()
