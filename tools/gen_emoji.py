#!/usr/bin/env python3
"""Build assets/emoji/emoji.tsv from Unicode emoji-test.txt and CLDR annotations.

Columns: emoji, group, en name, en keywords, sv name, sv keywords.
Skin tone and hair variants are left out; the base emoji carries the keywords.
"""
import json, re, sys, pathlib

root = pathlib.Path(__file__).resolve().parent.parent / "assets" / "emoji"
MAX_VERSION = float(sys.argv[1]) if len(sys.argv) > 1 else 16.0

def load(lang):
    out = {}
    for name in (f"annotations-{lang}.json", f"derived-{lang}.json"):
        data = json.loads((root / name).read_text())
        anns = data.get("annotations", data.get("annotationsDerived", {})).get("annotations", {})
        for k, v in anns.items():
            out[k.replace("️", "")] = (v.get("tts", [""])[0], v.get("default", []))
    return out

en, sv = load("en"), load("sv")
line_re = re.compile(r"^([0-9A-F ]+?)\s*; fully-qualified\s*# (\S+) E(\d+\.\d+) (.*)$")
group = ""
rows = []
for line in (root / "emoji-test.txt").read_text().splitlines():
    if line.startswith("# group:"):
        group = line.split(":", 1)[1].strip()
        continue
    m = line_re.match(line)
    if not m or group == "Component":
        continue
    cps = [int(c, 16) for c in m.group(1).split()]
    if any(0x1F3FB <= c <= 0x1F3FF for c in cps) or float(m.group(3)) > MAX_VERSION:
        continue
    emoji = "".join(chr(c) for c in cps)
    key = emoji.replace("️", "")
    en_name, en_kw = en.get(key, (m.group(4), []))
    sv_name, sv_kw = sv.get(key, ("", []))
    clean = lambda s: s.replace("\t", " ").replace("|", "/")
    rows.append("\t".join([emoji, group, clean(en_name or m.group(4)), "|".join(map(clean, en_kw)),
                           clean(sv_name), "|".join(map(clean, sv_kw))]))
(root / "emoji.tsv").write_text("\n".join(rows) + "\n")
print(f"{len(rows)} emoji written")
