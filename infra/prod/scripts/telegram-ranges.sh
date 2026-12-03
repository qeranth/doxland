#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8
umask 022

RANGES_FILE="${DOXLAND_TELEGRAM_RANGES_FILE:-/etc/doxland/telegram-ranges.txt}"
NFT_FILE="${DOXLAND_TELEGRAM_NFT_FILE:-/etc/nftables.d/doxland-telegram.nft}"

die() { printf 'doxland-telegram-ranges: %s\n' "$*" >&2; exit 1; }
info() { printf 'doxland-telegram-ranges: %s\n' "$*"; }

[[ -f "$RANGES_FILE" && ! -L "$RANGES_FILE" ]] || die "$RANGES_FILE is missing; tgbot cannot reach Telegram until the operator writes it (OPERATIONS section 17)"
[[ "$(stat -c '%u %a' "$RANGES_FILE")" =~ ^0\ [0-7][0-4][0-4]$ ]] || die "$RANGES_FILE must belong to root and not be writable by others"

tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
python3 -I - "$RANGES_FILE" "$tmp" << 'EOF'
import ipaddress
import pathlib
import sys

source, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
nets = {4: set(), 6: set()}
for number, raw in enumerate(source.read_text(encoding="ascii").splitlines(), 1):
    line = raw.strip()
    if not line:
        continue
    try:
        net = ipaddress.ip_network(line, strict=True)
    except ValueError:
        sys.exit(f"line {number} is not a network in CIDR notation")
    if not net.is_global or net.prefixlen < (16 if net.version == 4 else 24):
        sys.exit(f"line {number}: {net} is not a plausible Telegram range")
    nets[net.version].add(net)
total = len(nets[4]) + len(nets[6])
if not nets[4] or not 2 <= total <= 64:
    sys.exit(f"{total} ranges; expected 2 to 64 with at least one IPv4 range")
for version, name in ((4, "telegram_v4"), (6, "telegram_v6")):
    elements = ", ".join(str(n) for n in sorted(nets[version], key=lambda n: (int(n.network_address), n.prefixlen)))
    body = f"flush set inet doxland {name}\n"
    if elements:
        body += f"add element inet doxland {name} {{ {elements} }}\n"
    (out / f"v{version}").write_text(body, encoding="ascii")
EOF
cat "$tmp/v4" "$tmp/v6" > "$tmp/nft"
mkdir -p "$(dirname "$NFT_FILE")"
install -m 0600 "$tmp/nft" "$NFT_FILE.new"
mv -f "$NFT_FILE.new" "$NFT_FILE"
if nft list table inet doxland > /dev/null 2>&1; then
  nft -f "$NFT_FILE"
fi
info "loaded $(grep -o '/' "$RANGES_FILE" | wc -l) Telegram ranges for doxland-tgbot"
