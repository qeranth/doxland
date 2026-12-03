#!/usr/bin/env bash
set -euo pipefail

out_dir="${1:?usage: build-wasm.sh OUT_DIR}"
crate_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_dir="$(cd "$crate_dir/../../.." && pwd -P)"
cargo_home="$(cd "${CARGO_HOME:-$HOME/.cargo}" && pwd -P)"
rustup_home="$(cd "${RUSTUP_HOME:-$HOME/.rustup}" && pwd -P)"
target_dir="${CARGO_TARGET_DIR:-$repo_dir/core/target}"
bindgen_version="0.2.130"

if [[ "$(wasm-bindgen --version)" != "wasm-bindgen $bindgen_version" ]]; then
    echo "wasm-bindgen $bindgen_version is required (cargo install wasm-bindgen-cli --version $bindgen_version --locked)" >&2
    exit 1
fi

export CARGO_TARGET_DIR="$target_dir/wasm-reproducible-messages"
stage="$CARGO_TARGET_DIR/stage"
rm -rf "$stage"
mkdir -p "$stage"
tar -C "$crate_dir/.." --exclude=doxland-messages/target --exclude=doxland-e2e/target --exclude=doxland-e2e/fuzz \
    -cf - doxland-messages doxland-e2e | tar -C "$stage" -xf -
printf '[workspace]\nmembers = ["doxland-messages"]\nexclude = ["doxland-e2e"]\nresolver = "3"\n' > "$stage/Cargo.toml"
awk -v root="$stage/Cargo.toml" '
    /^\[/ { section = $0 }
    section == "[workspace]" { next }
    section ~ /^\[profile/ { print >> root; next }
    { print }
' "$crate_dir/Cargo.toml" > "$stage/doxland-messages/Cargo.toml"
cp "$crate_dir/Cargo.lock" "$stage/Cargo.lock"

export RUSTFLAGS="--remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$rustup_home=/rustup --remap-path-prefix=$repo_dir=/doxland --remap-path-prefix=$stage=/doxland/core/crates"
cargo rustc --manifest-path "$stage/doxland-messages/Cargo.toml" --locked --release \
    --target wasm32-unknown-unknown --no-default-features --features wasm --lib --crate-type cdylib
mkdir -p "$out_dir"
wasm-bindgen --target web --no-typescript --out-dir "$out_dir" \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/doxland_messages.wasm"
if strings "$out_dir/doxland_messages_bg.wasm" | grep -q -e "$HOME" -e "$repo_dir"; then
    echo "local paths leaked into doxland_messages_bg.wasm" >&2
    exit 1
fi
sha256sum "$out_dir/doxland_messages_bg.wasm" "$out_dir/doxland_messages.js"
