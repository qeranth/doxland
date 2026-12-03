#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8
umask 022

TEXTFILE_DIR="${DOXLAND_TEXTFILE_DIR:-/var/lib/prometheus/node-exporter}"
NAMES=(archive.ubuntu.com security.ubuntu.com deb.torproject.org apt.postgresql.org)
STAMP=/var/lib/apt/periodic/update-success-stamp
KEYRING=/etc/apt/keyrings/torproject.gpg

die() { printf 'doxland-dns-check: %s\n' "$*" >&2; exit 1; }

resolves() {
  local out
  out="$(resolvectl query --cache=no --legend=yes "$1" 2> /dev/null)" || return 1
  [[ "$out" == *"acquired via local or encrypted transport: yes"* ]]
}

resolved_property() {
  busctl get-property org.freedesktop.resolve1 /org/freedesktop/resolve1 org.freedesktop.resolve1.Manager "$1" 2> /dev/null
}

global_tls() {
  [[ "$(resolved_property DNSOverTLS)" == 's "yes"' && "$(resolved_property Domains)" == *' 0 "." true'* ]]
}

key_expiry() {
  GNUPGHOME="$work/gnupg" gpg --batch --quiet --show-keys --with-colons "$KEYRING" 2> /dev/null | awk -F: '
    ($1 == "pub" || $1 == "sub") && $12 ~ /s/ && $2 != "r" && $2 != "e" && $7 ~ /^[0-9]+$/ {
      if ($1 == "sub") { if ($7 > sub_max) sub_max = $7 } else { pub = $7 }
    }
    END { if (sub_max) print sub_max; else if (pub) print pub }'
}

[[ -d "$TEXTFILE_DIR" ]] || exit 0
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
install -d -m 0700 "$work/gnupg"
{
  printf '# HELP doxland_dns_ok 1 when the name resolved through the global DNS over TLS servers.\n'
  printf '# TYPE doxland_dns_ok gauge\n'
  for name in "${NAMES[@]}"; do
    if resolves "$name"; then ok=1; else ok=0; fi
    printf 'doxland_dns_ok{name="%s"} %d\n' "$name" "$ok"
  done
  printf '# HELP doxland_dns_tls_ok 1 when systemd-resolved uses DNS over TLS for its global servers.\n'
  printf '# TYPE doxland_dns_tls_ok gauge\n'
  if global_tls; then printf 'doxland_dns_tls_ok 1\n'; else printf 'doxland_dns_tls_ok 0\n'; fi
  if [[ -f "$STAMP" ]]; then
    printf '# HELP doxland_apt_update_age_seconds Seconds since the last successful package list update.\n'
    printf '# TYPE doxland_apt_update_age_seconds gauge\n'
    printf 'doxland_apt_update_age_seconds %d\n' "$(($(date +%s) - $(stat -c %Y "$STAMP")))"
  fi
  if [[ -s "$KEYRING" ]]; then
    expiry="$(key_expiry)"
    if [[ "$expiry" =~ ^[0-9]+$ ]]; then
      printf '# HELP doxland_apt_key_expiry_timestamp_seconds Expiry of the newest signing key of a pinned archive key.\n'
      printf '# TYPE doxland_apt_key_expiry_timestamp_seconds gauge\n'
      printf 'doxland_apt_key_expiry_timestamp_seconds{key="torproject"} %d\n' "$expiry"
    fi
  fi
} > "$work/doxland_dns.prom"
install -m 0644 "$work/doxland_dns.prom" "$TEXTFILE_DIR/.doxland_dns.prom.new" || die "cannot write to $TEXTFILE_DIR"
mv -f "$TEXTFILE_DIR/.doxland_dns.prom.new" "$TEXTFILE_DIR/doxland_dns.prom"
