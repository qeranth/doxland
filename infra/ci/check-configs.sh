#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROD="$ROOT/infra/prod"
UNITS="$PROD/systemd"
declare -A MAX_EXPOSURE=(
  [doxland-core@blue.service]=12
  [doxland-edge.service]=12
  [doxland-scanner.service]=12
  [doxland-valkey.service]=12
  [doxland-web-fpm.service]=16
  [doxland-web-queue.service]=14
  [doxland-web-scheduler.service]=14
  [doxland-web-trace-export.service]=14
  [doxland-backup.service]=30
  [doxland-backup-verify.service]=30
  [doxland-cloudflare-ranges.service]=25
  [doxland-assets-prune.service]=12
  [doxland-pay.service]=14
  [doxland-pay-migrate.service]=14
  [doxland-tgbot.service]=14
  [doxland-tgbot-migrate.service]=14
  [doxland-telegram-ranges.service]=25
  [doxland-keyd.service]=10
  [doxland-keyd-status.service]=12
  [doxland-cards.service]=12
  [doxland-media@blue.service]=15
  [doxland-child-safety@blue.service]=15
  [doxland-onion-probe.service]=20
  [doxland-dns-check.service]=10
)

die() { printf 'check-configs: %s\n' "$*" >&2; exit 1; }
info() { printf 'check-configs: %s\n' "$*"; }

check_shell_syntax() {
  local f
  while IFS= read -r f; do
    bash -n "$f" || die "syntax error in $f"
  done < <(find "$ROOT/infra" -name '*.sh' -type f -not -path '*/seed/pastes/*' | sort)
  info "shell syntax ok"
}

