#!/usr/bin/env bash
set -euo pipefail
umask 022

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
NPM="${NPM:-npm}"
OUT="${1:-$ROOT/target/client-reproduce}"

die() { printf 'client-reproduce: %s\n' "$*" >&2; exit 1; }
info() { printf 'client-reproduce: %s\n' "$*" >&2; }

[[ "$OUT" == /* && "$OUT" != "/" ]] || die "the output directory must be an absolute path"
command -v git > /dev/null || die "git missing"
command -v python3 > /dev/null || die "python3 missing"
git -C "$ROOT" rev-parse --git-dir > /dev/null 2>&1 || die "not a git checkout"
EPOCH="$(git -C "$ROOT" log -1 --format=%ct)"
[[ "$EPOCH" =~ ^[0-9]{1,12}$ ]] || die "cannot read the commit time"
COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
RELEASE="$(git -C "$ROOT" describe --tags --always --abbrev=12 --dirty)"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT

copy_tree() {
  local dest="$1"
  mkdir -p "$dest"
  (cd "$ROOT" && git ls-files -z --cached --others --exclude-standard |
    while IFS= read -r -d '' f; do
      [[ -f "$f" && ! -L "$f" ]] && printf '%s\0' "$f"
    done | tar --null --files-from=- --create --file=-) | tar --extract --file=- --directory="$dest"
}

build_in() {
  local dir="$1" log="$1.log"
  info "building the client in a clean copy ($(basename "$dir"))"
  if ! (cd "$dir/web" &&
    env -u CARGO_TARGET_DIR -u DOXLAND_WASM_DIR -u RUSTFLAGS "$NPM" ci --ignore-scripts --no-fund --no-audit --prefer-offline &&
    env -u CARGO_TARGET_DIR -u DOXLAND_WASM_DIR -u RUSTFLAGS SOURCE_DATE_EPOCH="$EPOCH" DOXLAND_COMMIT="$COMMIT" \
      DOXLAND_RELEASE="$RELEASE" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" nice -n 10 "$NPM" run build) > "$log" 2>&1; then
    tail -n 40 "$log" >&2
    die "the build in $(basename "$dir") failed"
  fi
  [[ -f "$dir/web/public/build/manifest.json" ]] || die "the build in $(basename "$dir") wrote no manifest"
}

check_manifest() {
  python3 -I - "$1" << 'EOF'
import hashlib
import json
import pathlib
import re
import sys

build = pathlib.Path(sys.argv[1])
manifest = build / "integrity.json"
if not manifest.is_file():
    sys.exit("integrity.json missing from the bundle")
data = json.loads(manifest.read_text(encoding="utf-8"))
assets = data.get("assets")
if not isinstance(assets, list) or not assets:
    sys.exit("integrity.json lists no assets")
paths = [a.get("path") for a in assets]
if paths != sorted(paths) or len(set(paths)) != len(paths):
    sys.exit("integrity.json assets are not sorted by path or repeat a path")
lines = []
for asset in assets:
    path, digest = asset.get("path"), asset.get("sha256")
    if not isinstance(path, str) or re.fullmatch(r"/build/assets/[A-Za-z0-9._-]+", path) is None:
        sys.exit(f"integrity.json names an unexpected path {path!r}")
    if not isinstance(digest, str) or re.fullmatch(r"[0-9a-f]{64}", digest) is None:
        sys.exit(f"integrity.json has a malformed sha256 for {path}")
    file = build / path.removeprefix("/build/")
    if not file.is_file() or hashlib.sha256(file.read_bytes()).hexdigest() != digest:
        sys.exit(f"{path} does not match its sha256 in integrity.json")
    lines.append(f"{digest} {path}\n")
total = hashlib.sha256("".join(lines).encode("ascii")).hexdigest()
if data.get("digest") != total:
    sys.exit("the integrity.json digest does not match its asset list")
listed = {path.removeprefix("/build/") for path in paths}
for file in (build / "assets").iterdir():
    if file.suffix in {".js", ".css", ".wasm"} and f"assets/{file.name}" not in listed:
        sys.exit(f"assets/{file.name} is served but missing from integrity.json")
print(total)
EOF
}

copy_tree "$WORK/a"
copy_tree "$WORK/b"
build_in "$WORK/a"
build_in "$WORK/b"
if ! diff -r --brief "$WORK/a/web/public/build" "$WORK/b/web/public/build" > "$WORK/diff"; then
  cat "$WORK/diff" >&2
  die "two clean builds of the same source differ"
fi
if grep -rlF -e "$WORK" -e "$ROOT" -e "$HOME" "$WORK/a/web/public/build" > "$WORK/paths"; then
  cat "$WORK/paths" >&2
  die "a local path leaked into the bundle"
fi
digest="$(check_manifest "$WORK/a/web/public/build")" || die "the bundle manifest is inconsistent"
rm -rf -- "$OUT"
mkdir -p "$(dirname "$OUT")"
cp -a "$WORK/a/web/public/build" "$OUT"
info "two clean builds are identical; bundle digest $digest"
info "reproduced bundle in $OUT (compare a deployment with: doxland verify-site URL)"
