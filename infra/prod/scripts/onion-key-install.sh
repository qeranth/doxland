#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C.UTF-8

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SERVICE_DIR=/var/lib/tor-instances/doxland/onion
OWNER=_tor-doxland
NAMES=(hostname hs_ed25519_public_key hs_ed25519_secret_key)

die() { printf 'onion-key-install: %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "run as root"
id -u "$OWNER" > /dev/null 2>&1 || die "$OWNER does not exist; run provision.sh --steps tor first"
[[ ! -t 0 ]] || die "pipe a tar archive of ${NAMES[*]} into standard input (OPERATIONS section 28.4)"
work="$(mktemp -d /run/doxland-onion-key.XXXXXX)"
cleanup() {
  [[ ! -f "$work/hs_ed25519_secret_key" ]] || shred -u "$work/hs_ed25519_secret_key"
  rm -rf -- "$work"
}
trap cleanup EXIT
tar -xf - -C "$work" --no-same-owner --no-same-permissions "${NAMES[@]}" 2> /dev/null ||
  die "the archive must hold exactly these members: ${NAMES[*]}"
for name in "${NAMES[@]}"; do
  [[ -f "$work/$name" && ! -L "$work/$name" ]] || die "$name is not a regular file"
done
host="$(python3 -I "$HERE/onion-key-check.py" "$work")" || die "the key files did not pass onion-key-check.py"
if [[ -e "$SERVICE_DIR/hs_ed25519_secret_key" ]]; then
  for name in "${NAMES[@]}"; do
    cmp -s "$work/$name" "$SERVICE_DIR/$name" || die "another onion key is installed; withdraw it first (OPERATIONS section 28.7)"
  done
  printf 'onion-key-install: %s is already installed\n' "$host"
  exit 0
fi
install -d -m 0700 -o "$OWNER" -g "$OWNER" "$SERVICE_DIR"
for name in "${NAMES[@]}"; do
  install -m 0600 -o "$OWNER" -g "$OWNER" "$work/$name" "$SERVICE_DIR/.$name.new"
done
for name in "${NAMES[@]}"; do
  mv -f "$SERVICE_DIR/.$name.new" "$SERVICE_DIR/$name"
done
[[ "$(python3 -I "$HERE/onion-key-check.py" "$SERVICE_DIR")" == "$host" ]] || die "the installed copy does not pass onion-key-check.py"
printf 'onion-key-install: installed %s; next: provision.sh --steps onion\n' "$host"
