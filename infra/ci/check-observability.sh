#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
OBS="$ROOT/infra/prod/observability"
QA="${DOXLAND_QA:-$HOME/.local/share/doxland-qa}"

die() { printf 'check-observability: %s\n' "$*" >&2; exit 1; }
info() { printf 'check-observability: %s\n' "$*"; }

PROMTOOL="${PROMTOOL:-}"
if [[ -z "$PROMTOOL" ]]; then
  if [[ -x "$QA/bin/promtool" ]]; then
    PROMTOOL="$QA/bin/promtool"
  elif command -v promtool > /dev/null; then
    PROMTOOL="$(command -v promtool)"
  else
    die "promtool missing: infra/ci/setup-qa.sh promtool"
  fi
fi

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
"$PROMTOOL" check config "$OBS/prometheus/prometheus.yml" > "$work/config.log" 2>&1 || {
  cat "$work/config.log" >&2
  die "prometheus.yml rejected"
}
"$PROMTOOL" check rules "$OBS"/prometheus/rules/*.yml > "$work/rules.log" 2>&1 || {
  cat "$work/rules.log" >&2
  die "rule files rejected"
}
(cd "$OBS/prometheus" && "$PROMTOOL" test rules tests/*.yml) > "$work/tests.log" 2>&1 || {
  cat "$work/tests.log" >&2
  die "alert unit tests failed"
}
info "promtool: configuration, rules and alert tests pass"
python3 -I "$ROOT/infra/ci/check_observability.py" "$ROOT"
