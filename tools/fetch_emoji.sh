#!/bin/sh
# Downloads the Unicode and CLDR inputs for tools/gen_emoji.py.
set -e
cd "$(dirname "$0")/../assets/emoji"
CLDR=46.0.0
curl -sSfLo emoji-test.txt https://unicode.org/Public/emoji/latest/emoji-test.txt
for l in en sv da no fi is et de fr es it nl pl pt ru uk el tr ar ja ko zh; do
  curl -sSfLo "annotations-$l.json" "https://cdn.jsdelivr.net/npm/cldr-annotations-full@$CLDR/annotations/$l/annotations.json"
  curl -sSfLo "derived-$l.json" "https://cdn.jsdelivr.net/npm/cldr-annotations-derived-full@$CLDR/annotationsDerived/$l/annotations.json"
done
