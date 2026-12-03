#!/usr/bin/env bash
set -euo pipefail

out_dir="${1:?usage: build-wasm.sh OUT_DIR}"
crate_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
workspace_dir="$(cd "$crate_dir/../.." && pwd -P)"
repo_dir="$(cd "$workspace_dir/.." && pwd -P)"
cargo_home="$(cd "${CARGO_HOME:-$HOME/.cargo}" && pwd -P)"
rustup_home="$(cd "${RUSTUP_HOME:-$HOME/.rustup}" && pwd -P)"
target_dir="${CARGO_TARGET_DIR:-$workspace_dir/target}"

export RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$rustup_home=/rustup --remap-path-prefix=$repo_dir=/doxland --remap-path-prefix=$workspace_dir=/doxland/core"
export CARGO_TARGET_DIR="$target_dir/wasm-reproducible"
cargo build --manifest-path "$workspace_dir/Cargo.toml" --locked --release \
    --target wasm32-unknown-unknown -p doxland-media-wasm
module="$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/doxland_media_wasm.wasm"
node --input-type=module -e '
import { readFileSync } from "node:fs";
const module = new WebAssembly.Module(readFileSync(process.argv[1]));
const imports = WebAssembly.Module.imports(module);
const exports = WebAssembly.Module.exports(module).map((item) => item.name).sort().join(",");
if (imports.length !== 0) {
    throw new Error(`the media module imports ${imports.length} items`);
}
if (exports !== "dx_alloc,dx_out,dx_reset,dx_run,memory") {
    throw new Error(`unexpected exports: ${exports}`);
}
' "$module"
if strings "$module" | grep -q -e "$HOME" -e "$repo_dir"; then
    echo "local paths leaked into the media module" >&2
    exit 1
fi
mkdir -p "$out_dir"
cp "$module" "$out_dir/doxland_media.wasm"
sha256sum "$out_dir/doxland_media.wasm"
