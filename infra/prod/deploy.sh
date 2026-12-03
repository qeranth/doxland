#!/usr/bin/env bash
set -euo pipefail
umask 022

DOXLAND=/opt/doxland
RELEASES="$DOXLAND/releases"
STATE=/var/lib/doxland
UV=/opt/doxland/tools/uv
PHP=/usr/bin/php8.3
PHP_INI=/etc/doxland/php/doxland-web-cli.ini
KEEP_RELEASES=5
READY_TIMEOUT=60
declare -A METRICS_PORT=([blue]=21092 [green]=21192)
RELEASE_DIR=""
STAGE="start"
LOCK_FILE=/run/lock/doxland-deploy.lock
ONION_SITE=/etc/apache2/sites-enabled/doxland-onion.conf
ONION_DOMAIN_CONF=/etc/apache2/conf-available/doxland-domain.conf
ONION_TEXTFILE=/var/lib/prometheus/node-exporter/doxland_onion.prom
PROD_SQL="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/postgres"

die() { printf 'deploy: %s (stage: %s)\n' "$*" "$STAGE" >&2; exit 1; }
info() { printf 'deploy: %s\n' "$*"; }
warn() { printf 'deploy: warning: %s\n' "$*" >&2; }

stage() {
  STAGE="$1"
  info "$1"
}

acquire_lock() {
  exec 9> "$LOCK_FILE"
  flock -n 9 || die "another deploy.sh holds $LOCK_FILE"
}

usage() {
  cat << EOF
usage: deploy.sh install RELEASE.tar.zst SHA256
       deploy.sh rollback
       deploy.sh reconfigure     (apply changed env files to the current release: web caches, web, core, edge)
       deploy.sh status
       deploy.sh keyd-upgrade
       deploy.sh split-roles     (once, owner-approved: core and web schemas to their owner roles, OPERATIONS 27.4)
       deploy.sh unsplit-roles   (the reverse step)
EOF
}

require_root() {
  [[ $EUID -eq 0 ]] || die "run as root"
  command -v flock > /dev/null || die "flock missing"
  acquire_lock
}

http_ok() {
  [[ "$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 "$1" 2> /dev/null || true)" == 200 ]]
}

wait_ok() {
  local url="$1" seconds="$2" i
  for ((i = 0; i < seconds * 2; i++)); do
    http_ok "$url" && return 0
    sleep 0.5
  done
  return 1
}

swap_link() {
  local target="$1" link="$2"
  ln -sfn "$target" "$link.new"
  mv -Tf "$link.new" "$link"
}

active_color() {
  local c
  c="$(cat "$STATE/core-active" 2> /dev/null || true)"
  case "$c" in
    blue | green) printf '%s' "$c" ;;
    *) printf 'none' ;;
  esac
}

other_color() {
  [[ "$1" == blue ]] && printf 'green' || printf 'blue'
}

as_service_user() {
  local user="$1" envfiles="$2" workdir="$3" rw=() env=() f
  shift 3
  [[ -z "${RW_PATHS-/var/lib/doxland/web}" ]] || rw=(-p ReadWritePaths="${RW_PATHS:-/var/lib/doxland/web}")
  for f in $envfiles; do env+=(-p EnvironmentFile="$f"); done
  systemd-run --quiet --wait --pipe --collect --service-type=exec \
    --uid="$user" --gid="$user" -p SupplementaryGroups=doxland-keyd-clients \
    "${env[@]}" -p WorkingDirectory="$workdir" \
    -p NoNewPrivileges=yes -p PrivateTmp=yes -p ProtectSystem=strict -p ProtectHome=yes \
    "${rw[@]}" -p IPAddressDeny=any -p IPAddressAllow=localhost \
    "$@"
}

