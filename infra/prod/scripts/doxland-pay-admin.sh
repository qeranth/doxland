#!/usr/bin/env bash
set -euo pipefail
umask 077

ENV_FILE=/etc/doxland/pay.env
PAY_BIN=/opt/doxland/current/bin/doxland-pay
SERVICE_USER=doxland-pay
KEEP=(PATH LANG TZ TERM)

die() { printf 'doxland-pay-admin: %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "run as root"
[[ $# -gt 0 ]] || die "usage: doxland-pay-admin COMMAND [ARGS...] (address, xpub, token, pins, status, network, asset, rescan, invariants, registry, audit)"
case "$1" in
  address | xpub | token | pins | status | network | asset | rescan | invariants | registry | audit) ;;
  *) die "unknown operator command $1" ;;
esac
[[ -f "$ENV_FILE" && ! -L "$ENV_FILE" && "$(stat -c '%u %a' "$ENV_FILE")" == "0 600" ]] || die "$ENV_FILE must be a regular root-owned file with mode 600"
[[ -x "$PAY_BIN" ]] || die "$PAY_BIN is not installed (deploy a release first)"
if [[ " $* " == *" --confirm "* && ! -t 0 ]]; then
  die "confirming forms need the operator's terminal"
fi

lines=()
while IFS= read -r line || [[ -n "$line" ]]; do
  [[ -z "$line" ]] && continue
  [[ "$line" =~ ^[A-Z][A-Z0-9_]{0,63}= ]] || die "$ENV_FILE has a line that is not NAME=VALUE"
  lines+=("$line")
done < "$ENV_FILE"

term="${TERM:-dumb}"
while IFS= read -r name; do
  case " ${KEEP[*]} " in
    *" $name "*) ;;
    *) unset "$name" 2> /dev/null || true ;;
  esac
done < <(compgen -e)
export PATH=/usr/bin:/bin LANG=C.UTF-8 TZ=UTC TERM="$term"
for line in "${lines[@]}"; do
  export "${line?}"
done
exec setpriv --reuid="$SERVICE_USER" --regid="$SERVICE_USER" --init-groups --no-new-privs -- "$PAY_BIN" "$@"
