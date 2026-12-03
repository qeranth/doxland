#!/usr/bin/env bash
set -euo pipefail
umask 022

RANGES_FILE="${DOXLAND_RANGES_FILE:-/etc/doxland/cloudflare-ranges.txt}"
NFT_FILE="${DOXLAND_RANGES_NFT_FILE:-/etc/nftables.d/doxland-cloudflare.nft}"
V4_URL=https://www.cloudflare.com/ips-v4
V6_URL=https://www.cloudflare.com/ips-v6

die() { printf 'doxland-cloudflare-ranges: %s\n' "$*" >&2; exit 1; }
info() { printf 'doxland-cloudflare-ranges: %s\n' "$*"; }

fetch() {
  curl --silent --show-error --fail --location --proto '=https' --proto-redir '=https' --tlsv1.2 \
    --max-time 20 --max-filesize 65536 "$1"
}

validate() {
  python3 -I -c '
import ipaddress, sys
version = int(sys.argv[1])
out = []
for raw in sys.stdin.read().splitlines():
    line = raw.strip()
    if not line:
        continue
    net = ipaddress.ip_network(line, strict=True)
    if net.version != version or net.prefixlen < (8 if version == 4 else 20):
        raise SystemExit(f"unexpected range {line}")
    out.append(str(net))
if not 3 <= len(out) <= 200:
    raise SystemExit("unexpected number of ranges")
print("\n".join(sorted(set(out))))
' "$1"
}

command -v flock > /dev/null || die "flock missing"
LOCK_FILE="$(dirname "$RANGES_FILE")/.cloudflare-ranges.lock"
exec 9> "$LOCK_FILE"
flock -w 60 9 || die "another run holds $LOCK_FILE"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
fetch "$V4_URL" | validate 4 > "$tmp/v4" || die "IPv4 ranges unavailable or invalid"
fetch "$V6_URL" | validate 6 > "$tmp/v6" || die "IPv6 ranges unavailable or invalid"
cat "$tmp/v4" "$tmp/v6" > "$tmp/ranges"
{
  printf 'flush set inet doxland cloudflare_v4\n'
  printf 'add element inet doxland cloudflare_v4 { %s }\n' "$(paste -sd, "$tmp/v4" | sed 's/,/, /g')"
  printf 'flush set inet doxland cloudflare_v6\n'
  printf 'add element inet doxland cloudflare_v6 { %s }\n' "$(paste -sd, "$tmp/v6" | sed 's/,/, /g')"
} > "$tmp/nft"

changed=0
if [[ -s "$RANGES_FILE" ]]; then
  old="$(wc -l < "$RANGES_FILE")"
  new="$(wc -l < "$tmp/ranges")"
  if ((new * 2 < old)) && [[ "${DOXLAND_RANGES_ALLOW_SHRINK:-}" != yes ]]; then
    die "the published list shrank from $old to $new ranges; keeping the old list (DOXLAND_RANGES_ALLOW_SHRINK=yes overrides)"
  fi
fi
if ! cmp -s "$tmp/ranges" "$RANGES_FILE" 2> /dev/null; then
  install -m 0644 "$tmp/ranges" "$RANGES_FILE.new"
  mv -f "$RANGES_FILE.new" "$RANGES_FILE"
  changed=1
fi
mkdir -p "$(dirname "$NFT_FILE")"
install -m 0600 "$tmp/nft" "$NFT_FILE.new"
mv -f "$NFT_FILE.new" "$NFT_FILE"
if nft list table inet doxland > /dev/null 2>&1; then
  nft -f "$NFT_FILE"
fi
if [[ $changed -eq 1 ]]; then
  systemctl try-restart doxland-edge.service
  info "ranges updated ($(wc -l < "$tmp/v4") IPv4, $(wc -l < "$tmp/v6") IPv6)"
else
  info "ranges unchanged"
fi
