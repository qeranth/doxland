#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

CURRENT="${DOXLAND_CURRENT:-/opt/doxland/current}"
KEEP_DAYS="${DOXLAND_CARRIED_DAYS:-7}"

die() { printf 'assets-prune: %s\n' "$*" >&2; exit 1; }

[[ "$KEEP_DAYS" =~ ^[0-9]{1,3}$ ]] || die "DOXLAND_CARRIED_DAYS must be a number of days"
build="$(readlink -f "$CURRENT")/web/public/build"
list="$build/.carried"
[[ -f "$list" ]] || exit 0
[[ -f "$build/integrity.json" ]] || die "$build/integrity.json missing"
cutoff="$(date -u -d "-$KEEP_DAYS days" +%F)"
own="$(grep -o '"/build/assets/[A-Za-z0-9._-]*"' "$build/integrity.json" | tr -d '"' | sed 's#^/build/assets/##')"
kept="$(mktemp "$build/.carried.XXXXXX")"
removed=0
while read -r day name source; do
  [[ "$day" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ && "$name" =~ ^[A-Za-z0-9._-]+$ && -n "$source" ]] || continue
  if [[ "$day" < "$cutoff" ]] && ! grep -qxF "${name%.br}" <<< "$own"; then
    rm -f -- "$build/assets/$name"
    removed=$((removed + 1))
  else
    printf '%s %s %s\n' "$day" "$name" "$source" >> "$kept"
  fi
done < "$list"
chmod 0644 "$kept"
mv -f -- "$kept" "$list"
printf 'assets-prune: removed %d carried assets older than %d days\n' "$removed" "$KEEP_DAYS"