check_archive() {
  local archive="$1" entry
  while IFS= read -r entry; do
    case "$entry" in
      /* | *..* | *\\*) die "unsafe path in archive" ;;
    esac
    [[ "$entry" =~ ^(\./)?(VERSION|bin|web|scanner|docs)(/|$) || "$entry" == "./" ]] || die "unexpected entry in archive"
  done < <(tar --zstd -tf "$archive")
  if tar --zstd -tvf "$archive" | awk '{print substr($1, 1, 1)}' | grep -qv '^[-d]$'; then
    die "archive contains links or special files"
  fi
}

verify_bundle() {
  python3 -I - "$1" << 'EOF'
import hashlib
import json
import pathlib
import re
import sys

build = pathlib.Path(sys.argv[1])
data = json.loads((build / "integrity.json").read_text(encoding="utf-8"))
lines = []
for asset in data["assets"]:
    path, digest = asset["path"], asset["sha256"]
    if re.fullmatch(r"/build/assets/[A-Za-z0-9._-]+", path) is None or re.fullmatch(r"[0-9a-f]{64}", digest) is None:
        sys.exit(f"integrity.json names {path!r}")
    if hashlib.sha256((build / path.removeprefix("/build/")).read_bytes()).hexdigest() != digest:
        sys.exit(f"{path} does not match integrity.json")
    lines.append(f"{digest} {path}\n")
if hashlib.sha256("".join(lines).encode("ascii")).hexdigest() != data["digest"]:
    sys.exit("the integrity.json digest does not match its assets")
EOF
}

prepare_release() {
  local archive="$1" sha="$2" version id dir
  [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || die "SHA256 must be 64 lowercase hex characters"
  printf '%s  %s\n' "$sha" "$archive" | sha256sum --quiet --strict -c - || die "checksum mismatch"
  check_archive "$archive"
  version="$(tar --zstd -xOf "$archive" ./VERSION 2> /dev/null || tar --zstd -xOf "$archive" VERSION)"
  [[ "$version" =~ ^[0-9A-Za-z._+-]{1,64}$ ]] || die "invalid VERSION in archive"
  id="$(date -u +%Y%m%dT%H%M%SZ)-$version"
  dir="$RELEASES/$id"
  [[ -e "$dir" ]] && die "release $id exists"
  install -d -m 0755 "$dir"
  tar --zstd -xf "$archive" -C "$dir" --no-same-owner --no-same-permissions --delay-directory-restore
  chown -R root:root "$dir"
  chmod -R u=rwX,go=rX "$dir"
  chmod 0755 "$dir/bin/doxland-core" "$dir/bin/doxland-edge" "$dir/bin/doxland-pay" "$dir/bin/doxland-tgbot" "$dir/bin/doxland-keyd" \
    "$dir/bin/doxland-cards"
  [[ ! -e "$dir/bin/doxland-pay-fakes" && ! -e "$dir/bin/doxland-tg-fakeapi" ]] || die "the release carries a QA fake"
  local f
  for f in bin/doxland-core bin/doxland-edge bin/doxland-pay bin/doxland-tgbot bin/doxland-keyd bin/doxland-cards web/artisan web/vendor/autoload.php web/public/index.php web/public/build/manifest.json web/public/build/integrity.json scanner/pyproject.toml scanner/uv.lock; do
    [[ -f "$dir/$f" ]] || die "release lacks $f"
  done
  if [[ ! -f "$dir/bin/doxland-media-worker" ]]; then
    if grep -qx 'DOXLAND_PUBLIC_PHOTOS=on' /etc/doxland/core.env; then
      die "release lacks bin/doxland-media-worker while public photos are on"
    fi
    warn "release lacks bin/doxland-media-worker; public photos must stay off while it runs"
  fi
  verify_bundle "$dir/web/public/build" || die "the client bundle does not match its integrity.json"
  info "building the scanner environment"
  (cd "$dir/scanner" && UV_PYTHON_INSTALL_DIR=/opt/doxland/python UV_CACHE_DIR=/var/cache/doxland-uv UV_PYTHON_DOWNLOADS=never \
    "$UV" sync --frozen --no-dev --no-editable --no-build --python-preference only-managed --python 3.14 > /dev/null)
  chown -R root:root "$dir/scanner/.venv"
  chmod -R go-w "$dir/scanner/.venv"
  info "building web caches"
  rm -rf "$dir/web/storage"
  ln -s /var/lib/doxland/web/storage "$dir/web/storage"
  install -d -m 0750 -o doxland-web -g doxland-web "$dir/web/bootstrap/cache" "$dir/web/compiled-views"
  local cmd
  for cmd in config:cache route:cache view:cache event:cache; do
    RW_PATHS="$dir/web/bootstrap/cache $dir/web/compiled-views /var/lib/doxland/web" \
      as_service_user doxland-web /etc/doxland/web.env "$dir/web" \
      -E VIEW_COMPILED_PATH="$dir/web/compiled-views" \
      "$PHP" -c "$PHP_INI" artisan "$cmd" --no-interaction > /dev/null
  done
  RW_PATHS="$dir/web/compiled-views /var/lib/doxland/web" \
    as_service_user doxland-web /etc/doxland/web.env "$dir/web" "$PHP" -c "$PHP_INI" > /dev/null << 'EOF'
<?php
require 'vendor/autoload.php';
$app = require 'bootstrap/app.php';
$app->make(Illuminate\Contracts\Console\Kernel::class)->bootstrap();
$health = new ReflectionClass(Illuminate\Foundation\Http\HealthCheck::class);
$app->make('blade.compiler')->compile(dirname($health->getFileName()).'/../resources/health-up.blade.php');
EOF
  chown -R root:root "$dir/web/bootstrap/cache" "$dir/web/compiled-views"
  chmod -R u=rwX,go=rX "$dir/web/bootstrap/cache" "$dir/web/compiled-views"
  RELEASE_DIR="$dir"
}

roles_split() {
  [[ "$(runuser -u postgres -- psql -X -At -d doxland -c "SELECT pg_get_userbyid(nspowner) FROM pg_namespace WHERE nspname = 'core'" 2> /dev/null)" == doxland_core_owner ]]
}

migrate_env() {
  local base="$1" extra="$2"
  if roles_split; then
    [[ -f "$extra" ]] || die "$extra is missing; the schemas belong to the owner roles (provision.sh writes it)"
    printf '%s %s' "$base" "$extra"
  else
    printf '%s' "$base"
  fi
}

migrate() {
  local dir="$1"
  info "migrating the core schema"
  RW_PATHS=/var/lib/doxland/blobs as_service_user doxland-core "$(migrate_env /etc/doxland/core.env /etc/doxland/core-migrate.env)" "$dir" "$dir/bin/doxland-core" migrate
  info "migrating the web schema"
  as_service_user doxland-web "$(migrate_env /etc/doxland/web.env /etc/doxland/web-migrate.env)" "$dir/web" "$PHP" -c "$PHP_INI" artisan migrate --force --no-interaction
  info "migrating the pay and tg schemas"
  RW_PATHS="" as_service_user doxland-pay /etc/doxland/pay-migrate.env "$dir" "$dir/bin/doxland-pay" migrate
  RW_PATHS="" as_service_user doxland-tgbot /etc/doxland/tgbot-migrate.env "$dir" "$dir/bin/doxland-tgbot" migrate
}

bot_configured() {
  [[ -n "$(sed -n 's/^DOXLAND_TG_BOT_TOKEN=//p' /etc/doxland/tgbot.env 2> /dev/null)" ]]
}

restart_payments() {
  systemctl enable doxland-pay.service doxland-tgbot.service doxland-telegram-ranges.path > /dev/null
  systemctl restart doxland-pay.service || warn "doxland-pay did not start; see journalctl -u doxland-pay (first setup: OPERATIONS section 16)"
  if bot_configured; then
    systemctl restart doxland-tgbot.service || warn "doxland-tgbot did not start; see journalctl -u doxland-tgbot (OPERATIONS section 17)"
  else
    info "doxland-tgbot waits for its bot token in /etc/doxland/tgbot.env (OPERATIONS section 17)"
  fi
}

switch_core() {
  local dir="$1" active next
  active="$(active_color)"
  if [[ "$active" == none ]]; then next=blue; else next="$(other_color "$active")"; fi
  info "starting core $next next to ${active}"
  systemctl stop "doxland-core@$next.service" 2> /dev/null || true
  swap_link "$dir" "$DOXLAND/core-$next"
  systemctl start "doxland-core@$next.service" || {
    systemctl stop "doxland-core@$next.service" || true
    die "core $next failed to start; $active keeps serving"
  }
  if ! wait_ok "http://127.0.0.1:${METRICS_PORT[$next]}/readyz" "$READY_TIMEOUT"; then
    systemctl stop "doxland-core@$next.service" || true
    die "core $next did not become ready; $active keeps serving"
  fi
  systemctl enable "doxland-core@$next.service" > /dev/null
  if [[ "$active" != none ]]; then
    systemctl stop "doxland-core@$active.service"
    systemctl disable "doxland-core@$active.service" > /dev/null
  fi
  printf '%s\n' "$next" > "$STATE/core-active"
  info "core $next is serving"
}

keyd_ready() {
  local keyd="$DOXLAND/keyd"
  if [[ ! -L "$keyd" ]]; then
    ln -sfn "$1" "$keyd.tmp"
    mv -T "$keyd.tmp" "$keyd"
    info "the key service runs the binary of $(basename "$1")"
  fi
  systemctl enable doxland-keyd.socket doxland-keyd-admin.socket doxland-keyd-status.timer > /dev/null
  systemctl start doxland-keyd.socket doxland-keyd-admin.socket doxland-keyd-status.timer
  [[ -f /var/lib/doxland-keyd/keyring.dxk ]] ||
    die "the key service has no keyring: run the initialisation ceremony with $keyd/bin/doxland-keyd (OPERATIONS section 18.1), then this deploy again"
  systemctl -q is-active doxland-keyd.service || systemctl start doxland-keyd.service
  cmp -s "$keyd/bin/doxland-keyd" "$1/bin/doxland-keyd" ||
    warn "this release brings a different doxland-keyd; deploys never switch it because a restart seals the service: deploy.sh keyd-upgrade in a maintenance window (OPERATIONS section 18.2)"
  "$keyd/bin/doxland-keyd" ctl --socket /run/doxland-keyd/admin.sock status --json | grep -q '"state":"unsealed"' ||
    die "the key service is sealed; unseal it ($keyd/bin/doxland-keyd ctl --socket /run/doxland-keyd/admin.sock unseal) and run the deploy again"
}

cmd_keyd_upgrade() {
  require_root
  local target
  target="$(readlink -f "$DOXLAND/current")"
  [[ -x "$target/bin/doxland-keyd" ]] || die "no current release with doxland-keyd"
  if [[ -L "$DOXLAND/keyd" ]] && cmp -s "$DOXLAND/keyd/bin/doxland-keyd" "$target/bin/doxland-keyd"; then
    info "the key service already runs the binary of the current release"
    return 0
  fi
  ln -sfn "$target" "$DOXLAND/keyd.tmp"
  mv -T "$DOXLAND/keyd.tmp" "$DOXLAND/keyd"
  systemctl restart doxland-keyd.service
  info "doxland-keyd restarted from $(basename "$target") and is sealed: unseal it now (OPERATIONS section 18.2)"
}

restart_rest() {
  if systemctl -q is-active doxland-web-fpm.service; then
    systemctl reload doxland-web-fpm.service
  else
    systemctl start doxland-web-fpm.service
  fi
  systemctl enable doxland-web-fpm.service doxland-edge.service doxland-scanner.service doxland-web-queue.service \
    doxland-web-trace-export.service > /dev/null
  systemctl restart doxland-edge.service doxland-scanner.service doxland-web-queue.service doxland-web-trace-export.service
  systemctl enable doxland-cards.service > /dev/null
  systemctl restart doxland-cards.service || warn "doxland-cards did not start; see journalctl -u doxland-cards (pages keep working without preview images)"
  systemctl start doxland-web-scheduler.timer
  restart_payments
  systemctl start doxland.target
}

carry_assets() {
  local dir="$1" src name today count=0
  local dst="$dir/web/public/build/assets" list="$dir/web/public/build/.carried"
  today="$(date -u +%F)"
  : > "$list"
  for src in "$(readlink -f "$DOXLAND/current" 2> /dev/null || true)" "$(cat "$STATE/previous-release" 2> /dev/null || true)"; do
    [[ -n "$src" && "$src" != "$dir" && "$src" == "$RELEASES"/* && -f "$src/web/public/build/integrity.json" ]] || continue
    while IFS= read -r name; do
      for f in "$name" "$name.br"; do
        [[ -f "$src/web/public/build/assets/$f" && ! -L "$src/web/public/build/assets/$f" && ! -e "$dst/$f" ]] || continue
        install -m 0644 -o root -g root "$src/web/public/build/assets/$f" "$dst/$f"
        printf '%s %s %s\n' "$today" "$f" "$(basename "$src")" >> "$list"
        count=$((count + 1))
      done
    done < <(grep -o '"/build/assets/[A-Za-z0-9._-]*"' "$src/web/public/build/integrity.json" | tr -d '"' | sed 's#^/build/assets/##')
  done
  chmod 0644 "$list"
  info "carried $count hashed assets of the previous releases (served for pages loaded before the deploy, removed after 7 days)"
}

postdeploy_checks() {
  local dir="$1"
  python3 -I - "$dir/web/public" << 'EOF'
import http.client
import json
import pathlib
import sys

TYPES = {".png": "image/png", ".svg": "image/svg+xml", ".webmanifest": "application/manifest+json",
         ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".woff2": "font/woff2",
         ".json": "application/json", ".txt": "text/plain"}


def get(port, path, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("GET", path, headers=headers or {})
        r = conn.getresponse()
        return r.status, r.getheader("Content-Type") or "", r.read()
    finally:
        conn.close()


public = pathlib.Path(sys.argv[1])
bad = []
count = 0
for p in sorted(public.rglob("*")):
    rel = "/" + p.relative_to(public).as_posix()
    if not p.is_file() or p.name.startswith(".") or rel == "/index.php" or rel.endswith(".br"):
        continue
    status, ctype, body = get(21081, rel)
    want = TYPES.get(p.suffix)
    if status != 200 or (want and not ctype.startswith(want)) or body != p.read_bytes():
        bad.append(f"{rel} {status} {ctype}")
    count += 1
if bad:
    sys.exit(f"{len(bad)} of {count} public files are not served as released: {bad[:8]}")
for port, path in ((21081, "/up"), (21080, "/api/v1/health"), (21080, "/api/v1/config"), (21080, "/api/v1/languages")):
    status, _, _ = get(port, path)
    if status != 200:
        sys.exit(f"{path} answered {status}")
status, _, raw = get(21080, "/api/v1/openapi.yaml")
doc = json.loads(raw)
reads = {}
for path, item in sorted(doc["paths"].items()):
    op = item.get("get")
    if not path.startswith("/api/v1/") or "{" in path or not op or "anon" not in op.get("x-doxland-auth", []):
        continue
    if any(p.get("required") for p in op.get("parameters", []) if isinstance(p, dict)) or op.get("responses", {}).get("200", {}).get("content", {}).get("text/event-stream"):
        continue
    reads.setdefault(op["tags"][0], path)
failed = [f"{tag} {path} {get(21080, path)[0]}" for tag, path in reads.items() if get(21080, path)[0] != 200]
if failed:
    sys.exit(f"v1 reads failed: {failed[:8]}")
print(f"post-deploy: {count} public files, /up, health, config and {len(reads)} v1 reads (one per tag) answer as released")
EOF
}

switch_current() {
  local dir="$1" previous
  previous="$(readlink -f "$DOXLAND/current" 2> /dev/null || true)"
  [[ -n "$previous" && "$previous" != "$dir" ]] && printf '%s\n' "$previous" > "$STATE/previous-release"
  swap_link "$dir" "$DOXLAND/current"
  restart_rest
}

prune() {
  local keep=() r
  for r in "$DOXLAND/current" "$DOXLAND/core-blue" "$DOXLAND/core-green" "$DOXLAND/keyd"; do
    [[ -L "$r" ]] && keep+=("$(readlink -f "$r")")
  done
  [[ -f "$STATE/previous-release" ]] && keep+=("$(cat "$STATE/previous-release")")
  mapfile -t all < <(find "$RELEASES" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | sort -r)
  local i=0 name path
  for name in "${all[@]}"; do
    path="$RELEASES/$name"
    i=$((i + 1))
    [[ $i -le $KEEP_RELEASES ]] && continue
    [[ " ${keep[*]} " == *" $path "* ]] && continue
    rm -rf -- "$path"
    info "removed old release $name"
  done
}

serves_onion() {
  local dir="$1"
  grep -qa DOXLAND_EDGE_ONION_HOST "$dir/bin/doxland-edge" && grep -qa DOXLAND_CORE_ONION_HOST "$dir/bin/doxland-core" &&
    grep -qs DOXLAND_ONION_HOST "$dir/web/config/doxland.php"
}

withdraw_onion() {
  warn "$(basename "$1") predates the onion service and would serve onion requests as the clearnet origin; the onion vhost is disabled and tor@doxland stopped (OPERATIONS section 28.7 brings it back)"
  a2dissite -q doxland-onion > /dev/null
  apache2ctl -t > /dev/null 2>&1 || die "apache configuration test failed after disabling the onion vhost"
  systemctl reload apache2.service
  systemctl stop tor@doxland.service
}

cmd_install() {
  [[ $# -eq 2 ]] || {
    usage >&2
    exit 2
  }
  require_root
  local archive="$1" sha="$2" dir
  [[ -f "$archive" && ! -L "$archive" ]] || die "release archive missing or a link"
  stage "verifying and unpacking the release"
  prepare_release "$archive" "$sha"
  dir="$RELEASE_DIR"
  if [[ -e "$ONION_SITE" ]] && ! serves_onion "$dir"; then
    die "$(basename "$dir") predates the onion service while the onion vhost is enabled; withdraw the onion first (OPERATIONS section 28.7)"
  fi
  stage "checking the key service"
  keyd_ready "$dir"
  stage "migrating"
  migrate "$dir"
  stage "switching core"
  switch_core "$dir"
  stage "carrying the previous releases' client assets"
  carry_assets "$dir"
  stage "switching edge, web and scanner"
  switch_current "$dir"
  stage "waiting for readiness"
  if ! wait_ok http://127.0.0.1:21080/readyz 30; then
    info "the new release is not ready; rolling back"
    rollback_locked
    die "deploy of $(basename "$dir") rolled back"
  fi
  stage "post-deploy checks"
  if ! postdeploy_checks "$dir"; then
    info "a post-deploy check failed; rolling back"
    rollback_locked
    die "deploy of $(basename "$dir") rolled back"
  fi
  stage "pruning old releases"
  prune
  info "deployed $(basename "$dir")"
}

cmd_rollback() {
  require_root
  rollback_locked
}

rollback_locked() {
  STAGE="rollback"
  local previous active other
  previous="$(cat "$STATE/previous-release" 2> /dev/null || true)"
  [[ -n "$previous" && -d "$previous" ]] || die "no previous release recorded"
  [[ "$previous" == "$RELEASES"/* && "$previous" != *..* && ! -L "$previous" ]] || die "the recorded previous release lies outside $RELEASES"
  active="$(active_color)"
  [[ "$active" != none ]] || die "no active core"
  if [[ -e "$ONION_SITE" ]] && ! serves_onion "$previous"; then
    withdraw_onion "$previous"
  fi
  other="$(other_color "$active")"
  if [[ "$(readlink -f "$DOXLAND/core-$other" 2> /dev/null || true)" == "$previous" ]]; then
    switch_core "$previous"
  else
    info "core $other does not hold the previous release; core stays on $active"
  fi
  local current
  current="$(readlink -f "$DOXLAND/current")"
  swap_link "$previous" "$DOXLAND/current"
  printf '%s\n' "$current" > "$STATE/previous-release"
  restart_rest
  info "rolled back to $(basename "$previous")"
}

refresh_web_caches() {
  local dir="$1" next="$1/web/bootstrap/cache.next" cmd name
  rm -rf -- "$next"
  install -d -m 0750 -o doxland-web -g doxland-web "$next"
  for cmd in config:cache route:cache event:cache; do
    RW_PATHS="$next /var/lib/doxland/web" as_service_user doxland-web /etc/doxland/web.env "$dir/web" \
      -E VIEW_COMPILED_PATH="$dir/web/compiled-views" -E APP_CONFIG_CACHE="$next/config.php" \
      -E APP_ROUTES_CACHE="$next/routes-v7.php" -E APP_EVENTS_CACHE="$next/events.php" \
      "$PHP" -c "$PHP_INI" artisan "$cmd" --no-interaction > /dev/null
  done
  for name in config.php routes-v7.php events.php; do
    [[ -s "$next/$name" && ! -L "$next/$name" ]] || die "artisan wrote no $name"
    chown root:root "$next/$name"
    chmod 0644 "$next/$name"
  done
  for name in config.php routes-v7.php events.php; do
    mv -f "$next/$name" "$dir/web/bootstrap/cache/$name"
  done
  rmdir "$next"
}

cmd_reconfigure() {
  require_root
  local dir active
  dir="$(readlink -f "$DOXLAND/current" 2> /dev/null || true)"
  [[ -n "$dir" && -d "$dir" && "$dir" == "$RELEASES"/* ]] || die "no current release"
  active="$(active_color)"
  [[ "$active" != none ]] || die "no active core"
  stage "restarting core with the current core.env"
  switch_core "$(readlink -f "$DOXLAND/core-$active")"
  stage "rebuilding web's configuration, route and event caches with the current web.env"
  refresh_web_caches "$dir"
  systemctl reload doxland-web-fpm.service
  systemctl restart doxland-web-queue.service doxland-web-trace-export.service
  stage "restarting the edge with the current edge.env"
  systemctl restart doxland-edge.service
  stage "waiting for readiness"
  wait_ok http://127.0.0.1:21080/readyz 30 || die "the edge is not ready after the reconfiguration"
  stage "post-deploy checks"
  postdeploy_checks "$dir" || die "a post-deploy check failed after the reconfiguration"
  info "$(basename "$dir") runs with the current environment files"
}

onion_status() {
  local host="" state age line metrics
  host="$(sed -n 's/^Define DOXLAND_ONION_HOST //p' "$ONION_DOMAIN_CONF" 2> /dev/null || true)"
  if [[ -z "$host" ]]; then
    state="off (no key installed)"
  elif [[ ! -e "$ONION_SITE" ]]; then
    state="off (vhost disabled) $host"
  else
    state="on $host"
  fi
  printf '%-25s %s\n' onion "$state"
  for line in tor@doxland.service tor@probe.service doxland-onion-probe.timer; do
    printf '%-25s %s\n' "${line%.service}" "$(systemctl is-active "$line" 2> /dev/null || true)"
  done
  [[ -s "$ONION_TEXTFILE" ]] || return 0
  metrics="$(< "$ONION_TEXTFILE")"
  age="$(awk -v now="$(date +%s)" '$1 == "doxland_onion_probe_timestamp_seconds" {printf "%d", now - $2}' <<< "$metrics")"
  line="$(awk -v now="$(date +%s)" '
    $1 == "doxland_onion_probe_ok{path=\"local\"}" {l = $2}
    $1 == "doxland_onion_probe_ok{path=\"tor\"}" {t = $2}
    $1 == "doxland_onion_tor_timestamp_seconds" {ta = sprintf(" (%d s ago)", now - $2)}
    index($1, "doxland_onion_descriptor_ok{") == 1 {d = $2}
    END {if (l != "") printf "local %s, tor %s%s, descriptor %s", l, t, ta, d; else printf "no checks (onion off)"}' <<< "$metrics")"
  printf '%-25s %s, %s s ago\n' "onion probe" "$line" "${age:-?}"
}

cmd_split_roles() {
  local direction="$1" forward
  require_root
  [[ "$direction" == split ]] && forward=true || forward=false
  [[ -f "$PROD_SQL/split-roles.sql" ]] || die "$PROD_SQL/split-roles.sql missing"
  if [[ "$forward" == true ]] && roles_split; then
    info "the core and web schemas already belong to their owner roles"
    return 0
  fi
  if [[ "$forward" == false ]] && ! roles_split; then
    info "the core and web schemas already belong to the runtime roles"
    return 0
  fi
  runuser -u postgres -- psql -X -q -v forward="$forward" -f - < "$PROD_SQL/split-roles.sql" || die "the ownership change failed and was rolled back"
  if [[ "$forward" == true ]]; then
    roles_split || die "the schemas do not belong to the owner roles after the change"
    info "core and web now belong to doxland_core_owner and doxland_web_owner; the runtime roles keep DML only; migrations run as the owners"
  else
    info "core and web belong to doxland_core and doxland_web again"
  fi
}

cmd_status() {
  printf 'current      %s\n' "$(readlink -f "$DOXLAND/current" 2> /dev/null || printf 'none')"
  printf 'previous     %s\n' "$(cat "$STATE/previous-release" 2> /dev/null || printf 'none')"
  printf 'core active  %s\n' "$(active_color)"
  local c
  for c in blue green; do
    printf 'core %-6s  %s (%s)\n' "$c" "$(readlink -f "$DOXLAND/core-$c" 2> /dev/null || printf 'none')" "$(systemctl is-active "doxland-core@$c.service" 2> /dev/null || true)"
  done
  printf 'keyd         %s\n' "$(readlink -f "$DOXLAND/keyd" 2> /dev/null || printf 'none')"
  for c in doxland-keyd doxland-edge doxland-web-fpm doxland-scanner doxland-web-queue doxland-web-trace-export doxland-valkey doxland-pay doxland-tgbot doxland-cards; do
    printf '%-25s %s\n' "$c" "$(systemctl is-active "$c.service" 2> /dev/null || true)"
  done
  onion_status
}

main() {
  local cmd="${1:-}"
  [[ $# -gt 0 ]] && shift
  case "$cmd" in
    install) cmd_install "$@" ;;
    rollback) cmd_rollback ;;
    reconfigure) cmd_reconfigure ;;
    status) cmd_status ;;
    keyd-upgrade) cmd_keyd_upgrade ;;
    split-roles) cmd_split_roles split ;;
    unsplit-roles) cmd_split_roles unsplit ;;
    *) usage >&2; exit 2 ;;
  esac
}

main "$@"
