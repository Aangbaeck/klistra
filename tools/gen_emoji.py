#!/usr/bin/env python3
"""Build the emoji data in assets/emoji from Unicode and CLDR.

Inputs (not committed, fetch with tools/fetch_emoji.sh):
  emoji-test.txt              https://unicode.org/Public/emoji/latest/emoji-test.txt
  annotations-<lang>.json     cldr-annotations-full (npm)
  derived-<lang>.json         cldr-annotations-derived-full (npm)

Outputs:
  emoji.tsv        emoji, group, skin tone support (0/1), English name
  kw/<lang>.tsv    emoji, name, keywords separated by |, one file per language
Skin tone and hair variants are left out; a tone is applied at paste time.
"""
import json, re, sys, pathlib

root = pathlib.Path(__file__).resolve().parent.parent / "assets" / "emoji"
MAX_VERSION = float(sys.argv[1]) if len(sys.argv) > 1 else 16.0
TONES = range(0x1F3FB, 0x1F400)
clean = lambda s: s.replace("\t", " ").replace("|", "/").replace("\n", " ")

line_re = re.compile(r"^([0-9A-F ]+?)\s*; fully-qualified\s*# (\S+) E(\d+\.\d+) (.*)$")
group, rows, qualified = "", [], set()
for line in (root / "emoji-test.txt").read_text().splitlines():
    if line.startswith("# group:"):
        group = line.split(":", 1)[1].strip()
        continue
    m = line_re.match(line)
    if not m:
        continue
    cps = [int(c, 16) for c in m.group(1).split()]
    qualified.add(tuple(c for c in cps if c != 0xFE0F))
    if group == "Component" or any(c in TONES for c in cps) or float(m.group(3)) > MAX_VERSION:
        continue
    rows.append((cps, group, m.group(4)))

def toned(cps):
    base = [c for c in cps if c != 0xFE0F]
    return tuple([base[0], 0x1F3FB] + base[1:]) in qualified

with open(root / "emoji.tsv", "w") as f:
    for cps, g, name in rows:
        f.write(f"{''.join(map(chr, cps))}\t{g}\t{int(toned(cps))}\t{clean(name)}\n")

(root / "kw").mkdir(exist_ok=True)
langs = sorted(p.stem.split("-", 1)[1] for p in root.glob("annotations-*.json"))
for lang in langs:
    ann = {}
    for name in (f"annotations-{lang}.json", f"derived-{lang}.json"):
        p = root / name
        if not p.exists():
            continue
        data = json.loads(p.read_text())
        for k, v in data.get("annotations", data.get("annotationsDerived", {})).get("annotations", {}).items():
            ann[k.replace("️", "")] = (v.get("tts", [""])[0], v.get("default", []))
    n = 0
    with open(root / "kw" / f"{lang}.tsv", "w") as f:
        for cps, _, _ in rows:
            e = "".join(map(chr, cps))
            if (a := ann.get(e.replace("️", ""))):
                f.write(f"{e}\t{clean(a[0])}\t{'|'.join(map(clean, a[1]))}\n")
                n += 1
    print(f"{lang}: {n}")
print(f"{len(rows)} emoji, {len(langs)} languages")