check_units() {
  command -v systemd-analyze > /dev/null || die "systemd-analyze missing"
  local root
  root="$(mktemp -d)"
  trap 'rm -rf -- "$root"' RETURN
  mkdir -p "$root/etc/systemd/system" "$root/usr/lib/systemd"
  cp -a /usr/lib/systemd/system "$root/usr/lib/systemd/"
  cp "$UNITS"/* "$root/etc/systemd/system/"
  local p
  while IFS= read -r p; do
    mkdir -p "$root$(dirname "$p")"
    printf '#!/bin/sh\n' > "$root$p"
    chmod 0755 "$root$p"
  done < <(grep -hoE '^Exec[A-Za-z]*=[-@!+]*/[^ ]+' "$UNITS"/* | sed -E 's/^[^=]+=[-@!+]*//' |
    sed -e 's/%i/blue/' -e 'p' -e 's/core-blue/core-green/' | sort -u)
  local units=() u out problems=""
  for u in "$UNITS"/*; do
    u="$(basename "$u")"
    [[ "$u" == *@.service ]] && units+=("${u/@./@blue.}" "${u/@./@green.}") || units+=("$u")
  done
  for u in "${units[@]}"; do
    out="$(systemd-analyze verify --root="$root" --man=no --generators=no "$u" 2>&1 |
      sed -e "s|$root||g" | grep -E 'doxland|/opt/doxland|/etc/doxland|/usr/local/sbin' || true)"
    [[ -n "$out" ]] && problems+="$u: $out"$'\n'
  done
  [[ -z "$problems" ]] || die "unit verification failed:"$'\n'"$problems"
  info "systemd units verify (${#units[@]} units)"
  for u in "${!MAX_EXPOSURE[@]}"; do
    systemd-analyze security --offline=yes --root="$root" --threshold="${MAX_EXPOSURE[$u]}" "$u" > /dev/null 2>&1 ||
      die "$u exposure is above ${MAX_EXPOSURE[$u]}"
  done
  info "systemd exposure within limits"
}

privileged() {
  [[ $EUID -eq 0 ]] && return 0
  sudo -n true 2> /dev/null
}

as_root() {
  if [[ $EUID -eq 0 ]]; then "$@"; else sudo -n "$@"; fi
}

check_nftables() {
  command -v nft > /dev/null || die "nft missing"
  if ! privileged; then
    info "nftables check skipped: needs CAP_NET_ADMIN (CI runs it with sudo)"
    return 0
  fi
  local tmp
  tmp="$(mktemp)"
  trap 'rm -f -- "$tmp"' RETURN
  sed -e 's|^include .*$||' -e 's/meta skuid { [^}]* }/meta skuid { 0 }/' -e 's/meta skuid "[^"]*"/meta skuid 0/' "$PROD/nftables/doxland.nft" > "$tmp"
  cat >> "$tmp" << 'EOF'
add element inet doxland cloudflare_v4 { 173.245.48.0/20 }
add element inet doxland cloudflare_v6 { 2400:cb00::/32 }
add element inet doxland ssh_v4 { 192.0.2.0/24 }
add element inet doxland ssh_v6 { 2001:db8::/32 }
add element inet doxland telegram_v4 { 149.154.160.0/20 }
add element inet doxland telegram_v6 { 2001:67c:4e8::/48 }
add element inet doxland child_safety_v4 { 198.51.100.0/24 }
add element inet doxland child_safety_v6 { 2001:db8:1::/48 }
EOF
  sed -e 's/@UID_TOR_DOXLAND@/990/g' -e 's/@UID_TOR_PROBE@/991/g' -e 's/@UID_DEBIAN_TOR@/992/g' "$PROD/nftables/doxland-tor.nft" >> "$tmp"
  as_root nft -c -f "$tmp" || die "nftables ruleset rejected"
  info "nftables ruleset ok"
}

check_static() {
  grep -q '^bind 127.0.0.1$' "$PROD/valkey/valkey.conf" || die "valkey must bind 127.0.0.1 only"
  grep -q '^protected-mode yes$' "$PROD/valkey/valkey.conf" || die "valkey protected mode off"
  grep -q '^user default off' "$PROD/valkey/users.acl" || die "valkey default user enabled"
  grep -q "^listen_addresses = '127.0.0.1'$" "$PROD/postgres/doxland.conf" || die "postgres must listen on 127.0.0.1 only"
  if grep -E '^(host|hostssl)' "$PROD/postgres/pg_hba.conf" | grep -vE '127\.0\.0\.1/32|reject$' | grep -q .; then
    die "pg_hba allows non-loopback hosts"
  fi
  if grep -E '^(host|local)' "$PROD/postgres/pg_hba.conf" | grep -qE '\b(trust|password|md5)\b'; then
    die "pg_hba uses a weak method"
  fi
  local u
  for u in doxland-core@.service doxland-edge.service doxland-scanner.service doxland-valkey.service doxland-pay.service \
    doxland-pay-migrate.service doxland-tgbot.service doxland-tgbot-migrate.service doxland-keyd.service \
    doxland-keyd-status.service doxland-cards.service; do
    grep -q '^MemoryDenyWriteExecute=yes$' "$UNITS/$u" || die "$u lacks MemoryDenyWriteExecute"
  done
  for u in doxland-web-fpm.service doxland-web-queue.service doxland-web-scheduler.service doxland-web-trace-export.service; do
    grep -q '^MemoryDenyWriteExecute=no$' "$UNITS/$u" || die "$u must not deny W^X (PCRE JIT)"
  done
  for u in "$UNITS"/*.service; do
    grep -q '^NoNewPrivileges=yes$' "$u" || die "$(basename "$u") lacks NoNewPrivileges"
    if [[ "$(basename "$u")" == doxland-keyd.service ]]; then
      grep -qx 'SystemCallFilter=@system-service memfd_secret' "$u" || die "doxland-keyd.service lacks its system call filter"
    elif [[ "$(basename "$u")" == doxland-media@.service ]]; then
      grep -qx 'SystemCallFilter=@default @basic-io @io-event @signal @sandbox @file-system prctl setrlimit madvise mremap tgkill' "$u" ||
        die "doxland-media@.service lacks its system call allow-list"
    else
      grep -q '^SystemCallFilter=@system-service$' "$u" || die "$(basename "$u") lacks a system call filter"
    fi
  done
  check_keyd
  check_media
  check_log_privacy
  grep -q 'SSLVerifyClient require' "$PROD/apache/doxland-public.conf" || die "origin pull authentication missing"
  grep -qx '    RequestHeader unset X-Request-Id early' "$PROD/apache/doxland-public.conf" ||
    die "Apache must drop client X-Request-Id before the edge trusts it"
  grep -qxF '    <LocationMatch "(?i)/index\.php">' "$PROD/apache/doxland-public.conf" ||
    die "Apache must refuse front-controller paths"
  grep -qx '    AddType application/wasm .wasm' "$PROD/apache/doxland-web-internal.conf" ||
    die "Apache must serve the client WebAssembly as application/wasm"
  local h
  for h in Traceparent Tracestate; do
    grep -qx "    RequestHeader unset $h early" "$PROD/apache/doxland-public.conf" ||
      die "Apache must drop client $h before the edge trusts it"
  done
  cmp -s "$ROOT/infra/dev/valkey/users.acl" "$PROD/valkey/users.acl" || die "the QA and production Valkey ACLs differ"
  local core_acl
  core_acl="$(grep '^user core ' "$PROD/valkey/users.acl")"
  [[ "$core_acl" == *"~doxland:core:* "* && "$core_acl" == *"(~doxland:events +xadd +xread)"* && "$core_acl" != *"~*"* ]] ||
    die "the core Valkey user must be limited to doxland:core:* and XADD/XREAD on doxland:events"
  local set_perm f
  for set_perm in +sadd +scard +sismember; do
    [[ " $core_acl " == *" $set_perm "* ]] || die "the core Valkey user needs $set_perm for the trending sets"
  done
  [[ "$core_acl" != *"+@set"* && "$core_acl" != *"+smembers"* && "$core_acl" != *"+sscan"* ]] ||
    die "the core Valkey user may only add, count and test set members"
  for f in "$PROD/valkey/valkey.conf" "$ROOT/infra/dev/valkey/valkey.conf"; do
    grep -qx 'set-max-intset-entries 512' "$f" || die "$f must pin set-max-intset-entries 512 for the trending sets"
    grep -qx 'maxmemory-policy noeviction' "$f" || die "$f must refuse writes instead of evicting keys"
  done
  for kv in 'appendonly yes' 'appendfsync everysec' 'no-appendfsync-on-rewrite yes' 'aof-rewrite-incremental-fsync yes' \
    'rdb-save-incremental-fsync yes' 'save 3600 1' 'latency-monitor-threshold 50'; do
    grep -qxF "$kv" "$PROD/valkey/valkey.conf" || die "valkey.conf must set $kv (OPERATIONS 27.3: no fsync stall on the request path)"
  done
  for kv in "shared_preload_libraries = 'pg_stat_statements'" 'compute_query_id = on' 'pg_stat_statements.track = top' \
    'pg_stat_statements.max = 5000' 'pg_stat_statements.track_utility = off' "log_statement = 'none'"; do
    grep -qxF "$kv" "$PROD/postgres/doxland.conf" || die "postgres/doxland.conf must set $kv"
  done
  grep -q -- '--collector.stat_statements' "$PROD/provision.sh" || die "the PostgreSQL exporter must export pg_stat_statements"
  if grep -q 'stat_statements.include_query' "$PROD/provision.sh"; then
    die "the PostgreSQL exporter must not export statement texts"
  fi
  grep -qF 'GRANT USAGE ON SCHEMA stats TO doxland_monitor;' "$PROD/postgres/roles.sql" || die "doxland_monitor must reach pg_stat_statements in schema stats"
  grep -q '^user monitor on #@MONITOR_HASH@ resetkeys resetchannels ~doxland:events -@all ' "$PROD/valkey/users.acl" ||
    die "the monitor Valkey user must start from -@all on doxland:events"
  local -a monitor_acl
  local perm
  read -ra monitor_acl <<< "$(grep '^user monitor ' "$PROD/valkey/users.acl")"
  for perm in "${monitor_acl[@]}"; do
    case "$perm" in
      user | monitor | on | '#@MONITOR_HASH@' | resetkeys | resetchannels | '~doxland:events' | -@all) ;;
      +auth | +hello | +ping | +select | +info | +dbsize | '+slowlog|len' | '+latency|latest' | '+latency|histogram') ;;
      '+client|setinfo' | '+client|setname' | +type | +xlen | '+xinfo|stream' | '+xinfo|groups' | '+xinfo|consumers') ;;
      *) die "the monitor Valkey user may only read statistics, not $perm" ;;
    esac
  done
  grep -qF '"REDIS_EXPORTER_CONFIG_COMMAND=-"' "$PROD/provision.sh" ||
    die "the Valkey exporter must not call CONFIG, which the monitor user may not run"
  local ini="$PROD/php/doxland-web.ini" key want kv
  for kv in opcache.enable=1 opcache.enable_cli=0 opcache.validate_timestamps=0 opcache.jit=disable opcache.restrict_api=/nonexistent allow_url_fopen=Off allow_url_include=Off expose_php=Off display_errors=Off session.use_strict_mode=1 cgi.fix_pathinfo=0; do
    key="${kv%%=*}"
    want="${kv#*=}"
    grep -qxF "$key = $want" "$ini" || die "doxland-web.ini must set $key = $want"
  done
  grep -qxF 'opcache.enable_cli = 0' "$PROD/php/doxland-web-cli.ini" || die "the CLI ini must keep opcache off"
  for kv in 'php_admin_flag[opcache.validate_timestamps] = off' 'php_admin_flag[allow_url_fopen] = off' 'clear_env = no' 'security.limit_extensions = .php'; do
    grep -qxF "$kv" "$PROD/php/doxland-web-fpm.conf" || die "doxland-web-fpm.conf must contain: $kv"
  done
  grep -q '^php_admin_value\[disable_functions\] = .*proc_open' "$PROD/php/doxland-web-fpm.conf" || die "FPM must disable process execution functions"
  grep -qE '^host +doxland +doxland_monitor +127\.0\.0\.1/32 +scram-sha-256$' "$PROD/postgres/pg_hba.conf" || die "pg_hba must admit doxland_monitor only over loopback with scram"
  grep -q 'IN ROLE pg_monitor' "$PROD/postgres/roles.sql" || die "doxland_monitor must only hold pg_monitor"
  if grep -E '^\s*(CustomLog|LogFormat)' "$PROD"/apache/*.conf | grep -E '%(h|a|r|U|q)\b' | grep -q .; then
    die "an Apache log format records client addresses or request lines"
  fi
  if grep -nE '^\s*set -a|^\s*export\s+[A-Z_]*(PASSWORD|KEY|PEPPER|SECRET)' "$PROD/provision.sh" | grep -q .; then
    die "provision.sh must not export secrets to child processes"
  fi
  local restore="$PROD/backup/doxland-restore-test.sh"
  if ! grep -q -- '--no-owner' "$restore" || ! grep -q -- '-U restorer -d doxland "\$WORK/database.dump"' "$restore"; then
    die "the restore test must restore untrusted backups without superuser rights"
  fi
  if grep -nE '(pg_restore|"\$PG_BIN/psql").*-U restore( |$)' "$restore" | grep -v -- '-d postgres' | grep -q .; then
    die "the restore test touches restored data as the superuser"
  fi
  if grep -E '"\$UV" sync' "$PROD/deploy.sh" | grep -vE -- '--frozen .*--no-build' | grep -q .; then
    die "deploy.sh must install the scanner from locked wheels only"
  fi
  local egress
  egress="$(grep -E '^\s*meta skuid \{.*\} counter reject$' "$PROD/nftables/doxland.nft" || true)"
  for u in doxland-core doxland-edge doxland-scanner doxland-web doxland-valkey postgres doxland-pay doxland-tgbot doxland-keyd doxland-cards; do
    [[ "$egress" == *"\"$u\""* ]] || die "nftables lets $u open outbound connections"
  done
  grep -qxF '		meta skuid "www-data" ct state new counter reject' "$PROD/nftables/doxland.nft" || die "nftables lets Apache open outbound connections"
  grep -qx 'kernel.io_uring_disabled = 2' "$PROD/sysctl/99-doxland.conf" || die "sysctl must disable io_uring"
  grep -qx 'LogLevel warn authz_core:crit' "$PROD/apache/doxland-hardening.conf" || die "Apache must not log the paths of refused requests"
  for kv in 'PasswordAuthentication no' 'KbdInteractiveAuthentication no' 'AuthenticationMethods publickey' 'AllowTcpForwarding local' \
    'PermitOpen 127.0.0.1:9090' 'PermitListen none' 'AllowStreamLocalForwarding no' 'DebianBanner no'; do
    grep -qxF "$kv" "$PROD/ssh/00-doxland.conf" || die "the SSH drop-in must set $kv"
  done
  check_payment_egress
  check_payment_units
  check_env_templates
  info "static configuration rules ok"
}

check_keyd() {
  local u="$UNITS/doxland-keyd.service" line
  for line in PrivateNetwork=yes IPAddressDeny=any RestrictAddressFamilies=AF_UNIX LimitCORE=0 MemorySwapMax=0 \
    LockPersonality=yes CapabilityBoundingSet= User=doxland-keyd StateDirectoryMode=0700 UMask=0077 \
    'Sockets=doxland-keyd.socket doxland-keyd-admin.socket' \
    'SystemCallFilter=~@privileged @mount @debug @cpu-emulation @obsolete @raw-io @reboot @swap @clock @module'; do
    grep -qxF "$line" "$u" || die "doxland-keyd.service must set $line"
  done
  grep -q '^PrivateUsers=' "$u" && die "doxland-keyd.service must not use PrivateUsers; peer credentials need host ids"
  grep -q '^EnvironmentFile=' "$u" && die "doxland-keyd.service must read no environment file"
  if ! grep -qx 'SocketMode=0660' "$UNITS/doxland-keyd.socket" || ! grep -qx 'SocketGroup=doxland-keyd-clients' "$UNITS/doxland-keyd.socket"; then
    die "the service socket of keyd must be 0660 for doxland-keyd-clients only"
  fi
  if ! grep -qx 'SocketMode=0600' "$UNITS/doxland-keyd-admin.socket" || ! grep -qx 'SocketUser=root' "$UNITS/doxland-keyd-admin.socket"; then
    die "the admin socket of keyd must be 0600 for root only"
  fi
  local f
  for f in doxland-core@.service doxland-web-fpm.service doxland-web-queue.service doxland-web-scheduler.service \
    doxland-tgbot.service doxland-tgbot-migrate.service; do
    grep -qE '^SupplementaryGroups=(.* )?doxland-keyd-clients( |$)' "$UNITS/$f" || die "$f cannot reach the key service"
  done
  for f in doxland-edge.service doxland-scanner.service doxland-valkey.service doxland-cards.service doxland-media@.service \
    doxland-child-safety@.service; do
    grep -q 'doxland-keyd-clients' "$UNITS/$f" && die "$f must not reach the key service"
  done
  local toml="$PROD/keyd/keyd.toml"
  grep -qx 'env = "production"' "$toml" || die "keyd.toml must run in production mode"
  grep -qx 'memory_lock = "required"' "$toml" || die "keyd.toml must require locked memory"
  grep -qiE 'qa|best_effort' "$toml" && die "keyd.toml carries QA settings"
  if find "$ROOT" -path "$ROOT/.git" -prune -o \( -name '*.dxk' -o -iname '*unseal*.txt' \) -print | grep -q .; then
    die "a keyring or an unseal file is in the repository"
  fi
  return 0
}

check_media() {
  local u="$UNITS/doxland-media@.service" s="$UNITS/doxland-media.socket" line f
  for line in PrivateNetwork=yes IPAddressDeny=any RestrictAddressFamilies=AF_UNIX ProtectSystem=strict ProtectHome=yes \
    PrivateTmp=yes PrivateDevices=yes NoNewPrivileges=yes CapabilityBoundingSet= MemoryDenyWriteExecute=yes LockPersonality=yes \
    ProtectProc=invisible ProcSubset=pid ProtectClock=yes RestrictNamespaces=yes RestrictRealtime=yes SystemCallArchitectures=native \
    User=doxland-media MemoryMax=768M RuntimeMaxSec=20 LimitCORE=0 LimitFSIZE=0 StandardInput=socket StandardOutput=socket; do
    grep -qxF "$line" "$u" || die "doxland-media@.service must set $line"
  done
  grep -qE '^(ReadWritePaths|StateDirectory|RuntimeDirectory|EnvironmentFile|SupplementaryGroups)=' "$u" &&
    die "doxland-media@.service must write nowhere, read no environment file and join no group"
  for line in Accept=yes MaxConnections=2 SocketMode=0660 SocketUser=doxland-media SocketGroup=doxland-media-clients; do
    grep -qxF "$line" "$s" || die "doxland-media.socket must set $line"
  done
  u="$UNITS/doxland-child-safety@.service"
  s="$UNITS/doxland-child-safety.socket"
  for line in User=doxland-child-safety RuntimeMaxSec=30 StandardInput=socket StandardOutput=socket NoNewPrivileges=yes \
    CapabilityBoundingSet= MemoryDenyWriteExecute=yes ProtectSystem=strict LimitCORE=0; do
    grep -qxF "$line" "$u" || die "doxland-child-safety@.service must set $line"
  done
  for line in Accept=yes MaxConnections=2 SocketMode=0660 SocketGroup=doxland-child-safety-clients; do
    grep -qxF "$line" "$s" || die "doxland-child-safety.socket must set $line"
  done
  grep -q 'keyd' "$u" && die "the child-safety adapter must not reach the key service"
  for f in "$UNITS"/*.service; do
    case "$(basename "$f")" in
      doxland-core@.service) grep -qE '^SupplementaryGroups=(.* )?doxland-media-clients( |$)' "$f" || die "core cannot reach the media worker" ;;
      *) grep -q 'doxland-media-clients' "$f" && die "$(basename "$f") must not reach the media worker" ;;
    esac
    case "$(basename "$f")" in
      doxland-scanner.service) grep -qE '^SupplementaryGroups=(.* )?doxland-child-safety-clients( |$)' "$f" || die "the scanner cannot reach the child-safety adapter" ;;
      *) grep -q 'doxland-child-safety-clients' "$f" && die "$(basename "$f") must not reach the child-safety adapter" ;;
    esac
  done
  grep -qE '^SupplementaryGroups=(.* )?doxland-keyd-clients( |$)' "$UNITS/doxland-pay.service" || die "pay cannot reach the key service"
  grep -qx 'DOXLAND_KEYD_SOCKET=/run/doxland-keyd/keyd.sock' "$PROD/env/pay.env.example" || die "pay.env must name the key service socket"
  grep -qx '  ensure_env_line /etc/doxland/core.env DOXLAND_PUBLIC_PHOTOS off' "$PROD/provision.sh" || die "public photos must start switched off"
  grep -qx '  ensure_env_line /etc/doxland/scanner.env DOXLAND_CHILD_SAFETY_ADAPTER unix:/run/doxland-child-safety/adapter.sock' "$PROD/provision.sh" ||
    die "the scanner must name the child-safety adapter socket"
  grep -rqs 'childsafety_fake\|CHILD_SAFETY_FAKE' "$PROD" && die "production configuration names the QA child-safety fake"
  return 0
}

check_log_privacy() {
  grep -qx 'Storage=volatile' "$PROD/journald/doxland.conf" || die "journald must keep logs in memory only"
  grep -qx 'ForwardToSyslog=no' "$PROD/journald/doxland.conf" || die "journald must not forward to syslog"
  if grep -hE '^\s*CustomLog' "$PROD"/apache/*.conf | grep -q .; then
    die "Apache must write no access log"
  fi
  if grep -hE '^\s*ErrorLogFormat' "$PROD"/apache/*.conf | grep -E '%\{c\}a|%a' | grep -q .; then
    die "the Apache error log format records client addresses"
  fi
  local conf kv
  for conf in "$PROD/postgres/doxland.conf" "$ROOT/infra/dev/postgres/doxland.conf"; do
    for kv in "log_statement = 'none'" 'log_min_duration_statement = -1' 'log_parameter_max_length = 0' \
      'log_parameter_max_length_on_error = 0' "log_connections = ''" 'log_disconnections = off' \
      "log_min_error_statement = 'panic'" "log_error_verbosity = 'terse'"; do
      grep -qxF "$kv" "$conf" || die "$(basename "$(dirname "$(dirname "$conf")")")/postgres/doxland.conf must set $kv"
    done
  done
  grep -qx 'kernel.yama.ptrace_scope = 3' "$PROD/sysctl/99-doxland.conf" || die "sysctl must forbid ptrace"
  grep -qx 'kernel.core_pattern = |/bin/false' "$PROD/sysctl/99-doxland.conf" || die "sysctl must discard core dumps"
  grep -qx 'process.dumpable = no' "$PROD/php/doxland-web-fpm.conf" || die "PHP-FPM workers must not be dumpable"
  if grep -q 'IP_PEPPER=' "$PROD/provision.sh"; then
    die "addresses are tagged with keyd's daily keys and the edge's in-memory pepper; provision.sh must not write an IP pepper"
  fi
  for f in edge core web secrets; do
    grep -qx "  drop_env_line /etc/doxland/$f.env IP_PEPPER" "$PROD/provision.sh" || die "provision.sh must remove an old IP pepper from $f.env"
  done
  return 0
}

require_lines() {
  local file="$1" line
  shift
  for line in "$@"; do
    grep -qxF -- "$line" "$file" || die "$(basename "$file") must contain: $line"
  done
}

check_onion_vhost() {
  local vhost="$PROD/apache/doxland-onion.conf" h
  [[ "$(grep -c '^<VirtualHost 127\.0\.0\.1:21082>$' "$vhost")" == 2 ]] || die "the onion vhost file must hold exactly two virtual hosts on 127.0.0.1:21082"
  [[ "$(grep -c '^    RemoteIPProxyProtocol On$' "$vhost")" == 2 ]] || die "both onion virtual hosts must require the PROXY protocol"
  [[ "$(grep -m1 '^    ServerName ' "$vhost")" == '    ServerName onion-default.invalid' ]] || die "the denying onion virtual host must come first"
  awk '/^<VirtualHost/ {n++} n == 1 && /Require all denied/ {found = 1} END {exit !found}' "$vhost" || die "the first onion virtual host must deny everything"
  if [[ "$(grep -c '^Listen ' "$vhost")" != 1 ]] || ! grep -qx 'Listen 127.0.0.1:21082' "$vhost"; then
    die "the onion vhost must listen on 127.0.0.1:21082 only"
  fi
  require_lines "$vhost" '    ServerName ${DOXLAND_ONION_HOST}' '    ProxyRequests Off' '    ProxyPreserveHost On' '    ProxyAddHeaders On' \
    '    RequestHeader set Host "${DOXLAND_ONION_HOST}" early' '    RequestHeader set X-Forwarded-Proto "http"' \
    '    ProxyPass "/" "http://127.0.0.1:21080/" nocanon connectiontimeout=2 timeout=65 keepalive=On retry=0' \
    '    <Location "/readyz">' '    <LocationMatch "^/(up|_internal)(/|$)">' '    <LocationMatch "(?i)/index\.php">'
  for h in Proxy X-Request-Id Traceparent Tracestate Forwarded X-Forwarded-For X-Forwarded-Host X-Forwarded-Port X-Forwarded-Proto \
    X-Forwarded-Server X-Real-IP CF-Connecting-IP True-Client-IP; do
    require_lines "$vhost" "    RequestHeader unset $h early"
  done
  for h in X-Powered-By Strict-Transport-Security Onion-Location; do
    require_lines "$vhost" "    Header unset $h" "    Header always unset $h"
  done
  grep -qE '^\s*(SSLEngine|Redirect|RedirectMatch|CustomLog|Alias)' "$vhost" && die "the onion vhost must not use TLS, redirects, access logs or aliases"
  grep -rqsE '^\s*RemoteIPHeader' "$PROD/apache" && die "no Apache file may trust a client address header (RemoteIPHeader)"
  grep -qx 'enable remoteip' "$PROD/apache/modules.list" || die "modules.list must enable remoteip"
  require_lines "$PROD/apache/doxland-hardening.conf" '<IfModule mpm_event_module>' '    ServerLimit 16' '    ThreadsPerChild 25' '    MaxRequestWorkers 400'
  return 0
}

check_onion_tor() {
  local torrc="$PROD/tor/doxland.torrc" probe="$PROD/tor/probe.torrc" f
  require_lines "$torrc" 'SocksPort 0' 'ControlSocket 0' 'CookieAuthentication 0' 'Sandbox 1' 'NoExec 1' 'KeepBindCapabilities 0' \
    'HiddenServiceDir /var/lib/tor-instances/doxland/onion' 'HiddenServicePort 80 127.0.0.1:21082' 'HiddenServiceExportCircuitID haproxy' \
    'HiddenServiceMaxStreams 16' 'HiddenServiceMaxStreamsCloseCircuit 1' 'HiddenServiceEnableIntroDoSDefense 1' \
    'HiddenServicePoWDefensesEnabled 1' 'CompiledProofOfWorkHash 0' 'HiddenServiceSingleHopMode 0' 'HiddenServiceNonAnonymousMode 0' \
    'MetricsPort 127.0.0.1:21084' 'MetricsPortPolicy accept 127.0.0.1'
  [[ "$(grep -c '^HiddenServicePort ' "$torrc")" == 1 && "$(grep -c '^SocksPort ' "$torrc")" == 1 ]] || die "the onion torrc must map one port and open no SOCKS listener"
  require_lines "$probe" 'SocksPort unix:/run/tor-instances/probe/socks GroupWritable RelaxDirModeCheck ExtendedErrors' 'ClientOnly 1' 'Sandbox 1' \
    'NoExec 1' 'KeepBindCapabilities 0' 'CompiledProofOfWorkHash 0'
  grep -qiE 'WorldWritable|^HiddenService' "$probe" && die "the probe torrc must not open a world-writable socket or a service"
  for f in "$PROD/tor/tor@doxland.conf" "$PROD/tor/tor@probe.conf"; do
    require_lines "$f" 'After=nftables.service' 'ConditionPathExists=/etc/nftables.d/doxland-tor.nft' 'TimeoutStopSec=15' 'ProtectSystem=strict' 'ReadWritePaths=' \
      'CapabilityBoundingSet=' 'CapabilityBoundingSet=CAP_SETUID CAP_SETGID CAP_DAC_READ_SEARCH' 'MemoryDenyWriteExecute=yes' \
      'SystemCallFilter=@system-service' 'RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK' 'IPAddressAllow=localhost'
  done
  require_lines "$PROD/tor/tor@doxland.conf" 'ConditionPathExists=/var/lib/tor-instances/doxland/onion/hs_ed25519_secret_key' \
    'ConditionPathExists=/etc/apache2/sites-enabled/doxland-onion.conf'
  require_lines "$PROD/tor/tmpfiles.conf" 'd /run/tor-instances 0755 root root -'
  require_lines "$PROD/apt/doxland-tor.pref" 'Package: tor' 'Pin: release o=TorProject' 'Pin-Priority: 990' 'Package: *' 'Pin-Priority: 1'
  grep -qF '"origin=TorProject,codename=${distro_codename},site=deb.torproject.org";' "$PROD/apt/52doxland-tor" ||
    die "unattended upgrades must allow exactly the Tor Project's origin"
  grep -qx 'TOR_FINGERPRINT=A3C4F0F979CAA22CDBA8F512EE8CBC9E886DDD89' "$PROD/provision.sh" || die "provision.sh must pin the Tor archive key's primary fingerprint"
  grep -q "deb \[signed-by=%s\] https://deb.torproject.org/torproject.org noble main" "$PROD/provision.sh" || die "the Tor source must name its own keyring"
  return 0
}

check_onion_firewall() {
  local nft="$PROD/nftables/doxland-tor.nft"
  require_lines "$nft" 'add rule inet doxland tor_out ct state established,related accept' \
    'add rule inet doxland tor_out meta skuid @UID_TOR_DOXLAND@ oif "lo" ip daddr 127.0.0.1 tcp dport 21082 ct state new add @onion_conns { ip daddr ct count over 128 } counter name "onion_cap_rejects" reject with tcp reset' \
    'add rule inet doxland tor_out oif "lo" counter name "tor_egress_rejects" reject' \
    'add rule inet doxland tor_out ip daddr @nonpublic_v4 counter name "tor_egress_rejects" reject' \
    'add rule inet doxland tor_out ip6 daddr @nonpublic_v6 counter name "tor_egress_rejects" reject' \
    'add rule inet doxland tor_out meta l4proto tcp accept' 'add rule inet doxland tor_out counter name "tor_egress_rejects" reject' \
    'insert rule inet doxland output oif "lo" tcp dport 21082 meta skuid != { 0, @UID_TOR_DOXLAND@ } counter reject with tcp reset' \
    'insert rule inet doxland output meta skuid { @UID_TOR_DOXLAND@, @UID_TOR_PROBE@ } jump tor_out' \
    'insert rule inet doxland output meta skuid @UID_DEBIAN_TOR@ counter reject'
  [[ "$(grep -c 'tor_out .* accept$' "$nft")" == 3 ]] || die "the Tor chain may accept only replies, the onion vhost and TCP"
  grep -q 'udp' "$nft" && die "Tor must not reach anything over UDP"
  return 0
}

check_onion() {
  check_onion_vhost
  check_onion_tor
  check_onion_firewall
  local resolved="$PROD/resolved/doxland.conf" server f servers=()
  require_lines "$resolved" '[Resolve]' 'FallbackDNS=' 'Domains=~.' 'DNSOverTLS=yes' 'LLMNR=no' 'MulticastDNS=no'
  read -r -a servers <<< "$(sed -n 's/^DNS=//p' "$resolved")"
  [[ ${#servers[@]} -ge 4 ]] || die "the resolver drop-in must name at least four DNS over TLS servers"
  for server in "${servers[@]}"; do
    [[ "$server" =~ ^[0-9a-f.:]+#(dns\.quad9\.net|cloudflare-dns\.com)$ ]] || die "every resolver must pin its TLS name: $server"
  done
  if find "$ROOT" -path "$ROOT/.git" -prune -o \( -name 'hs_ed25519_secret_key*' -o -name '*.onion' \) -print | grep -q .; then
    die "an onion key file or key directory is in the repository"
  fi
  if ! find "$ROOT" -path "$ROOT/.git" -prune -o -type f -size 96c -print0 |
    xargs -0 -r python3 -I -c 'import sys; sys.exit(any(open(p, "rb").read(32) == b"== ed25519v1-secret: type0 ==\0\0\0" for p in sys.argv[1:]))'; then
    die "a file in the repository holds a Tor onion secret key under another name"
  fi
  for f in "$PROD"/scripts/*.py; do
    python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1], encoding="utf-8").read(), feature_version=(3, 12))' "$f" ||
      die "$(basename "$f") must run on Ubuntu 24.04's Python 3.12"
  done
  info "onion vhost, Tor, firewall and resolver rules ok"
}

check_payment_egress() {
  local nft="$PROD/nftables/doxland.nft" accepts
  accepts="$(grep -E '^\s*meta skuid "doxland-(pay|tgbot)".* accept$' "$nft" || true)"
  [[ "$(grep -c . <<< "$accepts")" == 3 ]] || die "pay and tgbot need exactly three outbound accept rules"
  grep -qE '^\s*meta skuid "doxland-pay" tcp dport 443 accept$' "$nft" || die "pay may reach TCP 443 only"
  grep -qE '^\s*meta skuid "doxland-tgbot" ip daddr @telegram_v4 tcp dport 443 accept$' "$nft" || die "tgbot may reach IPv4 Telegram ranges on TCP 443 only"
  grep -qE '^\s*meta skuid "doxland-tgbot" ip6 daddr @telegram_v6 tcp dport 443 accept$' "$nft" || die "tgbot may reach IPv6 Telegram ranges on TCP 443 only"
  local before
  before="$(sed -n '/chain output/,/}/p' "$nft" | grep -nE '"doxland-pay" ip6? daddr @nonpublic_v[46] counter reject|"doxland-pay" tcp dport 443 accept' | cut -d: -f1 | tr '\n' ' ')"
  read -r -a order <<< "$before"
  [[ ${#order[@]} -eq 3 && ${order[0]} -lt ${order[2]} && ${order[1]} -lt ${order[2]} ]] ||
    die "pay's refusal of private and reserved addresses must come before its TCP 443 accept"
}

check_payment_units() {
  local u
  for u in doxland-pay.service doxland-tgbot.service; do
    grep -qx 'IPAddressAllow=localhost' "$UNITS/$u" || die "$u must allow loopback"
    grep -qE '^IPAddressDeny=link-local multicast .*10\.0\.0\.0/8 .*172\.16\.0\.0/12 .*192\.168\.0\.0/16 .*fc00::/7$' "$UNITS/$u" ||
      die "$u must deny link-local, multicast and private ranges"
    grep -qx 'Restart=always' "$UNITS/$u" || die "$u must restart always"
    grep -q '^ReadWritePaths=' "$UNITS/$u" && die "$u must have no write paths"
  done
  for u in doxland-pay-migrate.service doxland-tgbot-migrate.service; do
    grep -qx 'IPAddressDeny=any' "$UNITS/$u" || die "$u must reach PostgreSQL over loopback only"
    grep -qx 'Type=oneshot' "$UNITS/$u" || die "$u must be a oneshot"
  done
  grep -qx 'Requires=doxland-pay-migrate.service' "$UNITS/doxland-pay.service" || die "pay must start after its migrations"
  grep -qx 'Requires=doxland-tgbot-migrate.service' "$UNITS/doxland-tgbot.service" || die "tgbot must start after its migrations"
  grep -qx 'EnvironmentFile=/etc/doxland/pay-migrate.env' "$UNITS/doxland-pay-migrate.service" || die "only the pay migration reads pay-migrate.env"
  grep -qx 'EnvironmentFile=/etc/doxland/tgbot-migrate.env' "$UNITS/doxland-tgbot-migrate.service" || die "only the tgbot migration reads tgbot-migrate.env"
  if grep -l 'migrate.env' "$UNITS"/*.service | grep -vqE 'doxland-(pay|tgbot)-migrate\.service$'; then
    die "a service other than the migrations reads an owner database URL"
  fi
}

check_env_templates() {
  local f name
  for f in "$PROD"/env/*.env.example; do
    name="$(basename "$f")"
    grep -vqE '^([A-Z][A-Z0-9_]{0,63}=.*)?$' "$f" && die "$name has a line that is not NAME=VALUE"
    grep -qE '^DOXLAND_ENV=production$' "$f" || die "$name must set DOXLAND_ENV=production"
    if grep -E '^[A-Z0-9_]*(TOKEN|SECRET|KEY|KEYS|PEPPER|PASSWORD)=' "$f" | grep -vE '=$|=.*@[A-Z0-9_]+@|_KEY_ID=' | grep -q .; then
      die "$name holds a secret value; templates name placeholders only"
    fi
  done
  grep -qx 'DOXLAND_PAY_CRYPTO_ENABLED=false' "$PROD/env/pay.env.example" || die "crypto must start switched off"
  grep -qx 'DOXLAND_PAY_STARS_ENABLED=false' "$PROD/env/pay.env.example" || die "Stars must start switched off in pay"
  grep -qx 'DOXLAND_TG_STARS_ENABLED=false' "$PROD/env/tgbot.env.example" || die "Stars must start switched off in tgbot"
  grep -qx 'DOXLAND_TG_ANNOUNCE_ENABLED=false' "$PROD/env/tgbot.env.example" || die "announcements must start switched off"
  grep -qx 'DOXLAND_TG_BOT_TOKEN=' "$PROD/env/tgbot.env.example" || die "the bot token is written by the operator, never by a script"
  grep -q 'MIGRATE_DATABASE_URL' "$PROD/env/pay.env.example" "$PROD/env/tgbot.env.example" && die "runtime env templates must not carry owner database URLs"
  return 0
}

check_shell_syntax
check_static
check_onion
check_units
check_nftables
"$ROOT/infra/ci/check-observability.sh"
