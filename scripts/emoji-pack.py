#!/usr/bin/env python3
"""Packs the colour emoji into crates/app/assets/emoji/twemoji.bin: every
picture of Twemoji (jdecked/twemoji, graphics CC BY 4.0), read by
crates/app/src/emoji.rs.

    python3 scripts/emoji-pack.py [cache folder]

The cache folder keeps the downloads (twemoji.tgz, emoji-data.txt).

The file: a u32 (little endian), the index's length; the index; then chunks of
SVGs. The index and each chunk are zlib streams. An index line is the emoji's
code points in hex joined by "-" (without U+FE0F), 1 if it's a picture on its
own or 0 if only with U+FE0F after it, its chunk's offset and length, and its
start and length inside the chunk.
"""

import io
import pathlib
import re
import sys
import tarfile
import tempfile
import urllib.request
import zlib

VERSION = "v17.0.3"
OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/app/assets/emoji"
ART = f"https://codeload.github.com/jdecked/twemoji/tar.gz/refs/tags/{VERSION}"
DATA = "https://unicode.org/Public/UCD/latest/ucd/emoji/emoji-data.txt"
PER_CHUNK = 128


CACHE = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp())


def get(url, name):
    f = CACHE / name
    if not f.exists():
        f.write_bytes(urllib.request.urlopen(url, timeout=60).read())
    return f.read_bytes()


def main():
    pictures = set()
    for a, b in re.findall(r"^([0-9A-F]+)(?:\.\.([0-9A-F]+))?\s*; Emoji_Presentation", get(DATA, "emoji-data.txt").decode(), re.M):
        pictures |= set(range(int(a, 16), int(b or a, 16) + 1))
    art = []
    licence = None
    with tarfile.open(fileobj=io.BytesIO(get(ART, "twemoji.tgz"))) as tar:
        for m in tar:
            if m.name.endswith("/LICENSE-GRAPHICS"):
                licence = tar.extractfile(m).read()
            if "/assets/svg/" in m.name and m.name.endswith(".svg"):
                seq = [int(x, 16) for x in pathlib.PurePath(m.name).stem.split("-")]
                art.append(([c for c in seq if c != 0xFE0F], tar.extractfile(m).read()))
    art.sort(key=lambda a: a[0])
    index, chunks, at = [], b"", 0
    for i in range(0, len(art), PER_CHUNK):
        raw, rows = b"", []
        for seq, svg in art[i : i + PER_CHUNK]:
            alone = len(seq) > 1 or seq[0] in pictures
            rows.append(("-".join(f"{c:x}" for c in seq), int(alone), len(raw), len(svg)))
            raw += svg
        z = zlib.compress(raw, 9)
        index += [f"{k} {a} {at} {len(z)} {s} {n}" for k, a, s, n in rows]
        chunks += z
        at += len(z)
    head = zlib.compress("\n".join(index).encode(), 9)
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "twemoji.bin").write_bytes(len(head).to_bytes(4, "little") + head + chunks)
    (OUT / "LICENSE-GRAPHICS").write_bytes(licence)
    print(f"{len(art)} emoji, {(OUT / 'twemoji.bin').stat().st_size // 1024} KB")


main()
