#!/usr/bin/env bash
set -euo pipefail
umask 022

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
QA="${DOXLAND_QA:-$HOME/.local/share/doxland-qa}"
CARGO="${CARGO:-$HOME/.cargo/bin/cargo}"
GO="${GO:-/usr/bin/go}"
NPM="${NPM:-npm}"
COMPOSER="${COMPOSER:-$QA/bin/composer}"
OUT="${1:-$ROOT/dist}"

die() { printf 'release: %s\n' "$*" >&2; exit 1; }
info() { printf 'release: %s\n' "$*" >&2; }

cd "$ROOT"
git rev-parse --git-dir > /dev/null 2>&1 || die "not a git checkout"
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || die "working tree has uncommitted changes"
VERSION="$(git describe --tags --always --abbrev=12)"
[[ "$VERSION" =~ ^[0-9A-Za-z._+-]{1,64}$ ]] || die "unusable version $VERSION"
EPOCH="$(git log -1 --format=%ct)"
COMMIT="$(git rev-parse HEAD)"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
STAGE="$WORK/stage"
mkdir -p "$STAGE/bin"

info "building doxland-core, doxland-keyd and doxland-media-worker"
(cd core && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" nice -n 10 "$CARGO" build --release --locked -p doxland-core -p doxland-keyd)
(cd core && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" nice -n 10 "$CARGO" build --release --locked -p doxland-media-worker --bin doxland-media-worker)
install -m 0755 core/target/release/doxland-core "$STAGE/bin/doxland-core"
install -m 0755 core/target/release/doxland-keyd "$STAGE/bin/doxland-keyd"
install -m 0755 core/target/release/doxland-media-worker "$STAGE/bin/doxland-media-worker"

info "building doxland-edge"
(cd edge && CGO_ENABLED=0 "$GO" build -trimpath -ldflags='-s -w -buildid=' -o "$STAGE/bin/doxland-edge" ./cmd/doxland-edge)

info "building doxland-pay and doxland-tgbot (the QA fakes are never part of a release)"
(cd pay && CGO_ENABLED=0 "$GO" build -trimpath -ldflags='-s -w -buildid=' -o "$STAGE/bin/doxland-pay" ./cmd/doxland-pay)
(cd tgbot && CGO_ENABLED=0 "$GO" build -trimpath -ldflags='-s -w -buildid=' -o "$STAGE/bin/doxland-tgbot" ./cmd/doxland-tgbot)

info "building doxland-cards"
cmp -s cards/internal/fonts/banner-fonts.json web/resources/data/banner-fonts.json || die "the cards banner fonts differ from the client's (make cards-fonts)"
(cd cards && CGO_ENABLED=0 "$GO" build -trimpath -ldflags='-s -w -buildid=' -o "$STAGE/bin/doxland-cards" ./cmd/doxland-cards)

info "building the client bundle (wasm modules and Vite) from the committed source tree"
SRC="$WORK/src"
mkdir -p "$SRC"
git archive --format=tar HEAD | tar -x -C "$SRC"
(cd "$SRC/web" && "$NPM" ci --ignore-scripts --no-fund --no-audit > /dev/null &&
  env -u CARGO_TARGET_DIR -u DOXLAND_WASM_DIR -u RUSTFLAGS SOURCE_DATE_EPOCH="$EPOCH" DOXLAND_COMMIT="$COMMIT" \
    DOXLAND_RELEASE="$VERSION" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" nice -n 10 "$NPM" run build > /dev/null)
[[ -f "$SRC/web/public/build/integrity.json" ]] || die "the client build wrote no integrity.json"

info "assembling web"
git archive --format=tar HEAD web | tar -x -C "$WORK"
mv "$WORK/web" "$STAGE/web"
(cd "$STAGE/web" && "$COMPOSER" install --no-dev --no-interaction --no-progress --prefer-dist --classmap-authoritative > /dev/null)
rm -rf "$STAGE/web/public/build"
cp -a "$SRC/web/public/build" "$STAGE/web/public/build"
rm -rf "$STAGE/web/node_modules" "$STAGE/web/tests" "$STAGE/web/storage" "$STAGE/web/public/hot" "$STAGE/web/vendor/bin" \
  "$STAGE/web/resources/wasm"
find "$STAGE/web" -name '.env*' -delete
rm -f "$STAGE/web/phpunit.xml" "$STAGE/web/phpstan.neon" "$STAGE/web/pint.json"

info "assembling scanner"
git archive --format=tar HEAD scanner | tar -x -C "$WORK"
mv "$WORK/scanner" "$STAGE/scanner"
rm -rf "$STAGE/scanner/tests"

printf '%s\n' "$VERSION" > "$STAGE/VERSION"

if find "$STAGE" -type l -print -quit | grep -q .; then
  die "the release tree contains symbolic links"
fi

mkdir -p "$OUT"
archive="$OUT/doxland-$VERSION.tar.zst"
tar --create --zstd --file="$archive" --directory="$STAGE" \
  --owner=0 --group=0 --numeric-owner --sort=name --mtime="@$EPOCH" --format=posix \
  --pax-option=exthdr.name=%d/PaxHeaders/%f,delete=atime,delete=ctime .
(cd "$OUT" && sha256sum "$(basename "$archive")" > "$(basename "$archive").sha256")
info "wrote $archive"
integrity="$OUT/doxland-$VERSION.integrity.json"
install -m 0644 "$STAGE/web/public/build/integrity.json" "$integrity"
info "wrote $integrity (publish it and its digest with the release notes, INTEGRITY.md §4)"

info "building the doxland command-line client"
CLI_STAGE="$WORK/cli"
mkdir -p "$CLI_STAGE/bin" "$CLI_STAGE/share/man/man1" "$CLI_STAGE/share/completions"
(cd cli && CGO_ENABLED=0 "$GO" build -trimpath -ldflags='-s -w -buildid=' -o "$CLI_STAGE/bin/doxland" ./cmd/doxland)
"$CLI_STAGE/bin/doxland" man > "$CLI_STAGE/share/man/man1/doxland.1"
"$CLI_STAGE/bin/doxland" completion bash > "$CLI_STAGE/share/completions/doxland.bash"
"$CLI_STAGE/bin/doxland" completion zsh > "$CLI_STAGE/share/completions/_doxland"
"$CLI_STAGE/bin/doxland" completion fish > "$CLI_STAGE/share/completions/doxland.fish"
printf '%s\n' "$VERSION" > "$CLI_STAGE/VERSION"
cli_archive="$OUT/doxland-cli-$VERSION-linux-amd64.tar.zst"
tar --create --zstd --file="$cli_archive" --directory="$CLI_STAGE" \
  --owner=0 --group=0 --numeric-owner --sort=name --mtime="@$EPOCH" --format=posix \
  --pax-option=exthdr.name=%d/PaxHeaders/%f,delete=atime,delete=ctime .
(cd "$OUT" && sha256sum "$(basename "$cli_archive")" > "$(basename "$cli_archive").sha256")
info "wrote $cli_archive"
printf '%s\n' "$archive" "$integrity" "$cli_archive"
