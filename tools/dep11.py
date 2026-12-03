#!/usr/bin/env python3
"""Write the AppStream (DEP-11) index for the apt repository.

Software centres (Discover, GNOME Software) list a package from an apt
repository only when the repository has this index next to Packages.

    python3 tools/dep11.py METAINFO ICON_SVG PACKAGES OUT_DIR

PACKAGES is the repository's Packages file (the newest klistra in it is used),
OUT_DIR is dists/stable/main/dep11. Icons are rendered with rsvg-convert.
"""
import gzip
import io
import json
import os
import struct
import subprocess
import sys
import tarfile
import urllib.request
import xml.etree.ElementTree as ET

ORIGIN = "klistra-stable-main"
SIZES = [(48, 1), (64, 1), (64, 2), (128, 1)]


def q(s):
    # JSON strings are valid YAML scalars.
    return json.dumps(s, ensure_ascii=False)


def inner_xml(el):
    """The markup of an element's children, as DEP-11 stores descriptions."""
    out = []
    for child in el:
        child.tail = None
        out.append(ET.tostring(child, encoding="unicode").strip())
    return "\n".join(out)


def newest_package(packages, name):
    best = None
    for block in open(packages, encoding="utf-8").read().split("\n\n"):
        fields = dict(
            line.split(": ", 1) for line in block.splitlines() if ": " in line and not line.startswith(" ")
        )
        if fields.get("Package") != name:
            continue
        v = fields["Version"]
        if best is None or subprocess.run(["dpkg", "--compare-versions", v, "gt", best]).returncode == 0:
            best = v
    return best


def png_size(url):
    try:
        with urllib.request.urlopen(url, timeout=20) as r:
            head = r.read(24)
        return struct.unpack(">II", head[16:24])
    except Exception:
        return None


def main(metainfo, svg, packages, out):
    root = ET.parse(metainfo).getroot()
    cid = root.findtext("id")
    pkg = "klistra"
    version = newest_package(packages, pkg)
    if version is None:
        sys.exit(f"{pkg} is not in {packages}")
    icon = f"{pkg}_{cid}.png"
    os.makedirs(out, exist_ok=True)

    y = []
    y.append("---")
    y.append("File: DEP-11")
    y.append("Version: '0.14'")
    y.append(f"Origin: {ORIGIN}")
    y.append("---")
    y.append(f"Type: {root.get('type')}")
    y.append(f"ID: {cid}")
    y.append(f"Package: {pkg}")
    y.append(f"Name:\n  C: {q(root.findtext('name'))}")
    y.append(f"Summary:\n  C: {q(root.findtext('summary'))}")
    dev = root.find("developer")
    if dev is not None:
        y.append(f"Developer:\n  id: {q(dev.get('id'))}\n  name:\n    C: {q(dev.findtext('name'))}")
    y.append(f"Description:\n  C: {q(inner_xml(root.find('description')))}")
    y.append(f"ProjectLicense: {q(root.findtext('project_license'))}")
    y.append("Categories:")
    y += [f"- {q(c.text)}" for c in root.iter("category")]
    y.append("Keywords:\n  C:")
    y += [f"  - {q(k.text)}" for k in root.iter("keyword")]
    y.append("Launchable:\n  desktop-id:")
    y += [f"  - {q(l.text)}" for l in root.iter("launchable")]
    y.append("Url:")
    y += [f"  {u.get('type')}: {q(u.text)}" for u in root.iter("url")]
    y.append("Icon:\n  cached:")
    for px, scale in SIZES:
        y.append(f"  - name: {q(icon)}\n    width: {px}\n    height: {px}" + (f"\n    scale: {scale}" if scale > 1 else ""))
    remote = root.find("icon[@type='remote']")
    if remote is not None:
        y.append(f"  remote:\n  - url: {q(remote.text)}\n    width: 256\n    height: 256")
    y.append("Screenshots:")
    for s in root.iter("screenshot"):
        url = s.findtext("image")
        if s.get("type") == "default":
            y.append("- default: true\n  caption:")
        else:
            y.append("- caption:")
        y.append(f"    C: {q(s.findtext('caption'))}")
        y.append(f"  source-image:\n    url: {q(url)}")
        size = png_size(url)
        if size:
            y.append(f"    width: {size[0]}\n    height: {size[1]}")
    y.append("Provides:\n  binaries:")
    y += [f"  - {q(b.text)}" for b in root.iter("binary")]
    y.append("ContentRating:\n  oars-1.1: {}")
    y.append("Releases:")
    for r in root.iter("release"):
        y.append(f"- version: {q(r.get('version'))}\n  type: stable\n  date: {q(r.get('date'))}")

    text = "\n".join(y) + "\n"
    with open(os.path.join(out, "Components-amd64.yml"), "w", encoding="utf-8") as f:
        f.write(text)
    with gzip.open(os.path.join(out, "Components-amd64.yml.gz"), "wt", encoding="utf-8") as f:
        f.write(text)

    for px, scale in SIZES:
        name = f"{px}x{px}" + (f"@{scale}" if scale > 1 else "")
        png = subprocess.run(
            ["rsvg-convert", "-w", str(px * scale), "-h", str(px * scale), svg],
            check=True, capture_output=True,
        ).stdout
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w") as tar:
            info = tarfile.TarInfo(icon)
            info.size = len(png)
            info.mode = 0o644
            tar.addfile(info, io.BytesIO(png))
        with gzip.open(os.path.join(out, f"icons-{name}.tar.gz"), "wb") as f:
            f.write(buf.getvalue())
    print(f"DEP-11 for {pkg} {version}: {out}")


if __name__ == "__main__":
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    main(*sys.argv[1:])
