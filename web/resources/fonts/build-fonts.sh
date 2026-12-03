#!/usr/bin/env bash
set -euo pipefail
umask 022

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
SOURCE_DIR="${DOXLAND_FONT_SOURCE:-/usr/share/fonts/truetype/liberation}"
COPYRIGHT="${DOXLAND_FONT_COPYRIGHT:-/usr/share/doc/fonts-liberation/copyright}"
SOURCES=(
  "d18235f1e874771f4eaec3ddd6ddb4db849d334bdc6930c5c2185d9344834e62 LiberationMono-Regular.ttf"
  "50464e64aaadea741fb9516748aee296d570439406be11d63df22294e77ba867 LiberationMono-Bold.ttf"
)

die() { printf 'build-fonts: %s\n' "$*" >&2; exit 1; }
info() { printf 'build-fonts: %s\n' "$*" >&2; }

command -v uv > /dev/null || die "uv missing"
command -v sha256sum > /dev/null || die "sha256sum missing"
for entry in "${SOURCES[@]}"; do
  sum="${entry%% *}"
  name="${entry#* }"
  [[ -f "$SOURCE_DIR/$name" && ! -L "$SOURCE_DIR/$name" ]] || die "$SOURCE_DIR/$name missing"
  [[ "$(sha256sum -- "$SOURCE_DIR/$name" | cut -d' ' -f1)" == "$sum" ]] || die "$name is not Liberation Mono 2.1.5 as fonts-liberation 1:2.1.5 ships it"
done
[[ -f "$COPYRIGHT" ]] || die "$COPYRIGHT missing"

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT

cat > "$WORK/requirements.txt" << 'REQ'
fonttools==4.66.1 --hash=sha256:7b8ff9e0edbcee2fbf7dff0c41b9041c1901c26acf64e23adb67495012df11de
brotli==1.2.0 --hash=sha256:072e7624b1fc4d601036ab3f4f27942ef772887e876beff0301d261210bca97f
REQ

info "creating a temporary environment"
uv venv --quiet --python 3.12 "$WORK/venv"
VIRTUAL_ENV="$WORK/venv" uv pip install --quiet --require-hashes --no-deps --offline -r "$WORK/requirements.txt" \
  || VIRTUAL_ENV="$WORK/venv" uv pip install --quiet --require-hashes --no-deps -r "$WORK/requirements.txt"
PY="$WORK/venv/bin/python"

LATIN="U+0000-00FF,U+0131,U+011E-011F,U+0130,U+015E-015F,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+2000-206F,U+20AC,U+2122,U+2190-21FF,U+2212,U+2215,U+2500-259F,U+FEFF,U+FFFD"
LATIN_EXT="U+0100-010F,U+0110-011D,U+0120-012F,U+0132-0151,U+0154-015D,U+0160-024F,U+0259,U+1E00-1EFF,U+20A0-20AB,U+20AD-20C0,U+2C60-2C7F,U+A720-A7FF"
CYRILLIC="U+0400-052F,U+1C80-1C8F,U+2116,U+2DE0-2DFF,U+A640-A69F"
GREEK="U+0370-03FF,U+1F00-1FFF"

rename() {
  local src="$1" dest="$2" style="$3"
  "$PY" -I - "$src" "$dest" "$style" << 'PYTHON'
import sys
from fontTools.ttLib import TTFont

src, dest, style = sys.argv[1], sys.argv[2], sys.argv[3]
font = TTFont(src, recalcTimestamp=False)
names = {
    1: "Doxland Mono",
    3: "Doxland Mono " + style,
    4: "Doxland Mono" if style == "Regular" else "Doxland Mono " + style,
    6: "DoxlandMono-" + style,
    16: "Doxland Mono",
    17: style,
}
table = font["name"]
for record in list(table.names):
    if record.nameID in names:
        table.setName(names[record.nameID], record.nameID, record.platformID, record.platEncID, record.langID)
for record in table.names:
    if "Liberation" in record.toUnicode() and record.nameID not in (0, 7, 13, 14):
        sys.exit("name record %d still carries the reserved name" % record.nameID)
font.save(dest, reorderTables=True)
PYTHON
}

subset() {
  local src="$1" dest="$2" unicodes="$3"
  "$WORK/venv/bin/pyftsubset" "$src" \
    --output-file="$dest" \
    --flavor=woff2 \
    --drop-tables+=FFTM \
    --layout-features='*' \
    --name-IDs='0,1,2,3,4,5,6,13,14' \
    --unicodes="$unicodes"
}

STAGE="$WORK/out"
mkdir -p "$STAGE"
for weight in 400 700; do
  if [[ "$weight" == 400 ]]; then
    style="Regular"
  else
    style="Bold"
  fi
  renamed="$WORK/DoxlandMono-$style.ttf"
  rename "$SOURCE_DIR/LiberationMono-$style.ttf" "$renamed" "$style"
  subset "$renamed" "$STAGE/doxland-mono-latin-$weight.woff2" "$LATIN"
  subset "$renamed" "$STAGE/doxland-mono-latin-ext-$weight.woff2" "$LATIN_EXT"
  subset "$renamed" "$STAGE/doxland-mono-cyrillic-$weight.woff2" "$CYRILLIC"
  subset "$renamed" "$STAGE/doxland-mono-greek-$weight.woff2" "$GREEK"
done

"$PY" -I - "$STAGE" << 'PYTHON'
import sys
from pathlib import Path
from fontTools.ttLib import TTFont

for path in sorted(Path(sys.argv[1]).glob("*.woff2")):
    font = TTFont(str(path))
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 6) and "Doxland Mono" not in record.toUnicode() and "DoxlandMono" not in record.toUnicode():
            sys.exit("%s: name record %d was not renamed" % (path.name, record.nameID))
        if record.nameID not in (0, 13, 14) and "Liberation" in record.toUnicode():
            sys.exit("%s: name record %d carries the reserved name" % (path.name, record.nameID))
    if font["head"].unitsPerEm != 2048:
        sys.exit("%s: unexpected units per em" % path.name)
PYTHON

{
  printf 'Doxland Mono is Liberation Mono 2.1.5, renamed because "Liberation" is a Reserved\n'
  printf 'Font Name, and subset to WOFF2. It is distributed under the same licence.\n\n'
  awk '
    /^Files: \*$/ { block = 1; next }
    block && /^Files: / { exit }
    block && /^Copyright:$/ { section = "copyright"; next }
    block && /^License: / { section = "license"; print ""; next }
    block && section != "" {
      line = $0
      sub(/^ /, "", line)
      if (line == ".") { line = "" }
      print line
    }
  ' "$COPYRIGHT"
} > "$STAGE/OFL.txt"
grep -q 'SIL OPEN FONT LICENSE Version 1.1' "$STAGE/OFL.txt" || die "the licence text was not found in $COPYRIGHT"

(cd "$STAGE" && sha256sum -- *.woff2 > SHA256SUMS)

for file in "$STAGE"/*.woff2 "$STAGE/OFL.txt" "$STAGE/SHA256SUMS"; do
  install -m 0644 "$file" "$HERE/$(basename "$file")"
done
info "wrote $(cd "$STAGE" && ls -- *.woff2 | wc -l) font files to $HERE"
