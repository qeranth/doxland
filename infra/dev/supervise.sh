#!/usr/bin/env bash
set -u

delay="${1:-}"
[[ "$delay" =~ ^[1-9][0-9]?$ ]] || {
  printf 'supervise: usage: supervise.sh DELAY_SECONDS COMMAND [ARG...]\n' >&2
  exit 2
}
shift
[[ $# -gt 0 ]] || {
  printf 'supervise: missing command\n' >&2
  exit 2
}

stopping=0
child=0
stop() {
  stopping=1
  [[ $child -gt 0 ]] && kill -TERM "$child" 2> /dev/null
}
trap stop TERM INT HUP

while :; do
  "$@" &
  child=$!
  status=0
  while :; do
    wait "$child"
    status=$?
    kill -0 "$child" 2> /dev/null || break
  done
  child=0
  ((stopping)) && exit "$status"
  printf '{"level":"warn","service":"stack","msg":"supervised process exited","status":%d,"restart_in_s":%d}\n' "$status" "$delay" >&2
  sleep "$delay" &
  wait $! || true
  ((stopping)) && exit 0
done
