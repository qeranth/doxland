#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SELF="infra/ci/check-hosts.sh"

hosts=(
  'api\.telegram\.org'
  'infura\.io' 'alchemy(api)?\.(com|io)' 'quiknode\.pro' 'llamarpc\.com' 'publicnode\.com' 'ankr\.com' 'blastapi\.io'
  'chainstack\.com' 'getblock\.io' 'drpc\.org' 'cloudflare-eth\.com' 'etherscan\.io' 'bscscan\.com' 'polygonscan\.com'
  'arbiscan\.io' 'basescan\.org' 'bsc-dataseed' 'polygon-rpc\.com' 'arb1\.arbitrum\.io' 'mainnet\.base\.org'
  'trongrid\.io' 'tronscan\.org' 'tronstack\.io' 'mainnet-beta\.solana\.com' 'helius(-rpc)?\.(com|xyz|dev)' 'solscan\.io'
  'toncenter\.com' 'tonapi\.io' 'tonscan\.org' 'tonviewer\.com' 'blockstream\.info' 'mempool\.space' 'blockchair\.com'
  'blockcypher\.com' 'litecoinspace\.org' 'trezor\.io' 'api\.coinbase\.com' 'api\.exchange\.coinbase\.com'
  'api\.kraken\.com' 'api\.binance\.com' 'data-api\.binance\.vision' 'api\.coingecko\.com' 'pro-api\.coingecko\.com'
)

allowed() {
  case "$1" in
    "$SELF" | docs/*.md) return 0 ;;
    infra/prod/env/*.env.example) return 0 ;;
    pay/internal/registry/*_test.go | tgbot/internal/config/*_test.go) return 1 ;;
    pay/internal/registry/*.go | tgbot/internal/config/config.go) return 0 ;;
  esac
  return 1
}

pattern="$(
  IFS='|'
  printf '%s' "${hosts[*]}"
)"
found=0
while IFS= read -r -d '' file; do
  [[ -f "$ROOT/$file" ]] || continue
  allowed "$file" && continue
  matches="$(grep -n -i -I -E -o "$pattern" -- "$ROOT/$file" || true)"
  [[ -n "$matches" ]] || continue
  found=1
  while IFS= read -r line; do
    printf 'check-hosts: %s:%s names a real Telegram, chain or price host\n' "$file" "$line" >&2
  done <<< "$matches"
done < <(git -C "$ROOT" ls-files -z --cached --others --exclude-standard)

if [[ $found -ne 0 ]]; then
  printf 'check-hosts: tests, fixtures, QA configs and code use the QA fakes on 127.0.0.1; real hosts belong only in the production env templates, pay/internal/registry and the tgbot production default (SPEC 22.12 M105)\n' >&2
  exit 1
fi
printf 'check-hosts: no real Telegram, chain or price host outside the production templates\n'
