#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

LIST="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/modules.list"
APACHE="${DOXLAND_APACHE_DIR:-/etc/apache2}"
DOXLAND_FILES=(conf-enabled/doxland-domain.conf conf-enabled/doxland-hardening.conf sites-enabled/doxland-public.conf sites-enabled/doxland-web-internal.conf)

die() { printf 'apache modules: %s\n' "$*" >&2; exit 1; }

ENABLE=()
DISABLE=()
CONFS=()
DROPS=()

read_list() {
  local verb name
  while read -r verb name || [[ -n "$verb" ]]; do
    [[ -n "$verb" ]] || continue
    [[ "$name" =~ ^[a-z0-9_.-]+$ ]] || die "invalid name '$name' in $LIST"
    case "$verb" in
      enable) ENABLE+=("$name") ;;
      disable) DISABLE+=("$name") ;;
      disable-conf) CONFS+=("$name") ;;
      drop-mod-conf) DROPS+=("$name") ;;
      *) die "unknown verb '$verb' in $LIST" ;;
    esac
  done < "$LIST"
  [[ ${#ENABLE[@]} -gt 0 ]] || die "$LIST enables no module"
}

apply() {
  local name
  a2dismod -q -f "${DISABLE[@]}" > /dev/null 2>&1 || true
  a2enmod -q "${ENABLE[@]}" > /dev/null
  a2disconf -q "${CONFS[@]}" > /dev/null 2>&1 || true
  for name in "${DROPS[@]}"; do
    rm -f "$APACHE/mods-enabled/$name.conf"
  done
  check
}

check() {
  local name file found=()
  for name in "${ENABLE[@]}"; do
    [[ -e "$APACHE/mods-enabled/$name.load" ]] || die "module $name is not enabled"
  done
  for name in "${DISABLE[@]}"; do
    [[ ! -e "$APACHE/mods-enabled/$name.load" ]] || die "module $name is enabled"
  done
  for name in "${CONFS[@]}"; do
    [[ ! -e "$APACHE/conf-enabled/$name.conf" ]] || die "configuration $name is enabled"
  done
  for name in "${DROPS[@]}"; do
    [[ ! -e "$APACHE/mods-enabled/$name.conf" ]] || die "the distribution's $name.conf is enabled (it maps /icons/ for every vhost)"
  done
  while IFS= read -r file; do
    for name in "${DOXLAND_FILES[@]}"; do
      [[ "$file" == "$APACHE/$name" ]] && continue 2
    done
    found+=("$file")
  done < <(grep -rlEi '^[[:space:]]*(Alias|AliasMatch|ScriptAlias|ScriptAliasMatch)[[:space:]]' "$APACHE/mods-enabled/" "$APACHE/conf-enabled/" "$APACHE/sites-enabled/" 2> /dev/null || true)
  [[ ${#found[@]} -eq 0 ]] || die "Alias directives outside doxland's files are active: ${found[*]}"
}

read_list
case "${1:-}" in
  apply) apply ;;
  check) check ;;
  *) die "usage: modules.sh apply|check" ;;
esac
