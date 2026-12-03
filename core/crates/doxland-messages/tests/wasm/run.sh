#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo="$(cd "$here/../../../../.." && pwd -P)"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
"$repo/web/node_modules/.bin/tsc" --project "$here/tsconfig.json" --outDir "$out"
printf '{"type":"module"}\n' > "$out/package.json"
DOXLAND_REPO="$repo" node --test "$out/core/crates/doxland-messages/tests/wasm/vectors.test.mjs"
