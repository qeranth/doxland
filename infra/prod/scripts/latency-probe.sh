#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

SECONDS_TOTAL="${1:-600}"
INTERVAL=0.5
TARGETS=(
  "pay http://127.0.0.1:21101/healthz"
  "prometheus http://127.0.0.1:9090/-/healthy"
  "core http://127.0.0.1:21090/api/v1/health"
  "web http://127.0.0.1:21081/up"
)

die() { printf 'latency-probe: %s\n' "$*" >&2; exit 1; }

[[ "$SECONDS_TOTAL" =~ ^[0-9]{1,5}$ && "$SECONDS_TOTAL" -ge 10 && "$SECONDS_TOTAL" -le 86400 ]] ||
  die "usage: latency-probe.sh [SECONDS] (10 to 86400, default 600)"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
printf 'cpuidle driver %s, governor %s, kernel %s\n' \
  "$(cat /sys/devices/system/cpu/cpuidle/current_driver 2> /dev/null || printf 'none')" \
  "$(cat /sys/devices/system/cpu/cpuidle/current_governor_ro 2> /dev/null || cat /sys/devices/system/cpu/cpuidle/current_governor 2> /dev/null || printf 'none')" \
  "$(uname -r)"
end=$((SECONDS + SECONDS_TOTAL))
while ((SECONDS < end)); do
  for t in "${TARGETS[@]}"; do
    name="${t%% *}"
    url="${t#* }"
    if ! took="$(curl -s -f -o /dev/null -w '%{time_total}' --max-time 2 -H "Host: ${DOXLAND_DOMAIN:-localhost}" "$url" 2> /dev/null)"; then
      took=2
    fi
    printf '%s\n' "$took" >> "$work/$name"
  done
  sleep "$INTERVAL"
done
for t in "${TARGETS[@]}"; do
  name="${t%% *}"
  sort -g "$work/$name" | awk -v n="$name" '{v[NR] = $1 * 1000} END {
    if (NR == 0) { printf "%-11s no samples\n", n; exit }
    printf "%-11s n=%d p50=%.2f p95=%.2f p99=%.2f max=%.2f ms\n", n, NR, v[int(NR * 0.5) + 1], v[int(NR * 0.95) + 1], v[int(NR * 0.99) + 1], v[NR] }'
done
grep -E '^(some|full)' /proc/pressure/cpu | sed 's/^/cpu pressure /'
grep -E '^(some|full)' /proc/pressure/io | sed 's/^/io pressure  /'
