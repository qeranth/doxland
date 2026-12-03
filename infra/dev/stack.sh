#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C.UTF-8

QA="${DOXLAND_QA:-$HOME/.local/share/doxland-qa}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DEV="$ROOT/infra/dev"
PG_BIN=/usr/lib/postgresql/18/bin
PSQL=/usr/bin/psql
PG_PORT=21432
VK_PORT=21379
DEV_PARTS=(postgres valkey keyd media payfakes tgfake childsafety core web worker scheduler scanner pay tgbot cards edge)
PROD_PARTS=(web-prod edge-prod front)
PARTS=("${DEV_PARTS[@]}" "${PROD_PARTS[@]}")
BUILDS=(core keyd media web client scanner edge pay tgbot cards)
CARGO="${CARGO:-$HOME/.cargo/bin/cargo}"
RUSTUP="${RUSTUP:-$HOME/.cargo/bin/rustup}"
WASM_BINDGEN="${WASM_BINDGEN:-$HOME/.cargo/bin/wasm-bindgen}"
WASM_TARGET=wasm32-unknown-unknown
WASM_BINDGEN_VERSION=0.2.130
WASM_RUST_MINOR=1.97
PUBLIC_HOSTS=(127.0.0.1:21080 localhost:21080)
PUBLIC_HOST_DEFAULT=127.0.0.1:21080
QA_ONION_HOST=qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion
GO="${GO:-/usr/bin/go}"
UV="${UV:-$HOME/.local/bin/uv}"
NPM="${NPM:-/usr/bin/npm}"
PHP="$QA/bin/php"
COMPOSER="$QA/bin/composer"
SAFE_PATH="$HOME/.cargo/bin:$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin"
CORE_PROFILE="${DOXLAND_CORE_PROFILE:-release}"
CORE_BIN="$ROOT/core/target/$CORE_PROFILE/doxland-core"
KEYD_BIN="$ROOT/core/target/$CORE_PROFILE/doxland-keyd"
MEDIA_BIN="$ROOT/core/target/$CORE_PROFILE/doxland-media-worker"
MEDIA_SOCKET="$QA/run/media.sock"
CHILD_SAFETY_HASHES="$QA/etc/child-safety-hashes.txt"
KEYD_DIR="$QA/keyd"
KEYD_RUN="$QA/run/keyd"
KEYD_CONFIG="$QA/etc/keyd.toml"
KEYD_UNSEAL="$QA/secrets/keyd-unseal.txt"
KEYD_PRINCIPALS=(core web tgbot pay)
SOCKET_ACTIVATE=/usr/bin/systemd-socket-activate
CARDS_BIN="$ROOT/cards/bin/doxland-cards"
EDGE_BIN="$ROOT/edge/bin/doxland-edge"
FRONT_BIN="$ROOT/edge/bin/doxland-qa-front"
PROD_DIR="$QA/run/prod"
WEB_PROD_CACHE="$QA/run/web-prod-cache"
WEB_PROD_VIEWS="$QA/run/web-prod-views"
FRONT_CERT="$QA/etc/qa-front.pem"
FRONT_KEY="$QA/etc/qa-front.key"
FRONT_DOMAIN=localhost
FRONT_PORT=21443
PROD_HOST="$FRONT_DOMAIN:$FRONT_PORT"
DURABILITY_STATE="$QA/run/durability"
PAY_BIN="$ROOT/pay/bin/doxland-pay"
PAYFAKES_BIN="$ROOT/pay/bin/doxland-pay-fakes"
TGBOT_BIN="$ROOT/tgbot/bin/doxland-tgbot"
TGFAKE_BIN="$ROOT/tgbot/bin/doxland-tg-fakeapi"
PAY_ADDRESSES="$DEV/pay/addresses.txt"
SCANNER_PY="$ROOT/scanner/.venv/bin/python"
WEB_ROUTER="$DEV/web-router.php"
WEB_WORKERS="${DOXLAND_WEB_WORKERS:-4}"
START_TIMEOUT="${DOXLAND_START_TIMEOUT:-30}"
LOCK_TIMEOUT="${DOXLAND_LOCK_TIMEOUT:-1800}"
STOP_GRACE=20
LOG_TAIL=20
NICE=(nice -n 10)
SECRET_FILES=(admin.env pgpass core.env core-test.env web.env web-test.env scanner.env scanner-test.env edge.env edge-test.env)
PAYMENT_SECRET_FILES=(fakes.env tgfake.env pay-migrate.env pay-test.env tgbot.env tgbot-migrate.env tgbot-test.env pay.env)
NETWORKS=(bitcoin litecoin ethereum bsc polygon arbitrum base tron solana ton)
PRICE_SOURCES=(coinbase kraken binance coingecko)
QA_PROBE_CHAT_ID=-1001000000002

die() { printf 'stack: %s\n' "$*" >&2; exit 1; }
info() { printf 'stack: %s\n' "$*"; }
warn() { printf 'stack: warning: %s\n' "$*" >&2; }

[[ "$QA" == /* && "$QA" != *[[:space:]\#\&\|\\\'\"]* && "$QA" != */ ]] || die "DOXLAND_QA must be an absolute path without spaces, quotes or any of # & | \\"
[[ "$CORE_PROFILE" == release || "$CORE_PROFILE" == debug ]] || die "DOXLAND_CORE_PROFILE must be release or debug"
[[ "$WEB_WORKERS" =~ ^[1-9][0-9]?$ && "$WEB_WORKERS" -le 32 ]] || die "DOXLAND_WEB_WORKERS must be between 1 and 32"
[[ "$START_TIMEOUT" =~ ^[0-9]{1,3}$ && "$START_TIMEOUT" -ge 5 && "$START_TIMEOUT" -le 600 ]] || die "DOXLAND_START_TIMEOUT must be 5 to 600 seconds"
[[ "$LOCK_TIMEOUT" =~ ^[0-9]{1,5}$ && "$LOCK_TIMEOUT" -ge 1 ]] || die "DOXLAND_LOCK_TIMEOUT must be a number of seconds"

valid_public_host() {
  local h
  for h in "${PUBLIC_HOSTS[@]}"; do
    [[ "$1" == "$h" ]] && return 0
  done
  return 1
}
[[ -z "${DOXLAND_QA_PUBLIC_HOST:-}" ]] || valid_public_host "$DOXLAND_QA_PUBLIC_HOST" ||
  die "DOXLAND_QA_PUBLIC_HOST must be one of ${PUBLIC_HOSTS[*]}"

rand_alnum() {
  python3 -I -c 'import secrets, string, sys; a = string.ascii_letters + string.digits; print("".join(secrets.choice(a) for _ in range(int(sys.argv[1]))))' "$1"
}
rand_hex() {
  python3 -I -c 'import secrets, sys; print(secrets.token_hex(int(sys.argv[1])))' "$1"
}
app_key() {
  python3 -I -c 'import base64, secrets; print("base64:" + base64.b64encode(secrets.token_bytes(32)).decode())'
}
fake_bot_token() {
  python3 -I -c 'import secrets, string; a = string.ascii_letters + string.digits + "_-"; print(f"{secrets.randbelow(9 * 10**9) + 10**9}:AA" + "".join(secrets.choice(a) for _ in range(33)))'
}
sha256_of() {
  printf '%s' "$1" | sha256sum | cut -d' ' -f1
}
load_env() {
  local file="$1"
  [[ -f "$file" ]] || die "missing $file"
  set -a
  . "$file"
  set +a
}

env_value() {
  local file="$1" name="$2" line
  [[ -f "$file" ]] || return 1
  line="$(grep -m1 "^$name=" "$file" || true)"
  [[ -n "$line" ]] || return 1
  printf '%s' "${line#*=}"
}

STACK_LOCKED=0

acquire() {
  local fd="$1" file="$2"
  if ! flock -n "$fd"; then
    info "waiting for another stack.sh to release $(basename "$file") (up to ${LOCK_TIMEOUT}s)"
    flock -w "$LOCK_TIMEOUT" "$fd" || die "gave up waiting for $file after ${LOCK_TIMEOUT}s"
  fi
}

lock_stack() {
  [[ $STACK_LOCKED -eq 1 ]] && return 0
  mkdir -p "$QA/run"
  chmod 700 "$QA/run"
  exec 9>> "$QA/run/stack.lock"
  acquire 9 "$QA/run/stack.lock"
  STACK_LOCKED=1
}

lock_build() {
  mkdir -p "$QA/run"
  chmod 700 "$QA/run"
  exec 8>> "$QA/run/build-$1.lock"
  acquire 8 "$QA/run/build-$1.lock"
}

unlock_build() {
  exec 8>&-
}

ensure_dirs() {
  mkdir -p "$QA"/{bin,pg,valkey,run,logs,blobs,secrets,etc}
  chmod 700 "$QA" "$QA/secrets" "$QA/pg" "$QA/run" "$QA/valkey" "$QA/blobs" "$QA/logs"
}

ensure_env_var() {
  local file="$1" name="$2" value="$3"
  [[ -f "$file" ]] || return 0
  grep -q "^$name=" "$file" && return 0
  printf '%s=%s\n' "$name" "$value" >> "$file"
  chmod 600 "$file"
}

drop_env_var() {
  local file="$1" name="$2" tmp
  [[ -f "$file" ]] && grep -q "^$name=" "$file" || return 1
  tmp="$(mktemp "$file.XXXXXX")"
  grep -v "^$name=" "$file" > "$tmp" || true
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$file"
}

write_secrets() {
  local s="$1"
  local pg_admin pg_core pg_web vk_admin vk_core vk_web vk_scanner vk_edge vk_monitor
  local hmac_web hmac_scanner pow del_pepper api_pepper cursor access
  local public="${DOXLAND_QA_PUBLIC_HOST:-$PUBLIC_HOST_DEFAULT}"
  pg_admin=$(rand_alnum 40); pg_core=$(rand_alnum 40); pg_web=$(rand_alnum 40)
  vk_admin=$(rand_alnum 40); vk_core=$(rand_alnum 40); vk_web=$(rand_alnum 40)
  vk_scanner=$(rand_alnum 40); vk_edge=$(rand_alnum 40); vk_monitor=$(rand_alnum 40)
  hmac_web=$(rand_hex 32); hmac_scanner=$(rand_hex 32); pow=$(rand_hex 32)
  del_pepper=$(rand_hex 32); api_pepper=$(rand_hex 32); cursor=$(rand_hex 32)
  access=$(rand_hex 32)

  cat > "$s/admin.env" << EOF
PG_ADMIN_PASSWORD=$pg_admin
PG_DOXLAND_CORE_PASSWORD=$pg_core
PG_DOXLAND_WEB_PASSWORD=$pg_web
VALKEY_ADMIN_PASSWORD=$vk_admin
VALKEY_CORE_PASSWORD=$vk_core
VALKEY_WEB_PASSWORD=$vk_web
VALKEY_SCANNER_PASSWORD=$vk_scanner
VALKEY_EDGE_PASSWORD=$vk_edge
VALKEY_MONITOR_PASSWORD=$vk_monitor
EOF

  printf '%s:%s:*:doxland_admin:%s\n' "$QA/run" "$PG_PORT" "$pg_admin" > "$s/pgpass"

  cat > "$s/core.env" << EOF
DOXLAND_ENV=qa
DOXLAND_CORE_PUBLIC_ADDR=127.0.0.1:21090
DOXLAND_CORE_INTERNAL_ADDR=127.0.0.1:21091
DOXLAND_CORE_METRICS_ADDR=127.0.0.1:21092
DOXLAND_CORE_DATABASE_URL=postgres://doxland_core:$pg_core@127.0.0.1:$PG_PORT/doxland
DOXLAND_CORE_DATABASE_MAX_CONNECTIONS=16
DOXLAND_CORE_VALKEY_URL=redis://core:$vk_core@127.0.0.1:$VK_PORT/0
DOXLAND_CORE_BLOB_DIR=$QA/blobs
DOXLAND_CORE_PUBLIC_BASE_URL=http://$public
DOXLAND_CORE_ONION_HOST=$QA_ONION_HOST
DOXLAND_CORE_TRUSTED_PROXIES=127.0.0.1/32
DOXLAND_CORE_LOG=info
INTERNAL_HMAC_KEYS=web-1:$hmac_web,scanner-1:$hmac_scanner
POW_SECRET=$pow
DELETE_TOKEN_PEPPER=$del_pepper
API_KEY_PEPPER=$api_pepper
CURSOR_KEY=$cursor
ACCESS_TOKEN_KEY=$access
EOF

  cat > "$s/core-test.env" << EOF
DATABASE_URL=postgres://doxland_core:$pg_core@127.0.0.1:$PG_PORT/doxland_core_test
DOXLAND_CORE_TEST_DATABASE_URL=postgres://doxland_core:$pg_core@127.0.0.1:$PG_PORT/doxland_core_test
DOXLAND_CORE_TEST_VALKEY_URL=redis://core:$vk_core@127.0.0.1:$VK_PORT/1
EOF

  local web_common
  web_common="APP_NAME=doxland
APP_DEBUG=false
APP_LOCALE=en
APP_FALLBACK_LOCALE=en
LOG_CHANNEL=stderr
LOG_LEVEL=info
DB_CONNECTION=pgsql
DB_HOST=127.0.0.1
DB_PORT=$PG_PORT
DB_USERNAME=doxland_web
DB_PASSWORD=$pg_web
DB_SEARCH_PATH=web
DB_SSLMODE=disable
REDIS_CLIENT=predis
REDIS_HOST=127.0.0.1
REDIS_PORT=$VK_PORT
REDIS_USERNAME=web
REDIS_PASSWORD=$vk_web
REDIS_PREFIX=doxland:web:
SESSION_LIFETIME=120
SESSION_SECURE_COOKIE=false
DOXLAND_WEB_ADDR=127.0.0.1:21081
DOXLAND_TRUSTED_PROXIES=127.0.0.1
DOXLAND_CONTACT_EMAIL=abuse@doxland.test
DOXLAND_CORE_INTERNAL_URL=http://127.0.0.1:21091
INTERNAL_HMAC_KEY_ID=web-1
INTERNAL_HMAC_KEY=$hmac_web"

  cat > "$s/web.env" << EOF
APP_ENV=qa
APP_KEY=$(app_key)
APP_URL=http://$public
DOXLAND_ONION_HOST=$QA_ONION_HOST
$web_common
DB_DATABASE=doxland
REDIS_DB=0
REDIS_CACHE_DB=0
CACHE_STORE=redis
SESSION_DRIVER=redis
QUEUE_CONNECTION=redis
EOF

  cat > "$s/web-test.env" << EOF
APP_ENV=testing
APP_KEY=$(app_key)
APP_URL=http://$PUBLIC_HOST_DEFAULT
$web_common
DB_DATABASE=doxland_web_test
REDIS_DB=2
REDIS_CACHE_DB=2
EOF

  cat > "$s/scanner.env" << EOF
DOXLAND_SCANNER_VALKEY_URL=redis://scanner:$vk_scanner@127.0.0.1:$VK_PORT/0
DOXLAND_SCANNER_CORE_INTERNAL_URL=http://127.0.0.1:21091
DOXLAND_SCANNER_HEALTH_ADDR=127.0.0.1:21095
DOXLAND_SCANNER_LOG=info
INTERNAL_HMAC_KEY_ID=scanner-1
INTERNAL_HMAC_KEY=$hmac_scanner
EOF

  cat > "$s/scanner-test.env" << EOF
DOXLAND_SCANNER_TEST_VALKEY_URL=redis://scanner:$vk_scanner@127.0.0.1:$VK_PORT/3
EOF

  cat > "$s/edge.env" << EOF
DOXLAND_ENV=qa
DOXLAND_EDGE_ADDR=127.0.0.1:21080
DOXLAND_EDGE_METRICS_ADDR=127.0.0.1:21083
DOXLAND_EDGE_PUBLIC_HOST=$public
DOXLAND_EDGE_ONION_HOST=$QA_ONION_HOST
DOXLAND_EDGE_PUBLIC_SCHEME=http
DOXLAND_EDGE_HSTS=false
DOXLAND_EDGE_WEB_UPSTREAM=http://127.0.0.1:21081
DOXLAND_EDGE_CORE_UPSTREAM=http://127.0.0.1:21090
DOXLAND_EDGE_VALKEY_URL=redis://edge:$vk_edge@127.0.0.1:$VK_PORT/0
DOXLAND_EDGE_TRUSTED_PROXIES=127.0.0.1/32
DOXLAND_EDGE_LOG=info
DOXLAND_TRACE_SAMPLE_RATIO=0
EOF

  cat > "$s/edge-test.env" << EOF
DOXLAND_EDGE_TEST_VALKEY_URL=redis://edge:$vk_edge@127.0.0.1:$VK_PORT/4
EOF
  chmod 600 "$s"/*
}

hmac_list_with() {
  local list="$1" id="$2" value="$3" item items=() out=()
  IFS=, read -r -a items <<< "$list"
  for item in "${items[@]}"; do
    [[ -n "$item" && "${item%%:*}" != "$id" ]] && out+=("$item")
  done
  out+=("$id:$value")
  local IFS=,
  printf '%s' "${out[*]}"
}

write_payment_secrets() {
  local s="$1" public="$2" pg_pay_owner="$3" pg_pay="$4" pg_tg_owner="$5" pg_tg="$6"
  local k_pay_core="$7" k_tg_core="$8" k_web_pay="$9" k_tg_pay="${10}" k_web_tg="${11}" k_pay_tg="${12}"
  local control bot_token n integrations=()
  control=$(rand_hex 32)
  bot_token=$(fake_bot_token)
  for n in "${NETWORKS[@]}"; do
    integrations+=("DOXLAND_PAY_RPC_${n^^}_A=http://127.0.0.1:21105/$n/a" "DOXLAND_PAY_RPC_${n^^}_B=http://127.0.0.1:21105/$n/b")
  done
  for n in "${PRICE_SOURCES[@]}"; do
    integrations+=("DOXLAND_PAY_PRICE_${n^^}_URL=http://127.0.0.1:21107/$n")
  done

  cat > "$s/fakes.env" << EOF
DOXLAND_ENV=qa
DOXLAND_FAKES_CHAIN_ADDR=127.0.0.1:21105
DOXLAND_FAKES_CHAIN_CONTROL_ADDR=127.0.0.1:21106
DOXLAND_FAKES_PRICE_ADDR=127.0.0.1:21107
DOXLAND_FAKES_PRICE_CONTROL_ADDR=127.0.0.1:21108
DOXLAND_FAKES_CONTROL_TOKEN=$control
EOF

  cat > "$s/tgfake.env" << EOF
DOXLAND_ENV=qa
DOXLAND_FAKEBOT_ADDR=127.0.0.1:21115
DOXLAND_FAKEBOT_CONTROL_ADDR=127.0.0.1:21116
DOXLAND_FAKEBOT_TOKEN=$bot_token
DOXLAND_FAKES_CONTROL_TOKEN=$control
EOF

  cat > "$s/pay.env" << EOF
DOXLAND_ENV=qa
DOXLAND_PAY_ADDR=127.0.0.1:21100
DOXLAND_PAY_METRICS_ADDR=127.0.0.1:21101
DOXLAND_PAY_DATABASE_URL=postgres://doxland_pay:$pg_pay@127.0.0.1:$PG_PORT/doxland
DOXLAND_PAY_DATABASE_MAX_CONNECTIONS=8
DOXLAND_PAY_HMAC_KEYS=web-1:$k_web_pay,tgbot-1:$k_tg_pay
DOXLAND_PAY_CORE_URL=http://127.0.0.1:21091
DOXLAND_PAY_CORE_HMAC_KEY_ID=pay-1
DOXLAND_PAY_CORE_HMAC_KEY=$k_pay_core
DOXLAND_PAY_TG_URL=http://127.0.0.1:21110
DOXLAND_PAY_TG_HMAC_KEY_ID=pay-1
DOXLAND_PAY_TG_HMAC_KEY=$k_pay_tg
DOXLAND_PAY_ADDRESS_KEY=$(rand_hex 32)
DOXLAND_PAY_CURSOR_KEY=$(rand_hex 32)
DOXLAND_PAY_CRYPTO_ENABLED=true
DOXLAND_PAY_STARS_ENABLED=true
DOXLAND_PAY_LOG=info
DOXLAND_PAY_PINS=
EOF
  printf '%s\n' "${integrations[@]}" >> "$s/pay.env"

  cat > "$s/pay-migrate.env" << EOF
DOXLAND_ENV=qa
DOXLAND_PAY_MIGRATE_DATABASE_URL=postgres://doxland_pay_owner:$pg_pay_owner@127.0.0.1:$PG_PORT/doxland
DOXLAND_PAY_LOG=info
EOF

  cat > "$s/pay-test.env" << EOF
DOXLAND_PAY_TEST_OWNER_URL=postgres://doxland_pay_owner:$pg_pay_owner@127.0.0.1:$PG_PORT/doxland_pay_test
DOXLAND_PAY_TEST_RUNTIME_URL=postgres://doxland_pay:$pg_pay@127.0.0.1:$PG_PORT/doxland_pay_test
DOXLAND_FAKES_CHAIN_ADDR=127.0.0.1:21105
DOXLAND_FAKES_CHAIN_CONTROL_ADDR=127.0.0.1:21106
DOXLAND_FAKES_PRICE_ADDR=127.0.0.1:21107
DOXLAND_FAKES_PRICE_CONTROL_ADDR=127.0.0.1:21108
DOXLAND_FAKES_CONTROL_TOKEN=$control
EOF

  cat > "$s/tgbot.env" << EOF
DOXLAND_ENV=qa
DOXLAND_TG_ADDR=127.0.0.1:21110
DOXLAND_TG_METRICS_ADDR=127.0.0.1:21112
DOXLAND_TG_DATABASE_URL=postgres://doxland_tg:$pg_tg@127.0.0.1:$PG_PORT/doxland
DOXLAND_TG_DATABASE_MAX_CONNECTIONS=8
DOXLAND_TG_HMAC_KEYS=web-1:$k_web_tg,pay-1:$k_pay_tg
DOXLAND_TG_CORE_URL=http://127.0.0.1:21091
DOXLAND_TG_CORE_HMAC_KEY_ID=tgbot-1
DOXLAND_TG_CORE_HMAC_KEY=$k_tg_core
DOXLAND_TG_PAY_URL=http://127.0.0.1:21100
DOXLAND_TG_PAY_HMAC_KEY_ID=tgbot-1
DOXLAND_TG_PAY_HMAC_KEY=$k_tg_pay
DOXLAND_TG_BOT_TOKEN=$bot_token
DOXLAND_TG_BOT_USERNAME=doxlandnet_bot
DOXLAND_TG_MODE=polling
DOXLAND_TG_API_BASE=http://127.0.0.1:21115
DOXLAND_TG_CHANNEL=@doxlandnet
DOXLAND_TG_CHANNEL_LOCALE=en
DOXLAND_TG_PROBE_CHAT_ID=$QA_PROBE_CHAT_ID
DOXLAND_TG_PUBLIC_BASE_URL=http://$public
DOXLAND_TG_PAYLOAD_KEY=$(rand_hex 32)
DOXLAND_TG_TOKEN_PEPPER=$(rand_hex 32)
DOXLAND_TG_CURSOR_KEY=$(rand_hex 32)
DOXLAND_TG_ANNOUNCE_ENABLED=true
DOXLAND_TG_STARS_ENABLED=true
DOXLAND_TG_HOLD_SECONDS=30
DOXLAND_TG_LOG=info
EOF

  cat > "$s/tgbot-migrate.env" << EOF
DOXLAND_ENV=qa
DOXLAND_TG_MIGRATE_DATABASE_URL=postgres://doxland_tg_owner:$pg_tg_owner@127.0.0.1:$PG_PORT/doxland
DOXLAND_TG_LOG=info
EOF

  cat > "$s/tgbot-test.env" << EOF
DOXLAND_TG_TEST_OWNER_URL=postgres://doxland_tg_owner:$pg_tg_owner@127.0.0.1:$PG_PORT/doxland_tg_test
DOXLAND_TG_TEST_RUNTIME_URL=postgres://doxland_tg:$pg_tg@127.0.0.1:$PG_PORT/doxland_tg_test
DOXLAND_FAKEBOT_ADDR=127.0.0.1:21115
DOXLAND_FAKEBOT_CONTROL_ADDR=127.0.0.1:21116
DOXLAND_FAKEBOT_TOKEN=$bot_token
DOXLAND_FAKES_CONTROL_TOKEN=$control
EOF
  chmod 600 "$s"/*
}

web_payment_vars() {
  local file="$1" k_web_pay="$2" k_web_tg="$3"
  set_env_var "$file" DOXLAND_PAY_INTERNAL_URL http://127.0.0.1:21100 || true
  set_env_var "$file" DOXLAND_PAY_HMAC_KEY_ID web-1 || true
  set_env_var "$file" DOXLAND_PAY_HMAC_KEY "$k_web_pay" || true
  set_env_var "$file" DOXLAND_TG_INTERNAL_URL http://127.0.0.1:21110 || true
  set_env_var "$file" DOXLAND_TG_HMAC_KEY_ID web-1 || true
  set_env_var "$file" DOXLAND_TG_HMAC_KEY "$k_web_tg" || true
  set_env_var "$file" DOXLAND_TG_BOT_USERNAME doxlandnet_bot || true
  set_env_var "$file" DOXLAND_TG_CHANNEL_USERNAME doxlandnet || true
}

ensure_payment_secrets() {
  local s="$QA/secrets" f present=()
  for f in "${PAYMENT_SECRET_FILES[@]}"; do
    [[ -e "$s/$f" ]] && present+=("$f")
  done
  [[ ${#present[@]} -eq ${#PAYMENT_SECRET_FILES[@]} ]] && return 0
  [[ ${#present[@]} -eq 0 ]] ||
    die "incomplete payment secrets: only ${present[*]} exist in $s; move them aside and run stack.sh start again to generate a consistent set"
  info "generating QA secrets for pay, tgbot and the fakes in $s"
  local public pg_pay_owner pg_pay pg_tg_owner pg_tg k_pay_core k_tg_core k_web_pay k_tg_pay k_web_tg k_pay_tg tmp hmacs p running=()
  public="$(env_value "$s/edge.env" DOXLAND_EDGE_PUBLIC_HOST || printf '%s' "$PUBLIC_HOST_DEFAULT")"
  pg_pay_owner=$(rand_alnum 40); pg_pay=$(rand_alnum 40); pg_tg_owner=$(rand_alnum 40); pg_tg=$(rand_alnum 40)
  k_pay_core=$(rand_hex 32); k_tg_core=$(rand_hex 32); k_web_pay=$(rand_hex 32)
  k_tg_pay=$(rand_hex 32); k_web_tg=$(rand_hex 32); k_pay_tg=$(rand_hex 32)
  tmp="$(mktemp -d "$s/.new.XXXXXX")"
  write_payment_secrets "$tmp" "$public" "$pg_pay_owner" "$pg_pay" "$pg_tg_owner" "$pg_tg" \
    "$k_pay_core" "$k_tg_core" "$k_web_pay" "$k_tg_pay" "$k_web_tg" "$k_pay_tg"
  set_env_var "$s/admin.env" PG_DOXLAND_PAY_OWNER_PASSWORD "$pg_pay_owner" || true
  set_env_var "$s/admin.env" PG_DOXLAND_PAY_PASSWORD "$pg_pay" || true
  set_env_var "$s/admin.env" PG_DOXLAND_TG_OWNER_PASSWORD "$pg_tg_owner" || true
  set_env_var "$s/admin.env" PG_DOXLAND_TG_PASSWORD "$pg_tg" || true
  hmacs="$(env_value "$s/core.env" INTERNAL_HMAC_KEYS || true)"
  hmacs="$(hmac_list_with "$hmacs" pay-1 "$k_pay_core")"
  hmacs="$(hmac_list_with "$hmacs" tgbot-1 "$k_tg_core")"
  set_env_var "$s/core.env" INTERNAL_HMAC_KEYS "$hmacs" || true
  web_payment_vars "$s/web.env" "$k_web_pay" "$k_web_tg"
  web_payment_vars "$s/web-test.env" "$k_web_pay" "$k_web_tg"
  for f in "${PAYMENT_SECRET_FILES[@]}"; do
    mv -n -- "$tmp/$f" "$s/$f"
  done
  rmdir -- "$tmp"
  for p in core web worker scheduler; do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] ||
    warn "core and web learned the pay and tgbot keys; restart the running parts to load them (stack.sh restart ${running[*]})"
}

keyd_socket() { printf '%s/%s.sock' "$KEYD_RUN" "$1"; }

write_cards_env() {
  local file="$1" key="$2"
  printf '%s\n' DOXLAND_ENV=qa DOXLAND_CARDS_ADDR=127.0.0.1:21120 DOXLAND_CARDS_METRICS_ADDR=127.0.0.1:21121 \
    DOXLAND_CARDS_CORE_INTERNAL_URL=http://127.0.0.1:21091 INTERNAL_HMAC_KEY_ID=cards-1 "INTERNAL_HMAC_KEY=$key" \
    DOXLAND_CARDS_LOG=info > "$file"
  chmod 600 "$file"
}

ensure_round6_secrets() {
  local s="$QA/secrets" key hmacs changed=() p running=()
  if [[ ! -e "$s/cards.env" ]]; then
    info "generating the QA secrets of the cards service"
    key=$(rand_hex 32)
    hmacs="$(env_value "$s/core.env" INTERNAL_HMAC_KEYS || true)"
    set_env_var "$s/core.env" INTERNAL_HMAC_KEYS "$(hmac_list_with "$hmacs" cards-1 "$key")" && changed+=(core)
    write_cards_env "$s/.cards.env.new" "$key"
    mv -n -- "$s/.cards.env.new" "$s/cards.env"
  fi
  grep -q "^DOXLAND_KEYD_SOCKET=" "$s/core.env" || changed+=(core)
  grep -q "^DOXLAND_KEYD_SOCKET=" "$s/web.env" || changed+=(web worker scheduler)
  ensure_env_var "$s/core.env" DOXLAND_KEYD_SOCKET "$(keyd_socket core)"
  ensure_env_var "$s/web.env" DOXLAND_KEYD_SOCKET "$(keyd_socket web)"
  if [[ -f "$s/tgbot.env" ]] && ! grep -q "^DOXLAND_KEYD_SOCKET=" "$s/tgbot.env"; then changed+=(tgbot); fi
  ensure_env_var "$s/tgbot.env" DOXLAND_KEYD_SOCKET "$(keyd_socket tgbot)"
  ensure_env_var "$s/tgbot-migrate.env" DOXLAND_KEYD_SOCKET "$(keyd_socket tgbot)"
  ensure_env_var "$s/tgbot.env" DOXLAND_TG_NOTIFY_ENABLED true
  if drop_env_var "$s/edge.env" IP_PEPPER; then changed+=(edge); fi
  if drop_env_var "$s/core.env" IP_PEPPER; then changed+=(core); fi
  if drop_env_var "$s/web.env" IP_PEPPER; then changed+=(web worker scheduler); fi
  grep -q "^DOXLAND_EDGE_CARDS_UPSTREAM=" "$s/edge.env" || changed+=(edge)
  ensure_env_var "$s/edge.env" DOXLAND_EDGE_CARDS_UPSTREAM http://127.0.0.1:21120
  for p in $(printf '%s\n' "${changed[@]}" | sort -u); do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] ||
    warn "round 6 settings were added; restart the running parts to load them (stack.sh restart ${running[*]})"
}

write_childsafety_env() {
  local target="$1"
  cat > "$target" << EOF
DOXLAND_ENV=qa
DOXLAND_CHILD_SAFETY_FAKE_LISTEN=127.0.0.1:21122
DOXLAND_CHILD_SAFETY_FAKE_CONTROL=127.0.0.1:21123
DOXLAND_CHILD_SAFETY_FAKE_HASHES=$CHILD_SAFETY_HASHES
DOXLAND_FAKES_CONTROL_TOKEN=$(rand_alnum 48)
PYTHON_JIT=0
PYTHONDONTWRITEBYTECODE=1
EOF
  chmod 600 "$target"
}

ensure_round7_secrets() {
  local s="$QA/secrets" changed=() p running=()
  if [[ ! -e "$s/childsafety.env" ]]; then
    info "generating the QA settings of the child-safety fake"
    write_childsafety_env "$s/.childsafety.env.new"
    mv -n -- "$s/.childsafety.env.new" "$s/childsafety.env"
  fi
  if [[ ! -e "$CHILD_SAFETY_HASHES" ]]; then
    mkdir -p "$(dirname "$CHILD_SAFETY_HASHES")"
    : > "$CHILD_SAFETY_HASHES"
    chmod 600 "$CHILD_SAFETY_HASHES"
  fi
  grep -q "^DOXLAND_MEDIA_SOCKET=" "$s/core.env" || changed+=(core)
  ensure_env_var "$s/core.env" DOXLAND_MEDIA_SOCKET "$MEDIA_SOCKET"
  ensure_env_var "$s/core.env" DOXLAND_MEDIA_WORKERS 2
  ensure_env_var "$s/core.env" DOXLAND_PUBLIC_PHOTOS on
  ensure_env_var "$s/core.env" DOXLAND_CHILD_SAFETY_HOLD_DAYS 0
  grep -q "^DOXLAND_PUBLIC_PHOTOS=" "$s/web.env" || changed+=(web worker scheduler)
  ensure_env_var "$s/web.env" DOXLAND_PUBLIC_PHOTOS on
  grep -q "^DOXLAND_CHILD_SAFETY_ADAPTER=" "$s/scanner.env" || changed+=(scanner)
  ensure_env_var "$s/scanner.env" DOXLAND_ENV qa
  ensure_env_var "$s/scanner.env" DOXLAND_CHILD_SAFETY_ADAPTER tcp:127.0.0.1:21122
  if [[ -f "$s/pay.env" ]] && ! grep -q "^DOXLAND_KEYD_SOCKET=" "$s/pay.env"; then changed+=(pay); fi
  ensure_env_var "$s/pay.env" DOXLAND_KEYD_SOCKET "$(keyd_socket pay)"
  ensure_env_var "$s/pay-test.env" DOXLAND_KEYD_SOCKET "$(keyd_socket pay)"
  for p in $(printf '%s\n' "${changed[@]}" | sort -u); do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] ||
    warn "round 7 settings were added; restart the running parts to load them (stack.sh restart ${running[*]})"
}

ROUND8_SETTINGS=(core.env:DOXLAND_MESSAGES:on:core web.env:DOXLAND_MESSAGES:on:web web.env:DOXLAND_NAV:on:web
  tgbot.env:DOXLAND_MESSAGES:on:tgbot edge.env:DOXLAND_EDGE_NAV_CACHE_MB:32:edge edge.env:DOXLAND_EDGE_NAV_CACHE_ENTRIES:4096:edge)

ensure_round8_settings() {
  local s="$QA/secrets" entry file name value part changed=() p running=()
  for entry in "${ROUND8_SETTINGS[@]}"; do
    IFS=: read -r file name value part <<< "$entry"
    [[ -f "$s/$file" ]] || continue
    grep -q "^$name=" "$s/$file" && continue
    ensure_env_var "$s/$file" "$name" "$value"
    if [[ "$part" == web ]]; then changed+=(web worker scheduler); else changed+=("$part"); fi
  done
  for p in $(printf '%s\n' "${changed[@]}" | sort -u); do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] ||
    warn "round 8 settings were added; restart the running parts to load them (stack.sh restart ${running[*]})"
}

ONION_SETTINGS=(core.env:DOXLAND_CORE_ONION_HOST:core web.env:DOXLAND_ONION_HOST:web edge.env:DOXLAND_EDGE_ONION_HOST:edge)

ensure_onion_settings() {
  local s="$QA/secrets" entry file name part changed=() p running=()
  for entry in "${ONION_SETTINGS[@]}"; do
    IFS=: read -r file name part <<< "$entry"
    [[ -f "$s/$file" ]] || continue
    grep -q "^$name=" "$s/$file" && continue
    ensure_env_var "$s/$file" "$name" "$QA_ONION_HOST"
    if [[ "$part" == web ]]; then changed+=(web worker scheduler); else changed+=("$part"); fi
  done
  if [[ -f "$s/edge.env" && -z "$(env_value "$s/edge.env" DOXLAND_EDGE_TRUSTED_PROXIES || true)" ]]; then
    set_env_var "$s/edge.env" DOXLAND_EDGE_TRUSTED_PROXIES 127.0.0.1/32 && changed+=(edge)
  fi
  for p in $(printf '%s\n' "${changed[@]}" | sort -u); do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] ||
    warn "onion settings were added; restart the running parts to load them (stack.sh restart ${running[*]})"
}

ensure_secrets() {
  local s="$QA/secrets" f missing=()
  if [[ -f "$s/admin.env" ]]; then
    for f in "${SECRET_FILES[@]}"; do
      [[ -f "$s/$f" ]] || missing+=("$f")
    done
    [[ ${#missing[@]} -eq 0 ]] ||
      die "incomplete QA secrets: ${missing[*]} missing next to admin.env; restore them, or wipe the QA data with stack.sh reset --yes after moving $s aside"
    ensure_env_var "$s/edge.env" DOXLAND_ENV qa
    ensure_env_var "$s/edge.env" DOXLAND_TRACE_SAMPLE_RATIO 0
    ensure_env_var "$s/admin.env" VALKEY_MONITOR_PASSWORD "$(rand_alnum 40)"
    ensure_payment_secrets
    ensure_env_var "$s/tgbot.env" DOXLAND_TG_HOLD_SECONDS 30
    ensure_env_var "$s/tgbot.env" DOXLAND_TG_PROBE_CHAT_ID "$QA_PROBE_CHAT_ID"
    ensure_round6_secrets
    ensure_round7_secrets
    ensure_round8_settings
    ensure_onion_settings
    return 0
  fi
  for f in "${SECRET_FILES[@]}" "${PAYMENT_SECRET_FILES[@]}"; do
    [[ -e "$s/$f" ]] && die "$s/$f exists without admin.env; refusing to overwrite secrets that services may still use"
  done
  info "generating QA secrets in $s"
  local tmp
  tmp="$(mktemp -d "$s/.new.XXXXXX")"
  write_secrets "$tmp"
  for f in "${SECRET_FILES[@]}"; do
    [[ "$f" == admin.env ]] && continue
    mv -n -- "$tmp/$f" "$s/$f"
  done
  mv -n -- "$tmp/admin.env" "$s/admin.env"
  rmdir -- "$tmp"
  ensure_payment_secrets
  ensure_round6_secrets
  ensure_round7_secrets
  ensure_round8_settings
  ensure_onion_settings
}

set_env_var() {
  local file="$1" name="$2" value="$3" tmp
  [[ -f "$file" ]] || die "missing $file"
  [[ "$(env_value "$file" "$name" || true)" == "$value" ]] && return 1
  tmp="$(mktemp "$file.XXXXXX")"
  grep -v "^$name=" "$file" > "$tmp" || true
  printf '%s=%s\n' "$name" "$value" >> "$tmp"
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$file"
}

public_host_of() {
  local s="$QA/secrets" app core edge tg
  app="$(env_value "$s/web.env" APP_URL || true)"
  core="$(env_value "$s/core.env" DOXLAND_CORE_PUBLIC_BASE_URL || true)"
  edge="$(env_value "$s/edge.env" DOXLAND_EDGE_PUBLIC_HOST || true)"
  tg="$(env_value "$s/tgbot.env" DOXLAND_TG_PUBLIC_BASE_URL || printf 'http://%s' "$edge")"
  [[ "$app" == "http://$edge" && "$core" == "http://$edge" && "$tg" == "http://$edge" ]] && valid_public_host "$edge" || return 1
  printf '%s' "$edge"
}

apply_public_host() {
  local host="$1" s="$QA/secrets" changed=() p running=()
  set_env_var "$s/web.env" APP_URL "http://$host" && changed+=(web worker scheduler)
  set_env_var "$s/core.env" DOXLAND_CORE_PUBLIC_BASE_URL "http://$host" && changed+=(core)
  set_env_var "$s/edge.env" DOXLAND_EDGE_PUBLIC_HOST "$host" && changed+=(edge)
  if [[ -f "$s/tgbot.env" ]]; then
    set_env_var "$s/tgbot.env" DOXLAND_TG_PUBLIC_BASE_URL "http://$host" && changed+=(tgbot)
  fi
  [[ ${#changed[@]} -gt 0 ]] || return 0
  info "public host set to http://$host (APP_URL, DOXLAND_CORE_PUBLIC_BASE_URL, DOXLAND_EDGE_PUBLIC_HOST, DOXLAND_TG_PUBLIC_BASE_URL)"
  for p in "${changed[@]}"; do
    proc_running "$p" && running+=("$p")
  done
  [[ ${#running[@]} -eq 0 ]] || warn "restart ${running[*]} to serve http://$host (stack.sh restart ${running[*]})"
}

render() {
  local src="$1" dst="$2"
  sed -e "s#@QA@#$QA#g" "$src" > "$dst"
  chmod 600 "$dst"
}

run_env() {
  local envfile="$1"
  shift
  [[ -f "$envfile" ]] || die "missing $envfile"
  env -i HOME="$HOME" PATH="$SAFE_PATH" LANG=C.UTF-8 LC_ALL=C.UTF-8 TZ=UTC \
    bash -c 'set -a; . "$1"; set +a; shift; exec "$@"' doxland-run "$envfile" "$@" 8>&- 9>&-
}

http_status() {
  local host=() public
  if [[ "$1" == "http://127.0.0.1:21081/"* ]] && public="$(public_host_of)"; then
    host=(-H "Host: $public")
  elif [[ "$1" == "http://127.0.0.1:21086/"* ]]; then
    host=(-H "Host: $PROD_HOST" -H "X-Forwarded-Proto: https")
  elif [[ "$1" == "https://$PROD_HOST/"* ]]; then
    host=(--cacert "$FRONT_CERT" --resolve "$PROD_HOST:127.0.0.1")
  fi
  curl -s -o /dev/null -w '%{http_code}' --max-time "${2:-2}" "${host[@]}" "$1" 2> /dev/null || true
}

http_ok() {
  [[ "$(http_status "$1" "${2:-2}")" == "200" ]]
}

pidfile() { printf '%s/run/%s.pid' "$QA" "$1"; }

proc_pid() {
  local f pid
  f=$(pidfile "$1")
  [[ -f "$f" ]] || return 1
  pid=$(< "$f")
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  printf '%s' "$pid"
}

proc_alive() {
  local pid
  pid=$(proc_pid "$1") || return 1
  kill -0 "$pid" 2> /dev/null
}

proc_signature() {
  case "$1" in
    core) printf '%s' "$CORE_BIN" ;;
    web) printf '%s' "$WEB_ROUTER" ;;
    worker) printf 'queue:work' ;;
    scheduler) printf 'schedule:work' ;;
    scanner) printf 'doxland_scanner' ;;
    edge) printf '%s' "$EDGE_BIN" ;;
    pay) printf '%s ' "$PAY_BIN" ;;
    payfakes) printf '%s ' "$PAYFAKES_BIN" ;;
    tgbot) printf '%s ' "$TGBOT_BIN" ;;
    tgfake) printf '%s ' "$TGFAKE_BIN" ;;
    keyd) printf '%s serve --config %s ' "$KEYD_BIN" "$KEYD_CONFIG" ;;
    cards) printf '%s' "$CARDS_BIN" ;;
    media) printf '%s --listen %s' "$MEDIA_BIN" "$MEDIA_SOCKET" ;;
    childsafety) printf 'doxland_scanner.childsafety_fake' ;;
    web-prod) printf -- '-S 127.0.0.1:21086 -t %s/web/public' "$ROOT" ;;
    edge-prod) printf '%s' "$EDGE_BIN" ;;
    front) printf '%s' "$FRONT_BIN" ;;
  esac
}

proc_dir() {
  case "$1" in
    core) printf '%s' "$ROOT/core" ;;
    web) printf '%s' "$ROOT/web/public" ;;
    worker | scheduler) printf '%s' "$ROOT/web" ;;
    scanner) printf '%s' "$ROOT/scanner" ;;
    edge) printf '%s' "$ROOT/edge" ;;
    pay | payfakes) printf '%s' "$ROOT/pay" ;;
    tgbot | tgfake) printf '%s' "$ROOT/tgbot" ;;
    keyd) printf '%s' "$KEYD_DIR" ;;
    cards) printf '%s' "$ROOT/cards" ;;
    media) printf '%s' "$QA/run" ;;
    childsafety) printf '%s' "$ROOT/scanner" ;;
    web-prod | edge-prod | front) printf '%s' "$PROD_DIR" ;;
  esac
}

proc_ports() {
  case "$1" in
    core) printf '21090 21091 21092' ;;
    web) printf '21081' ;;
    scanner) printf '21095' ;;
    edge) printf '21080 21083' ;;
    pay) printf '21100 21101' ;;
    payfakes) printf '21105 21106 21107 21108' ;;
    tgbot) printf '21110 21112' ;;
    tgfake) printf '21115 21116' ;;
    cards) printf '21120 21121' ;;
    childsafety) printf '21122 21123' ;;
    web-prod) printf '21086' ;;
    edge-prod) printf '21087 21088' ;;
    front) printf '%s' "$FRONT_PORT" ;;
  esac
}

pid_is() {
  local pid="$1" name="$2" sig cwd
  [[ -r "/proc/$pid/cmdline" ]] || return 1
  sig=$(proc_signature "$name")
  tr '\0' ' ' < "/proc/$pid/cmdline" | grep -qF -- "$sig" || return 1
  cwd="$(readlink "/proc/$pid/cwd" 2> /dev/null)" || [[ "$sig" == /* ]] || return 1
  [[ -z "$cwd" || "$cwd" == "$(proc_dir "$name")" ]]
}

proc_running() {
  local pid
  pid=$(proc_pid "$1") || return 1
  kill -0 "$pid" 2> /dev/null || return 1
  pid_is "$pid" "$1"
}

port_in_use() {
  (exec 3<> "/dev/tcp/127.0.0.1/$1") 2> /dev/null
}

port_pids() {
  ss -Hltnp "sport = :$1" 2> /dev/null | grep -oE 'pid=[0-9]+' | cut -d= -f2 | sort -u
}

require_free_ports() {
  local name="$1" port
  shift
  for port in "$@"; do
    port_in_use "$port" && die "port $port is already in use by another process; $name not started (stack.sh doctor shows the owner)"
  done
  return 0
}

require_part_ports() {
  local ports=()
  read -r -a ports <<< "$(proc_ports "$1")"
  require_free_ports "$1" "${ports[@]}"
}

orphans() {
  local name="$1" port pid
  for port in $(proc_ports "$name"); do
    for pid in $(port_pids "$port"); do
      pid_is "$pid" "$name" && printf '%s\n' "$pid"
    done
  done | sort -u
}

log_tail() {
  local name="$1" log="$QA/logs/$1.log"
  [[ -s "$log" ]] || return 0
  printf 'stack: last %d lines of %s:\n' "$LOG_TAIL" "$log" >&2
  tail -n "$LOG_TAIL" "$log" | LC_ALL=C tr -cd '\11\12\40-\176' | sed 's/^/  | /' >&2
}

fail_start() {
  local name="$1" why="$2"
  printf 'stack: %s %s\n' "$name" "$why" >&2
  log_tail "$name"
  case "$name" in
    postgres) ;;
    valkey) stop_valkey > /dev/null 2>&1 || true ;;
    *)
      if proc_alive "$name"; then
        stop_proc "$name" > /dev/null 2>&1 || true
      fi
      rm -f "$(pidfile "$name")"
      ;;
  esac
  exit 1
}

wait_http() {
  local name="$1" url="$2" seconds="${3:-$START_TIMEOUT}" deadline
  deadline=$((SECONDS + seconds))
  while ((SECONDS < deadline)); do
    http_ok "$url" 1 && return 0
    proc_alive "$name" || fail_start "$name" "exited during start"
    sleep 0.2
  done
  fail_start "$name" "did not answer $url within ${seconds}s"
}

wait_stable() {
  local name="$1" seconds="${2:-3}" deadline
  deadline=$((SECONDS + seconds))
  while ((SECONDS < deadline)); do
    proc_running "$name" || fail_start "$name" "exited during start"
    sleep 0.2
  done
}

launch() {
  local name="$1" dir="$2" envfile="$3"
  shift 3
  [[ -f "$envfile" ]] || die "missing $envfile"
  : >> "$QA/logs/$name.log"
  chmod 600 "$QA/logs/$name.log"
  (
    cd "$dir"
    exec 8>&- 9>&-
    exec setsid env -i HOME="$HOME" PATH="$SAFE_PATH" LANG=C.UTF-8 LC_ALL=C.UTF-8 TZ=UTC \
      bash -c 'set -a; . "$1"; set +a; shift; exec "$@"' doxland-launch "$envfile" "$@"
  ) >> "$QA/logs/$name.log" 2>&1 < /dev/null &
  printf '%s\n' "$!" > "$(pidfile "$name")"
}

signal_and_wait() {
  local name="$1" pid="$2" i
  kill -TERM -- "-$pid" 2> /dev/null || kill -TERM "$pid" 2> /dev/null || true
  for ((i = 0; i < STOP_GRACE * 10; i++)); do
    kill -0 "$pid" 2> /dev/null || return 0
    sleep 0.1
  done
  warn "$name ignored SIGTERM for ${STOP_GRACE}s; sending SIGKILL"
  kill -KILL -- "-$pid" 2> /dev/null || kill -KILL "$pid" 2> /dev/null || true
  for ((i = 0; i < 50; i++)); do
    kill -0 "$pid" 2> /dev/null || return 0
    sleep 0.1
  done
  warn "$name (pid $pid) is still alive after SIGKILL"
  return 1
}

stop_proc() {
  local name="$1" pid stray=()
  if ! proc_running "$name"; then
    if proc_alive "$name"; then
      warn "$(pidfile "$name") points at a process that is not $name; left untouched"
    fi
    rm -f "$(pidfile "$name")"
    mapfile -t stray < <(orphans "$name")
    if [[ ${#stray[@]} -eq 0 ]]; then
      info "$name not running"
      return 0
    fi
    for pid in "${stray[@]}"; do
      warn "$name was running without a pid file (pid $pid); stopping it"
      signal_and_wait "$name" "$pid" || true
    done
    info "$name stopped"
    return 0
  fi
  pid=$(proc_pid "$name")
  signal_and_wait "$name" "$pid" || true
  rm -f "$(pidfile "$name")"
  info "$name stopped"
}

pg_data() { printf '%s/pg/data' "$QA"; }

pg_running() {
  "$PG_BIN/pg_ctl" -D "$(pg_data)" status > /dev/null 2>&1
}

pg_admin_psql() {
  PGPASSFILE="$QA/secrets/pgpass" "$PSQL" -X -q -h "$QA/run" -p "$PG_PORT" -U doxland_admin "$@"
}

pg_start_server() {
  "$PG_BIN/pg_ctl" -D "$(pg_data)" -l "$QA/logs/postgres.log" -w -t "$((START_TIMEOUT * 2))" start > /dev/null 8>&- 9>&- ||
    fail_start postgres "did not start"
}

init_postgres() {
  load_env "$QA/secrets/admin.env"
  require_free_ports postgres "$PG_PORT"
  info "initialising PostgreSQL cluster"
  "$PG_BIN/initdb" -D "$(pg_data)" -U doxland_admin --pwfile=<(printf '%s\n' "$PG_ADMIN_PASSWORD") \
    --auth-local=scram-sha-256 --auth-host=scram-sha-256 --encoding=UTF8 \
    --locale-provider=builtin --builtin-locale=C.UTF-8 --locale=C.UTF-8 > "$QA/logs/initdb.log" 2>&1 ||
    die "initdb failed; see $QA/logs/initdb.log"
  render "$DEV/postgres/doxland.conf" "$(pg_data)/doxland.conf"
  printf "include 'doxland.conf'\n" >> "$(pg_data)/postgresql.conf"
  cp "$DEV/postgres/pg_hba.conf" "$(pg_data)/pg_hba.conf"
  chmod 600 "$(pg_data)/pg_hba.conf"
  pg_start_server
  provision_postgres
  info "PostgreSQL bootstrapped"
}

bootstrap_input() {
  local a="$QA/secrets/admin.env" var name value
  for var in core_password:PG_DOXLAND_CORE_PASSWORD web_password:PG_DOXLAND_WEB_PASSWORD \
    pay_owner_password:PG_DOXLAND_PAY_OWNER_PASSWORD pay_password:PG_DOXLAND_PAY_PASSWORD \
    tg_owner_password:PG_DOXLAND_TG_OWNER_PASSWORD tg_password:PG_DOXLAND_TG_PASSWORD; do
    name="${var%%:*}"
    value="$(env_value "$a" "${var#*:}" || true)"
    [[ "$value" =~ ^[A-Za-z0-9]{40}$ ]] || die "${var#*:} in $a is missing or not 40 alphanumeric characters"
    printf "\\\\set %s '%s'\n" "$name" "$value"
  done
  cat "$DEV/postgres/bootstrap.sql"
}

provision_postgres() {
  local hba input conf
  hba="$(pg_data)/pg_hba.conf"
  conf="$(pg_data)/doxland.conf"
  if ! cmp -s "$DEV/postgres/pg_hba.conf" "$hba" || ! sed -e "s#@QA@#$QA#g" "$DEV/postgres/doxland.conf" | cmp -s - "$conf"; then
    cp "$DEV/postgres/pg_hba.conf" "$hba"
    chmod 600 "$hba"
    render "$DEV/postgres/doxland.conf" "$conf"
    pg_admin_psql -d postgres -At -c 'SELECT pg_reload_conf()' > /dev/null || die "PostgreSQL did not reload its configuration; see $QA/logs/postgres.log"
    info "pg_hba.conf and doxland.conf reloaded from $DEV/postgres (settings that need a restart apply at the next one)"
  fi
  input="$(bootstrap_input)"
  printf '%s\n' "$input" | pg_admin_psql -d postgres -f - > /dev/null 2>> "$QA/logs/postgres.log" ||
    die "PostgreSQL bootstrap failed; see $QA/logs/postgres.log"
}

start_postgres() {
  if [[ ! -f "$(pg_data)/PG_VERSION" ]]; then
    init_postgres
    return 0
  fi
  if pg_running; then
    provision_postgres
    info "postgres already running"
    return 0
  fi
  require_free_ports postgres "$PG_PORT"
  render "$DEV/postgres/doxland.conf" "$(pg_data)/doxland.conf"
  cp "$DEV/postgres/pg_hba.conf" "$(pg_data)/pg_hba.conf"
  chmod 600 "$(pg_data)/pg_hba.conf"
  pg_start_server
  provision_postgres
  info "postgres started on 127.0.0.1:$PG_PORT"
}

stop_postgres() {
  if pg_running; then
    "$PG_BIN/pg_ctl" -D "$(pg_data)" -m fast -w -t 60 stop > /dev/null ||
      die "postgres did not stop within 60s; see $QA/logs/postgres.log"
    info "postgres stopped"
  else
    info "postgres not running"
  fi
}

status_postgres() {
  if pg_running && "$PG_BIN/pg_isready" -q -h "$QA/run" -p "$PG_PORT"; then
    printf '%-10s up    127.0.0.1:%s\n' postgres "$PG_PORT"
  else
    printf '%-10s down\n' postgres
    return 1
  fi
}

vk_cli() {
  local password
  password="$(env_value "$QA/secrets/admin.env" VALKEY_ADMIN_PASSWORD)" || die "VALKEY_ADMIN_PASSWORD missing from $QA/secrets/admin.env"
  REDISCLI_AUTH="$password" "$QA/bin/valkey-cli" --no-auth-warning --user admin -h 127.0.0.1 -p "$VK_PORT" "$@"
}

vk_pid() {
  local pid
  [[ -f "$QA/run/valkey.pid" ]] || return 1
  pid="$(< "$QA/run/valkey.pid")"
  [[ "$pid" =~ ^[1-9][0-9]{0,9}$ ]] || return 1
  printf '%s' "$pid"
}

vk_running() {
  local pid
  pid="$(vk_pid)" || return 1
  kill -0 "$pid" 2> /dev/null || return 1
  [[ -r "/proc/$pid/cmdline" ]] && tr '\0' ' ' < "/proc/$pid/cmdline" | grep -q 'valkey-server'
}

vk_ping() {
  vk_cli ping 2> /dev/null | grep -qx PONG
}

render_acl() {
  local dst="$1"
  load_env "$QA/secrets/admin.env"
  sed -e "s#@ADMIN_HASH@#$(sha256_of "$VALKEY_ADMIN_PASSWORD")#" \
    -e "s#@CORE_HASH@#$(sha256_of "$VALKEY_CORE_PASSWORD")#" \
    -e "s#@WEB_HASH@#$(sha256_of "$VALKEY_WEB_PASSWORD")#" \
    -e "s#@SCANNER_HASH@#$(sha256_of "$VALKEY_SCANNER_PASSWORD")#" \
    -e "s#@EDGE_HASH@#$(sha256_of "$VALKEY_EDGE_PASSWORD")#" \
    -e "s#@MONITOR_HASH@#$(sha256_of "$VALKEY_MONITOR_PASSWORD")#" \
    "$DEV/valkey/users.acl" > "$dst"
  chmod 600 "$dst"
  ! grep -q '@[A-Z_]*_HASH@' "$dst" || die "unrendered placeholder in the Valkey ACL; check $QA/secrets/admin.env"
}

render_valkey() {
  render "$DEV/valkey/valkey.conf" "$QA/valkey/valkey.conf"
  render_acl "$QA/valkey/users.acl"
}

sync_valkey_acl() {
  local tmp="$QA/valkey/users.acl.new"
  render_acl "$tmp"
  if cmp -s "$tmp" "$QA/valkey/users.acl"; then
    rm -f "$tmp"
    return 0
  fi
  cp -p "$QA/valkey/users.acl" "$QA/valkey/users.acl.prev"
  mv -f "$tmp" "$QA/valkey/users.acl"
  if [[ "$(vk_cli acl load 2>&1)" != OK ]]; then
    mv -f "$QA/valkey/users.acl.prev" "$QA/valkey/users.acl"
    vk_cli acl load > /dev/null 2>&1 || true
    die "Valkey refused the updated ACL; the previous ACL stays active (see $QA/logs/valkey.log)"
  fi
  rm -f "$QA/valkey/users.acl.prev"
  info "valkey ACL reloaded from $DEV/valkey/users.acl"
}

start_valkey() {
  [[ -x "$QA/bin/valkey-server" && -x "$QA/bin/valkey-cli" ]] || die "valkey-server or valkey-cli missing in $QA/bin (infra/ci/setup-qa.sh valkey builds them)"
  if vk_running; then
    sync_valkey_acl
    info "valkey already running"
    return 0
  fi
  rm -f "$QA/run/valkey.pid"
  require_free_ports valkey "$VK_PORT"
  render_valkey
  "$QA/bin/valkey-server" "$QA/valkey/valkey.conf" 8>&- 9>&- || fail_start valkey "refused its configuration"
  local deadline=$((SECONDS + START_TIMEOUT))
  while ((SECONDS < deadline)); do
    if vk_ping; then
      info "valkey started on 127.0.0.1:$VK_PORT"
      return 0
    fi
    sleep 0.1
  done
  fail_start valkey "did not answer PING within ${START_TIMEOUT}s"
}

stop_valkey() {
  local pid i
  if ! vk_running; then
    rm -f "$QA/run/valkey.pid"
    info "valkey not running"
    return 0
  fi
  pid="$(vk_pid)"
  vk_cli shutdown > /dev/null 2>&1 || true
  for ((i = 0; i < 100; i++)); do
    kill -0 "$pid" 2> /dev/null || {
      info "valkey stopped"
      return 0
    }
    sleep 0.1
  done
  warn "valkey did not shut down within 10s; sending SIGTERM"
  signal_and_wait valkey "$pid" || true
  info "valkey stopped"
}

status_valkey() {
  if vk_running && vk_ping; then
    printf '%-10s up    127.0.0.1:%s\n' valkey "$VK_PORT"
  else
    printf '%-10s down\n' valkey
    return 1
  fi
}

need_data_stores() {
  pg_running || die "postgres is not running (stack.sh start postgres)"
  vk_running || die "valkey is not running (stack.sh start valkey)"
}

build_core() {
  lock_build core
  local profile_flag=(--release)
  [[ "$CORE_PROFILE" == release ]] || profile_flag=()
  info "building doxland-core ($CORE_PROFILE)"
  (cd "$ROOT/core" && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" "${NICE[@]}" "$CARGO" build "${profile_flag[@]}" --locked -p doxland-core 8>&- 9>&-) ||
    die "core build failed (cargo output above)"
  unlock_build
}

build_media() {
  lock_build media
  local profile_flag=(--release)
  [[ "$CORE_PROFILE" == release ]] || profile_flag=()
  info "building doxland-media-worker ($CORE_PROFILE)"
  (cd "$ROOT/core" && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" "${NICE[@]}" "$CARGO" build "${profile_flag[@]}" --locked -p doxland-media-worker --bin doxland-media-worker 8>&- 9>&-) ||
    die "media worker build failed (cargo output above)"
  unlock_build
}

web_lock_hash() {
  sha256sum "$ROOT/web/composer.lock" | cut -d' ' -f1
}

web_deps_current() {
  [[ -f "$ROOT/web/vendor/autoload.php" && -f "$QA/run/web-deps.stamp" ]] &&
    [[ "$(< "$QA/run/web-deps.stamp")" == "$(web_lock_hash)" ]]
}

build_web() {
  if web_deps_current && [[ "${1:-}" != force ]]; then
    info "web dependencies current"
    return 0
  fi
  lock_build web
  info "installing web dependencies"
  (cd "$ROOT/web" && "${NICE[@]}" "$COMPOSER" install --no-interaction --no-progress --no-ansi --prefer-dist 8>&- 9>&-) > "$QA/logs/build-web.log" 2>&1 || {
    log_tail build-web
    die "composer install failed; see $QA/logs/build-web.log"
  }
  web_lock_hash > "$QA/run/web-deps.stamp"
  unlock_build
}

client_built() {
  [[ -f "$ROOT/web/public/build/manifest.json" ]]
}

client_lock_hash() {
  sha256sum "$ROOT/web/package-lock.json" | cut -d' ' -f1
}

client_deps_current() {
  [[ -d "$ROOT/web/node_modules" && -f "$QA/run/client-deps.stamp" ]] &&
    [[ "$(< "$QA/run/client-deps.stamp")" == "$(client_lock_hash)" ]]
}

wasm_toolchain() {
  if [[ ! -x "$RUSTUP" ]]; then
    printf 'rustup missing at %s' "$RUSTUP"
    return 1
  fi
  if ! "$RUSTUP" target list --installed 2> /dev/null | grep -qx "$WASM_TARGET"; then
    printf 'the Rust target %s is missing (rustup target add %s)' "$WASM_TARGET" "$WASM_TARGET"
    return 1
  fi
  local found
  found="$(version_line "$WASM_BINDGEN" --version || true)"
  if [[ "$found" != "wasm-bindgen $WASM_BINDGEN_VERSION" ]]; then
    printf 'wasm-bindgen %s is required, found %s (cargo install wasm-bindgen-cli --version %s --locked)' \
      "$WASM_BINDGEN_VERSION" "${found:-none}" "$WASM_BINDGEN_VERSION"
    return 1
  fi
}

rust_pinned() {
  [[ "$(version_line "$HOME/.cargo/bin/rustc" --version || true)" == "rustc $WASM_RUST_MINOR."* ]]
}

source_epoch() {
  local epoch
  epoch="$(git -C "$ROOT" log -1 --format=%ct 2> /dev/null || true)"
  [[ "$epoch" =~ ^[0-9]{1,12}$ ]] || epoch=0
  printf '%s' "$epoch"
}

build_client() {
  lock_build client
  local problem
  problem="$(wasm_toolchain)" || die "$problem"
  rust_pinned || warn "the reproducible bundle is built with Rust $WASM_RUST_MINOR; this rustc produces different wasm bytes"
  if ! client_deps_current; then
    info "installing client dependencies from package-lock.json"
    (cd "$ROOT/web" && "$NPM" ci --ignore-scripts --no-fund --no-audit 8>&- 9>&-) || die "npm ci failed (output above)"
    client_lock_hash > "$QA/run/client-deps.stamp"
  fi
  info "building client assets (wasm modules and the Vite bundle)"
  (cd "$ROOT/web" && env PATH="$SAFE_PATH" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" SOURCE_DATE_EPOCH="$(source_epoch)" \
    "${NICE[@]}" "$NPM" run build 8>&- 9>&-) || die "client build failed (output above)"
  unlock_build
}

build_scanner() {
  lock_build scanner
  info "syncing scanner environment"
  (cd "$ROOT/scanner" && "$UV" sync --frozen --python /usr/bin/python3 8>&- 9>&-) || die "uv sync failed (output above)"
  unlock_build
}

build_edge() {
  lock_build edge
  info "building doxland-edge and the QA front"
  (cd "$ROOT/edge" && "$GO" build -trimpath -o bin/doxland-edge ./cmd/doxland-edge 8>&- 9>&-) || die "edge build failed (go output above)"
  (cd "$ROOT/edge" && "$GO" build -trimpath -o bin/doxland-qa-front ./cmd/doxland-qa-front 8>&- 9>&-) || die "front build failed (go output above)"
  unlock_build
}

go_module_build() {
  local module="$1" name
  shift
  [[ -f "$ROOT/$module/go.mod" ]] || die "$module/go.mod is missing; the $module module is not in this checkout yet"
  lock_build "$module"
  info "building $module ($*)"
  for name in "$@"; do
    (cd "$ROOT/$module" && GOFLAGS=-mod=readonly "${NICE[@]}" "$GO" build -trimpath -o "bin/$name" "./cmd/$name" 8>&- 9>&-) ||
      die "$module build failed (go output above)"
  done
  unlock_build
}

build_pay() { go_module_build pay doxland-pay doxland-pay-fakes; }
build_tgbot() { go_module_build tgbot doxland-tgbot doxland-tg-fakeapi; }
build_cards() { go_module_build cards doxland-cards; }

build_qa_tool() {
  local name="$1" bin="$ROOT/cli/bin/$1"
  if [[ -x "$bin" ]] && ! newer_than "$bin" "$ROOT/cli/tools/$name" "$ROOT/cli/go.mod" "$ROOT/cli/go.sum"; then
    return 0
  fi
  info "building the QA tool $name"
  (cd "$ROOT/cli" && GOFLAGS=-mod=readonly "${NICE[@]}" "$GO" build -trimpath -o "bin/$name" "./tools/$name" 8>&- 9>&-) ||
    die "$name build failed (go output above)"
}

build_sealpaste() {
  local bin="$ROOT/cli/bin/sealpaste"
  if [[ -x "$bin" ]] && ! newer_than "$bin" "$ROOT/cli/tools/sealpaste" "$ROOT/cli/internal/e2e" "$ROOT/cli/go.mod" "$ROOT/cli/go.sum"; then
    return 0
  fi
  info "building the QA paste sealing tool"
  (cd "$ROOT/cli" && GOFLAGS=-mod=readonly "${NICE[@]}" "$GO" build -trimpath -o bin/sealpaste ./tools/sealpaste 8>&- 9>&-) ||
    die "sealpaste build failed (go output above)"
}

build_keyd() {
  lock_build keyd
  local profile_flag=(--release)
  [[ "$CORE_PROFILE" == release ]] || profile_flag=()
  info "building doxland-keyd ($CORE_PROFILE)"
  (cd "$ROOT/core" && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" "${NICE[@]}" "$CARGO" build "${profile_flag[@]}" --locked -p doxland-keyd 8>&- 9>&-) ||
    die "keyd build failed (cargo output above)"
  unlock_build
}

scanner_venv_ok() {
  [[ -x "$SCANNER_PY" ]] && "$SCANNER_PY" -I -c 'import doxland_scanner' > /dev/null 2>&1
}

migrate_core() {
  need_data_stores
  [[ -x "$CORE_BIN" ]] || build_core
  info "migrating core schema"
  run_env "$QA/secrets/core.env" "$CORE_BIN" migrate >> "$QA/logs/core.log" 2>&1 || {
    log_tail core
    die "core migration failed; see $QA/logs/core.log"
  }
}

migrate_web() {
  need_data_stores
  web_deps_current || build_web
  info "migrating web schema"
  (cd "$ROOT/web" && run_env "$QA/secrets/web.env" "$PHP" artisan migrate --force --no-interaction) >> "$QA/logs/web.log" 2>&1 || {
    log_tail web
    die "web migration failed; see $QA/logs/web.log"
  }
}

migrate_go() {
  local name="$1" bin="$2" envfile="$3" log="$QA/logs/$1.log"
  pg_running || die "postgres is not running (stack.sh start postgres)"
  provision_postgres
  [[ -x "$bin" ]] || "build_$name"
  info "migrating $name schema"
  : >> "$log"
  chmod 600 "$log"
  run_env "$envfile" "$bin" migrate >> "$log" 2>&1 || {
    log_tail "$name"
    die "$name migration failed; see $log"
  }
}

migrate_pay() { migrate_go pay "$PAY_BIN" "$QA/secrets/pay-migrate.env"; }
migrate_tgbot() { migrate_go tgbot "$TGBOT_BIN" "$QA/secrets/tgbot-migrate.env"; }

provision_pay() {
  local pins
  [[ -x "$PAY_BIN" ]] || build_pay
  pins="$(env -i PATH=/usr/bin:/bin LANG=C.UTF-8 python3 -I "$DEV/pay/provision.py" apply "$PAY_BIN" "$QA/secrets/pay.env" "$PAY_ADDRESSES" "$HOME" 8>&- 9>&-)" ||
    die "QA receiving addresses and xpubs could not be provisioned (output above)"
  set_env_var "$QA/secrets/pay.env" DOXLAND_PAY_PINS "$pins" || return 1
  info "pinned the QA receiving addresses and xpubs in $QA/secrets/pay.env"
}

control_status() {
  local url="$1" token
  token="$(env_value "$QA/secrets/fakes.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
  [[ -n "$token" ]] || return 1
  printf 'Authorization: Bearer %s\n' "$token" |
    curl -s -o /dev/null -w '%{http_code}' --max-time "${2:-2}" -H @- "$url" 2> /dev/null || true
}

control_ok() {
  [[ "$(control_status "$1" "${2:-2}")" == 200 ]]
}

payfakes_ready() {
  port_in_use 21105 && port_in_use 21107 && control_ok http://127.0.0.1:21106/calls && control_ok http://127.0.0.1:21108/calls
}

tgfake_ready() {
  port_in_use 21115 && control_ok http://127.0.0.1:21116/calls
}

childsafety_control() {
  local method="$1" path="$2" token
  token="$(env_value "$QA/secrets/childsafety.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
  [[ -n "$token" ]] || return 1
  printf 'Authorization: Bearer %s\n' "$token" |
    curl -s -o /dev/null -w '%{http_code}' --max-time 2 -X "$method" -H @- "http://127.0.0.1:21123$path" 2> /dev/null || true
}

childsafety_ready() {
  port_in_use 21122 && [[ "$(childsafety_control GET /state)" == 200 ]]
}

media_ready() {
  [[ -S "$MEDIA_SOCKET" ]]
}

media_holds_network() {
  local pid fd link found=1
  for pid in $(pgrep -f -- "$MEDIA_BIN" 2> /dev/null); do
    for fd in /proc/"$pid"/fd/*; do
      link="$(readlink "$fd" 2> /dev/null)" || continue
      [[ "$link" =~ ^socket:\[([0-9]+)\]$ ]] || continue
      if awk -v i="${BASH_REMATCH[1]}" 'FNR > 1 && $10 == i { f = 1 } END { exit !f }' /proc/net/tcp /proc/net/tcp6 /proc/net/udp /proc/net/udp6 2> /dev/null; then
        found=0
      fi
    done
  done
  return "$found"
}

wait_until() {
  local name="$1" what="$2" deadline
  shift 2
  deadline=$((SECONDS + START_TIMEOUT))
  while ((SECONDS < deadline)); do
    "$@" && return 0
    proc_alive "$name" || fail_start "$name" "exited during start"
    sleep 0.2
  done
  fail_start "$name" "did not answer $what within ${START_TIMEOUT}s"
}

start_payfakes() {
  if proc_running payfakes; then
    info "payfakes already running"
    return 0
  fi
  rm -f "$(pidfile payfakes)"
  require_part_ports payfakes
  [[ -x "$PAYFAKES_BIN" ]] || build_pay
  launch payfakes "$ROOT/pay" "$QA/secrets/fakes.env" "$PAYFAKES_BIN"
  wait_until payfakes "its control API on 21106 and 21108" payfakes_ready
  info "payfakes started: chain 127.0.0.1:21105 (control 21106), prices 127.0.0.1:21107 (control 21108)"
}

start_tgfake() {
  if proc_running tgfake; then
    info "tgfake already running"
    return 0
  fi
  rm -f "$(pidfile tgfake)"
  require_part_ports tgfake
  [[ -x "$TGFAKE_BIN" ]] || build_tgbot
  launch tgfake "$ROOT/tgbot" "$QA/secrets/tgfake.env" "$TGFAKE_BIN"
  wait_until tgfake "its control API on 21116" tgfake_ready
  info "tgfake started: Bot API 127.0.0.1:21115 (control 21116)"
}

keyd_ctl() {
  "$KEYD_BIN" ctl --socket "$(keyd_socket admin)" "$@" 8>&- 9>&-
}

keyd_state() {
  local out
  out="$(keyd_ctl status --json 2> /dev/null)" || {
    printf 'unreachable'
    return 0
  }
  case "$out" in
    *'"state":"unsealed"'*) printf 'unsealed' ;;
    *) printf 'sealed' ;;
  esac
}

render_keyd_config() {
  mkdir -p "$QA/etc"
  printf 'env = "qa"\nmemory_lock = "best_effort"\n' > "$KEYD_CONFIG.new"
  chmod 600 "$KEYD_CONFIG.new"
  mv -f -- "$KEYD_CONFIG.new" "$KEYD_CONFIG"
}

init_keyring() {
  [[ -f "$KEYD_DIR/keyring.dxk" ]] && return 0
  [[ -e "$KEYD_UNSEAL" ]] && die "$KEYD_UNSEAL exists without a keyring in $KEYD_DIR; move it aside before a new keyring is created"
  info "creating the QA keyring (the passphrase goes to $KEYD_UNSEAL only)"
  local out
  out="$("$KEYD_BIN" init --keyring-dir "$KEYD_DIR" --passphrase --argon2-m 65536 --argon2-t 2 2>> "$QA/logs/keyd.log" 8>&- 9>&-)" ||
    die "keyd init failed; see $QA/logs/keyd.log"
  [[ "$out" =~ ^[A-Z2-7]{5}(-[A-Z2-7]{5}){4}$ ]] || die "keyd init printed something other than one passphrase; nothing was stored"
  (
    umask 077
    printf '%s\n' "$out" > "$KEYD_UNSEAL"
  )
}

unseal_keyd() {
  [[ -f "$KEYD_UNSEAL" ]] || die "$KEYD_UNSEAL is missing; the QA keyring cannot be unsealed"
  keyd_ctl unseal < "$KEYD_UNSEAL" >> "$QA/logs/keyd.log" 2>&1 || fail_start keyd "refused the QA passphrase"
}

start_keyd() {
  if proc_running keyd; then
    [[ "$(keyd_state)" == unsealed ]] || unseal_keyd
    info "keyd already running ($(keyd_state))"
    return 0
  fi
  rm -f "$(pidfile keyd)"
  [[ -x "$SOCKET_ACTIVATE" ]] || die "$SOCKET_ACTIVATE is missing (systemd); it hands keyd its sockets like doxland-keyd.socket"
  [[ -x "$KEYD_BIN" ]] || build_keyd
  mkdir -p "$KEYD_DIR" "$KEYD_RUN"
  chmod 700 "$KEYD_DIR" "$KEYD_RUN"
  : >> "$QA/logs/keyd.log"
  chmod 600 "$QA/logs/keyd.log"
  render_keyd_config
  init_keyring
  local p listen=() names=""
  for p in "${KEYD_PRINCIPALS[@]}"; do
    rm -f -- "$(keyd_socket "$p")"
    listen+=(-l "$(keyd_socket "$p")")
    names+="service-$p:"
  done
  rm -f -- "$(keyd_socket admin)"
  listen+=(-l "$(keyd_socket admin)")
  launch keyd "$KEYD_DIR" "$QA/secrets/admin.env" \
    "$SOCKET_ACTIVATE" "${listen[@]}" "--fdname=${names}admin" "$KEYD_BIN" serve --config "$KEYD_CONFIG" --keyring-dir "$KEYD_DIR"
  local deadline=$((SECONDS + START_TIMEOUT))
  until [[ "$(keyd_state)" != unreachable ]]; do
    proc_alive keyd || fail_start keyd "exited during start"
    ((SECONDS < deadline)) || fail_start keyd "did not answer on $(keyd_socket admin) within ${START_TIMEOUT}s"
    sleep 0.2
  done
  unseal_keyd
  [[ "$(keyd_state)" == unsealed ]] || fail_start keyd "is still sealed after the QA unseal"
  info "keyd started and unsealed (sockets in $KEYD_RUN; QA only: unsealed from $KEYD_UNSEAL)"
}

start_media() {
  if proc_running media; then
    info "media worker already running"
    return 0
  fi
  rm -f "$(pidfile media)" "$MEDIA_SOCKET"
  [[ -x "$MEDIA_BIN" ]] || build_media
  : > "$QA/etc/media.env"
  chmod 600 "$QA/etc/media.env"
  launch media "$QA/run" "$QA/etc/media.env" "$MEDIA_BIN" --listen "$MEDIA_SOCKET"
  wait_until media "its socket $MEDIA_SOCKET" media_ready
  chmod 600 "$MEDIA_SOCKET"
  info "media worker listening on $MEDIA_SOCKET (one sandboxed child per photo, at most 2 at once)"
}

start_childsafety() {
  if proc_running childsafety; then
    info "childsafety already running"
    return 0
  fi
  rm -f "$(pidfile childsafety)"
  require_part_ports childsafety
  scanner_venv_ok || build_scanner
  launch childsafety "$ROOT/scanner" "$QA/secrets/childsafety.env" "$SCANNER_PY" -I -m doxland_scanner.childsafety_fake
  wait_until childsafety "its control API on 21123" childsafety_ready
  info "childsafety fake started: adapter 127.0.0.1:21122 (control 21123), test hashes in $CHILD_SAFETY_HASHES"
}

start_cards() {
  if proc_running cards; then
    info "cards already running"
    return 0
  fi
  rm -f "$(pidfile cards)"
  require_part_ports cards
  [[ -x "$CARDS_BIN" ]] || build_cards
  launch cards "$ROOT/cards" "$QA/secrets/cards.env" "$CARDS_BIN"
  wait_http cards "http://127.0.0.1:21121/healthz"
  info "cards started on 127.0.0.1:21120 (cards), 21121 (metrics)"
}

start_pay() {
  if proc_running pay; then
    info "pay already running"
    return 0
  fi
  rm -f "$(pidfile pay)"
  require_part_ports pay
  migrate_pay
  provision_pay || true
  launch pay "$ROOT/pay" "$QA/secrets/pay.env" "$PAY_BIN"
  wait_http pay "http://127.0.0.1:21101/healthz"
  info "pay started on 127.0.0.1:21100 (internal), 21101 (metrics)"
}

start_tgbot() {
  if proc_running tgbot; then
    info "tgbot already running"
    return 0
  fi
  rm -f "$(pidfile tgbot)"
  require_part_ports tgbot
  proc_running tgfake || die "tgfake is not running (stack.sh start tgfake); tgbot calls getMe at startup"
  migrate_tgbot
  launch tgbot "$ROOT/tgbot" "$QA/secrets/tgbot.env" "$TGBOT_BIN"
  wait_http tgbot "http://127.0.0.1:21112/healthz"
  info "tgbot started on 127.0.0.1:21110 (internal), 21112 (metrics), polling the fake Bot API"
}

start_core() {
  if proc_running core; then
    info "core already running"
    return 0
  fi
  rm -f "$(pidfile core)"
  require_free_ports core 21090 21091 21092
  migrate_core
  launch core "$ROOT/core" "$QA/secrets/core.env" "$CORE_BIN"
  wait_http core "http://127.0.0.1:21092/healthz"
  info "core started on 127.0.0.1:21090 (public), 21091 (internal), 21092 (metrics)"
}

start_web() {
  if proc_running web; then
    info "web already running"
    return 0
  fi
  rm -f "$(pidfile web)"
  require_free_ports web 21081
  client_built || build_client
  migrate_web
  launch web "$ROOT/web/public" "$QA/secrets/web.env" \
    env PHP_CLI_SERVER_WORKERS="$WEB_WORKERS" "$PHP" -q -d memory_limit=256M -d max_execution_time=30 \
    -S 127.0.0.1:21081 -t "$ROOT/web/public" "$WEB_ROUTER"
  wait_http web "http://127.0.0.1:21081/up"
  info "web started on 127.0.0.1:21081 ($WEB_WORKERS workers)"
}

valkey_answers_web() {
  local password
  password="$(env_value "$QA/secrets/web.env" REDIS_PASSWORD)" || return 1
  [[ "$(REDISCLI_AUTH="$password" "$QA/bin/valkey-cli" --no-auth-warning --user web -h 127.0.0.1 -p "$VK_PORT" ping 2> /dev/null)" == PONG ]]
}

wait_valkey_for_web() {
  local deadline=$((SECONDS + START_TIMEOUT))
  until valkey_answers_web; do
    ((SECONDS < deadline)) || die "valkey does not answer an authenticated PING as user web within ${START_TIMEOUT}s (stack.sh doctor)"
    sleep 0.2
  done
}

start_worker() {
  if proc_running worker; then
    info "worker already running"
    return 0
  fi
  rm -f "$(pidfile worker)"
  vk_running || die "valkey is not running (stack.sh start valkey)"
  wait_valkey_for_web
  web_deps_current || build_web
  local log_start
  log_start=$(($(stat -c %s "$QA/logs/worker.log" 2> /dev/null || printf 0) + 1))
  launch worker "$ROOT/web" "$QA/secrets/web.env" \
    bash "$DEV/supervise.sh" 3 "$PHP" -d memory_limit=256M artisan queue:work redis --sleep=3 --tries=1 --memory=192 --no-interaction
  wait_stable worker 3
  if tail -c "+$log_start" "$QA/logs/worker.log" | grep -qF '"msg":"supervised process exited"'; then
    fail_start worker "exited during start"
  fi
  info "queue worker started (restarted 3 s after any exit, like the production unit)"
}

start_scheduler() {
  if proc_running scheduler; then
    info "scheduler already running"
    return 0
  fi
  rm -f "$(pidfile scheduler)"
  web_deps_current || build_web
  launch scheduler "$ROOT/web" "$QA/secrets/web.env" "$PHP" -d memory_limit=256M artisan schedule:work --no-interaction
  wait_stable scheduler 3
  info "scheduler started"
}

start_scanner() {
  if proc_running scanner; then
    info "scanner already running"
    return 0
  fi
  rm -f "$(pidfile scanner)"
  require_free_ports scanner 21095
  scanner_venv_ok || build_scanner
  scanner_venv_ok || die "the scanner environment is unusable even after uv sync; delete $ROOT/scanner/.venv and run stack.sh build scanner"
  launch scanner "$ROOT/scanner" "$QA/secrets/scanner.env" "$SCANNER_PY" -I -m doxland_scanner
  wait_http scanner "http://127.0.0.1:21095/healthz"
  info "scanner started (health on 127.0.0.1:21095)"
}

start_edge() {
  if proc_running edge; then
    info "edge already running"
    return 0
  fi
  rm -f "$(pidfile edge)"
  require_free_ports edge 21080 21083
  [[ -x "$EDGE_BIN" ]] || build_edge
  launch edge "$ROOT/edge" "$QA/secrets/edge.env" "$EDGE_BIN"
  wait_http edge "http://127.0.0.1:21080/healthz"
  info "edge started on 127.0.0.1:21080 (metrics 127.0.0.1:21083)"
}

WEB_PROD_OVERRIDES=(
  APP_ENV=production
  APP_DEBUG=false
  "APP_URL=https://$PROD_HOST"
  SESSION_SECURE_COOKIE=true
  LOG_LEVEL=info
  LOG_CHANNEL=stderr
  DOXLAND_TRUSTED_PROXIES=127.0.0.1
  DOXLAND_WEB_ADDR=127.0.0.1:21086
  "APP_CONFIG_CACHE=$WEB_PROD_CACHE/config.php"
  "APP_ROUTES_CACHE=$WEB_PROD_CACHE/routes-v7.php"
  "APP_EVENTS_CACHE=$WEB_PROD_CACHE/events.php"
  "APP_SERVICES_CACHE=$WEB_PROD_CACHE/services.php"
  "APP_PACKAGES_CACHE=$WEB_PROD_CACHE/packages.php"
  "VIEW_COMPILED_PATH=$WEB_PROD_VIEWS"
)

derived_env() {
  local src="$1" dst="$2" tmp line name over
  shift 2
  [[ -f "$src" ]] || die "missing $src (stack.sh start generates it)"
  tmp="$(mktemp "$dst.XXXXXX")"
  {
    while IFS= read -r line || [[ -n "$line" ]]; do
      name="${line%%=*}"
      for over in "$@"; do
        [[ "${over%%=*}" == "$name" ]] && continue 2
      done
      printf '%s\n' "$line"
    done < "$src"
    printf '%s\n' "$@"
  } > "$tmp"
  chmod 600 "$tmp"
  mv -f -- "$tmp" "$dst"
}

write_prod_envs() {
  local s="$QA/secrets"
  derived_env "$s/web.env" "$s/web-prod.env" "${WEB_PROD_OVERRIDES[@]}"
  derived_env "$s/edge.env" "$s/edge-prod.env" \
    DOXLAND_EDGE_ADDR=127.0.0.1:21087 DOXLAND_EDGE_METRICS_ADDR=127.0.0.1:21088 "DOXLAND_EDGE_PUBLIC_HOST=$PROD_HOST" \
    DOXLAND_EDGE_PUBLIC_SCHEME=https DOXLAND_EDGE_HSTS=true DOXLAND_EDGE_WEB_UPSTREAM=http://127.0.0.1:21086 \
    DOXLAND_EDGE_TRUSTED_PROXIES=127.0.0.1/32
  printf '%s\n' DOXLAND_ENV=qa "DOXLAND_FRONT_ADDR=127.0.0.1:$FRONT_PORT" "DOXLAND_FRONT_CERT=$FRONT_CERT" \
    "DOXLAND_FRONT_KEY=$FRONT_KEY" "DOXLAND_FRONT_DOMAIN=$FRONT_DOMAIN" DOXLAND_FRONT_UPSTREAM=http://127.0.0.1:21087 > "$s/.front.env.new"
  chmod 600 "$s/.front.env.new"
  mv -f -- "$s/.front.env.new" "$s/front.env"
}

front_spki() {
  openssl x509 -in "$FRONT_CERT" -pubkey -noout 2> /dev/null | openssl pkey -pubin -outform der 2> /dev/null |
    openssl dgst -sha256 -binary | base64
}

ensure_front_cert() {
  if [[ -f "$FRONT_CERT" && -f "$FRONT_KEY" ]] && openssl x509 -in "$FRONT_CERT" -noout -checkend 86400 > /dev/null 2>&1; then
    return 0
  fi
  info "generating the QA front certificate for $FRONT_DOMAIN in $QA/etc (mode 0600, never committed)"
  mkdir -p "$QA/etc"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 397 -subj "/CN=$FRONT_DOMAIN" \
    -addext "subjectAltName=DNS:$FRONT_DOMAIN,DNS:www.$FRONT_DOMAIN" -keyout "$FRONT_KEY.new" -out "$FRONT_CERT.new" 2> /dev/null ||
    die "openssl could not create the QA front certificate"
  chmod 600 "$FRONT_KEY.new" "$FRONT_CERT.new"
  mv -f -- "$FRONT_KEY.new" "$FRONT_KEY"
  mv -f -- "$FRONT_CERT.new" "$FRONT_CERT"
}

build_web_prod_caches() {
  info "building the production caches of web-prod (config, routes, views, events) in $WEB_PROD_CACHE"
  rm -rf -- "$WEB_PROD_CACHE" "$WEB_PROD_VIEWS"
  install -d -m 0700 "$WEB_PROD_CACHE" "$WEB_PROD_VIEWS"
  : > "$QA/logs/web-prod-cache.log"
  chmod 600 "$QA/logs/web-prod-cache.log"
  local cmd
  for cmd in config:cache route:cache view:cache event:cache; do
    (cd "$ROOT/web" && run_env "$QA/secrets/web-prod.env" "$PHP" -d memory_limit=512M artisan "$cmd" --no-interaction --no-ansi) \
      >> "$QA/logs/web-prod-cache.log" 2>&1 || {
      log_tail web-prod-cache
      die "php artisan $cmd failed for web-prod (see $QA/logs/web-prod-cache.log)"
    }
  done
}

prod_php_flags() {
  local line key value
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ "$line" =~ ^[[:space:]]*([a-z_.]+)[[:space:]]*=[[:space:]]*(.*[^[:space:]])[[:space:]]*$ ]] || continue
    key="${BASH_REMATCH[1]}"
    value="${BASH_REMATCH[2]}"
    value="${value#\"}"
    value="${value%\"}"
    printf -- '-d\n%s=%s\n' "$key" "$value"
  done < "$ROOT/infra/prod/php/doxland-web.ini"
}

start_web_prod() {
  if proc_running web-prod; then
    info "web-prod already running"
    return 0
  fi
  rm -f "$(pidfile web-prod)"
  require_part_ports web-prod
  client_built || build_client
  web_deps_current || build_web
  migrate_web
  install -d -m 0700 "$PROD_DIR"
  write_prod_envs
  build_web_prod_caches
  local flags=()
  mapfile -t flags < <(prod_php_flags)
  [[ ${#flags[@]} -gt 20 ]] || die "infra/prod/php/doxland-web.ini yielded too few settings for web-prod"
  launch web-prod "$PROD_DIR" "$QA/secrets/web-prod.env" \
    env PHP_CLI_SERVER_WORKERS="$WEB_WORKERS" "$PHP" -q "${flags[@]}" -S 127.0.0.1:21086 -t "$ROOT/web/public" "$WEB_ROUTER"
  wait_http web-prod "http://127.0.0.1:21086/up"
  info "web-prod started on 127.0.0.1:21086 (production environment with cached config, routes, views and events; restart web-prod after code changes)"
}

start_edge_prod() {
  if proc_running edge-prod; then
    info "edge-prod already running"
    return 0
  fi
  rm -f "$(pidfile edge-prod)"
  require_part_ports edge-prod
  [[ -x "$EDGE_BIN" ]] || build_edge
  install -d -m 0700 "$PROD_DIR"
  write_prod_envs
  launch edge-prod "$PROD_DIR" "$QA/secrets/edge-prod.env" "$EDGE_BIN"
  wait_http edge-prod "http://127.0.0.1:21087/healthz"
  info "edge-prod started on 127.0.0.1:21087 (metrics 21088) for https://$PROD_HOST"
}

start_front() {
  if proc_running front; then
    info "front already running"
    return 0
  fi
  rm -f "$(pidfile front)"
  require_part_ports front
  [[ -x "$FRONT_BIN" ]] || build_edge
  install -d -m 0700 "$PROD_DIR"
  ensure_front_cert
  write_prod_envs
  launch front "$PROD_DIR" "$QA/secrets/front.env" "$FRONT_BIN"
  wait_http front "https://$PROD_HOST/healthz"
  info "front started on https://$PROD_HOST with the production Apache rules"
  info "browsers: profiles ~/snap/chromium/common/doxland-prod-* only, with --ignore-certificate-errors-spki-list=$(front_spki)"
}

stop_web_prod() { stop_proc web-prod; }
stop_edge_prod() { stop_proc edge-prod; }
stop_front() { stop_proc front; }

stop_core() { stop_proc core; }
stop_web() { stop_proc web; }
stop_worker() { stop_proc worker; }
stop_scheduler() { stop_proc scheduler; }
stop_scanner() { stop_proc scanner; }
stop_edge() { stop_proc edge; }
stop_pay() { stop_proc pay; }
stop_payfakes() { stop_proc payfakes; }
stop_tgbot() { stop_proc tgbot; }
stop_keyd() { stop_proc keyd; }
stop_cards() { stop_proc cards; }
stop_tgfake() { stop_proc tgfake; }
stop_childsafety() { stop_proc childsafety; }

stop_media() {
  stop_proc media
  rm -f "$MEDIA_SOCKET"
}

status_line() {
  local name="$1" where="$2" live="$3" ready="${4:-}"
  if ! proc_running "$name"; then
    if [[ -n "$(orphans "$name")" ]]; then
      printf '%-10s stray %-34s running without a pid file (stack.sh stop %s)\n' "$name" "$where" "$name"
    else
      printf '%-10s down\n' "$name"
    fi
    return 1
  fi
  if [[ -n "$live" ]] && ! http_ok "$live"; then
    printf '%-10s up    %-34s not answering\n' "$name" "$where"
    return 1
  fi
  if [[ -n "$ready" ]] && ! http_ok "$ready" 3; then
    printf '%-10s up    %-34s not ready\n' "$name" "$where"
    return 1
  fi
  printf '%-10s up    %-34s ready\n' "$name" "$where"
}

status_core() { status_line core "127.0.0.1:21090 21091 21092" "http://127.0.0.1:21092/healthz" "http://127.0.0.1:21092/readyz"; }
status_web() { status_line web "127.0.0.1:21081" "http://127.0.0.1:21081/up"; }
status_worker() { status_line worker "queue redis" ""; }
status_scheduler() { status_line scheduler "schedule:work" ""; }
status_scanner() { status_line scanner "127.0.0.1:21095" "http://127.0.0.1:21095/healthz" "http://127.0.0.1:21095/readyz"; }
status_edge() { status_line edge "127.0.0.1:21080 (metrics 21083)" "http://127.0.0.1:21080/healthz" "http://127.0.0.1:21080/readyz"; }
status_pay() { status_line pay "127.0.0.1:21100 (metrics 21101)" "http://127.0.0.1:21101/healthz" "http://127.0.0.1:21101/readyz"; }
status_tgbot() { status_line tgbot "127.0.0.1:21110 (metrics 21112)" "http://127.0.0.1:21112/healthz" "http://127.0.0.1:21112/readyz"; }
status_cards() { status_line cards "127.0.0.1:21120 (metrics 21121)" "http://127.0.0.1:21121/healthz" "http://127.0.0.1:21121/readyz"; }
status_web_prod() { status_line web-prod "127.0.0.1:21086" "http://127.0.0.1:21086/up"; }
status_edge_prod() { status_line edge-prod "127.0.0.1:21087 (metrics 21088)" "http://127.0.0.1:21087/healthz" "http://127.0.0.1:21087/readyz"; }
status_front() { status_line front "https://$PROD_HOST" "https://$PROD_HOST/healthz"; }

status_keyd() {
  if ! proc_running keyd; then
    printf '%-10s %-5s %s\n' keyd down "$KEYD_RUN"
    return 0
  fi
  printf '%-10s %-5s %-34s %s\n' keyd up "$KEYD_RUN" "$(keyd_state)"
}

status_fake() {
  local name="$1" where="$2" check="$3"
  if ! proc_running "$name"; then
    if [[ -n "$(orphans "$name")" ]]; then
      printf '%-10s stray %-34s running without a pid file (stack.sh stop %s)\n' "$name" "$where" "$name"
    else
      printf '%-10s down\n' "$name"
    fi
    return 1
  fi
  if ! "$check"; then
    printf '%-10s up    %-34s control API not answering\n' "$name" "$where"
    return 1
  fi
  printf '%-10s up    %-34s ready\n' "$name" "$where"
}

status_payfakes() { status_fake payfakes "127.0.0.1:21105 21107 (control 21106 21108)" payfakes_ready; }
status_tgfake() { status_fake tgfake "127.0.0.1:21115 (control 21116)" tgfake_ready; }
status_childsafety() { status_fake childsafety "127.0.0.1:21122 (control 21123)" childsafety_ready; }

status_media() {
  if ! proc_running media; then
    printf '%-10s down\n' media
    return 1
  fi
  if ! media_ready; then
    printf '%-10s up    %-34s socket missing\n' media "$MEDIA_SOCKET"
    return 1
  fi
  printf '%-10s up    %-34s ready\n' media "$MEDIA_SOCKET"
}

select_from() {
  local -n known_parts="$1"
  shift
  if [[ $# -eq 0 ]]; then
    printf '%s\n' "${known_parts[@]}"
    return 0
  fi
  local p k found
  for p in "$@"; do
    found=0
    for k in "${known_parts[@]}"; do [[ "$k" == "$p" ]] && found=1; done
    [[ $found -eq 1 ]] || die "unknown part: $p (known: ${known_parts[*]})"
    printf '%s\n' "$p"
  done
}

ordered() {
  local -n known_parts="$1"
  shift
  local k p
  for k in "${known_parts[@]}"; do
    for p in "$@"; do
      if [[ "$k" == "$p" ]]; then
        printf '%s\n' "$k"
        break
      fi
    done
  done
}

SELECTED=()

resolve() {
  local table="$1" list
  shift
  list=$(select_from "$table" "$@") || exit 1
  local names=()
  mapfile -t names <<< "$list"
  mapfile -t SELECTED < <(ordered "$table" "${names[@]}")
}

part_module() {
  case "$1" in
    pay | payfakes) printf 'pay' ;;
    tgbot | tgfake) printf 'tgbot' ;;
    cards) printf 'cards' ;;
  esac
}

module_present() {
  [[ -f "$ROOT/$1/go.mod" ]]
}

drop_absent_modules() {
  local p m kept=()
  for p in "${SELECTED[@]}"; do
    m="$(part_module "$p")"
    if [[ -n "$m" ]] && ! module_present "$m"; then
      warn "skipping $p: the $m module is not in this checkout"
      continue
    fi
    kept+=("$p")
  done
  SELECTED=("${kept[@]}")
}

part_fn() {
  printf '%s_%s' "$1" "${2//-/_}"
}

cmd_start() {
  ensure_dirs
  lock_stack
  ensure_secrets
  [[ -z "${DOXLAND_QA_PUBLIC_HOST:-}" ]] || apply_public_host "$DOXLAND_QA_PUBLIC_HOST"
  if [[ $# -eq 0 ]]; then
    resolve DEV_PARTS
    drop_absent_modules
  else
    resolve PARTS "$@"
  fi
  local p
  for p in "${SELECTED[@]}"; do "$(part_fn start "$p")"; done
}

cmd_stop() {
  resolve PARTS "$@"
  lock_stack
  local i
  for ((i = ${#SELECTED[@]} - 1; i >= 0; i--)); do "$(part_fn stop "${SELECTED[i]}")"; done
}

cmd_status() {
  local p rc=0 extra=()
  if [[ $# -eq 0 ]]; then
    for p in "${PROD_PARTS[@]}"; do
      if proc_alive "$p" || [[ -n "$(orphans "$p")" ]]; then extra+=("$p"); fi
    done
    resolve PARTS "${DEV_PARTS[@]}" "${extra[@]}"
    drop_absent_modules 2> /dev/null
  else
    resolve PARTS "$@"
  fi
  for p in "${SELECTED[@]}"; do "$(part_fn status "$p")" || rc=1; done
  return $rc
}

cmd_restart() {
  cmd_stop "$@"
  cmd_start "$@"
}

ready_url() {
  case "$1" in
    core) printf 'http://127.0.0.1:21092/readyz' ;;
    web) printf 'http://127.0.0.1:21081/up' ;;
    scanner) printf 'http://127.0.0.1:21095/readyz' ;;
    edge) printf 'http://127.0.0.1:21080/readyz' ;;
    pay) printf 'http://127.0.0.1:21101/readyz' ;;
    tgbot) printf 'http://127.0.0.1:21112/readyz' ;;
    cards) printf 'http://127.0.0.1:21121/readyz' ;;
    web-prod) printf 'http://127.0.0.1:21086/up' ;;
    edge-prod) printf 'http://127.0.0.1:21087/readyz' ;;
    front) printf 'https://%s/healthz' "$PROD_HOST" ;;
  esac
}

part_ready() {
  local url
  case "$1" in
    postgres) pg_running && "$PG_BIN/pg_isready" -q -h "$QA/run" -p "$PG_PORT" ;;
    valkey) vk_running && vk_ping ;;
    worker | scheduler) proc_running "$1" ;;
    payfakes) proc_running payfakes && payfakes_ready ;;
    tgfake) proc_running tgfake && tgfake_ready ;;
    childsafety) proc_running childsafety && childsafety_ready ;;
    media) proc_running media && media_ready ;;
    keyd) proc_running keyd && [[ "$(keyd_state)" == unsealed ]] ;;
    *)
      url="$(ready_url "$1")"
      proc_running "$1" && http_ok "$url" 3
      ;;
  esac
}

cmd_wait() {
  local seconds="$START_TIMEOUT"
  if [[ "${1:-}" == --timeout ]]; then
    [[ "${2:-}" =~ ^[0-9]{1,4}$ && "${2:-}" -ge 1 ]] || die "wait: --timeout needs a number of seconds"
    seconds="$2"
    shift 2
  fi
  if [[ $# -eq 0 ]]; then
    resolve DEV_PARTS
    drop_absent_modules
  else
    resolve PARTS "$@"
  fi
  local deadline=$((SECONDS + seconds)) p pending
  while :; do
    pending=()
    for p in "${SELECTED[@]}"; do part_ready "$p" || pending+=("$p"); done
    [[ ${#pending[@]} -eq 0 ]] && {
      info "ready: ${SELECTED[*]}"
      return 0
    }
    if ((SECONDS >= deadline)); then
      printf 'stack: not ready after %ss: %s\n' "$seconds" "${pending[*]}" >&2
      for p in "${pending[@]}"; do [[ -f "$QA/logs/$p.log" ]] && log_tail "$p"; done
      return 1
    fi
    sleep 0.5
  done
}

cmd_build() {
  ensure_dirs
  resolve BUILDS "$@"
  [[ $# -gt 0 ]] || drop_absent_modules
  local b
  for b in "${SELECTED[@]}"; do
    case "$b" in
      web) build_web force ;;
      *) "build_$b" ;;
    esac
  done
}

cmd_migrate() {
  ensure_dirs
  lock_stack
  local targets=("$@") t
  if [[ ${#targets[@]} -eq 0 ]]; then
    targets=(core web)
    for t in pay tgbot; do
      if module_present "$t"; then targets+=("$t"); fi
    done
  fi
  for t in "${targets[@]}"; do
    case "$t" in
      core) migrate_core ;;
      web) migrate_web ;;
      pay) migrate_pay ;;
      tgbot) migrate_tgbot ;;
      *) die "migrate: unknown target $t (core, web, pay, tgbot)" ;;
    esac
  done
}

cmd_pay_admin() {
  [[ $# -gt 0 ]] || die "pay-admin: give a doxland-pay operator command, for example stack.sh pay-admin status"
  case "$1" in
    migrate | serve | vectors) die "pay-admin runs operator commands only (stack.sh migrate pay starts migrations)" ;;
  esac
  [[ -x "$PAY_BIN" ]] || die "doxland-pay is not built (stack.sh build pay)"
  run_env "$QA/secrets/pay.env" "$PAY_BIN" "$@"
}

cmd_keyd_ctl() {
  [[ $# -gt 0 ]] || die "keyd-ctl: give a doxland-keyd ctl command, for example stack.sh keyd-ctl status"
  [[ -x "$KEYD_BIN" ]] || die "doxland-keyd is not built (stack.sh build keyd)"
  case "$1" in
    unseal)
      [[ $# -eq 1 ]] || die "keyd-ctl unseal takes no arguments in QA; it reads $KEYD_UNSEAL"
      keyd_ctl unseal < "$KEYD_UNSEAL"
      ;;
    rekey-root) die "keyd-ctl: rekey-root prints new unseal material; run doxland-keyd ctl --socket $(keyd_socket admin) rekey-root by hand and store its output yourself" ;;
    *) keyd_ctl "$@" ;;
  esac
}

cmd_reset() {
  [[ "${1:-}" == "--yes" ]] || die "reset wipes all QA data (databases, valkey, blobs, seeded accounts and their seed browser profiles); run: stack.sh reset --yes"
  cmd_stop
  rm -rf "$(pg_data)"
  find "$QA/valkey" -mindepth 1 -delete
  find "$QA/blobs" -mindepth 1 -delete
  rm -f "$QA/secrets/admin.txt" "$QA/run/seed-accounts.json"
  rm -rf "$HOME/snap/chromium/common/doxland-seed"
  info "QA data wiped; secrets kept"
  cmd_start
}

cmd_logs() {
  local follow=0 lines="${LINES_N:-}"
  if [[ "${1:-}" == "-f" ]]; then
    follow=1
    shift
  fi
  [[ -z "$lines" || "$lines" =~ ^[1-9][0-9]{0,5}$ ]] || die "LINES_N must be a positive number"
  resolve PARTS "$@"
  local p
  if [[ $follow -eq 1 ]]; then
    local files=()
    for p in "${SELECTED[@]}"; do files+=("$QA/logs/$p.log"); done
    exec tail -n "${lines:-20}" -F "${files[@]}"
  fi
  for p in "${SELECTED[@]}"; do
    printf '==> %s <==\n' "$p"
    [[ -f "$QA/logs/$p.log" ]] && tail -n "${lines:-100}" "$QA/logs/$p.log"
  done
  return 0
}

clean_exec() {
  local prefix="$1" name
  shift
  while IFS= read -r name; do
    case "$name" in
      HOME | "$prefix"*) ;;
      *) unset "$name" 2> /dev/null || true ;;
    esac
  done < <(compgen -e)
  export PATH="$SAFE_PATH" LANG=C.UTF-8 LC_ALL=C.UTF-8 TZ=UTC
  exec "$@" 8>&- 9>&-
}

pay_ready() {
  module_present pay && proc_running pay && http_ok "http://127.0.0.1:21101/readyz" 3
}

cmd_seed() {
  ensure_dirs
  lock_stack
  if ! proc_running core || ! http_ok "http://127.0.0.1:21092/readyz" 3; then
    die "core must be running and ready (stack.sh start)"
  fi
  web_deps_current || die "web dependencies missing (stack.sh build web)"
  migrate_web
  local with_pay=0
  if pay_ready; then
    with_pay=1
    if provision_pay; then
      info "restarting pay with the new pins"
      stop_proc pay
      start_pay
    fi
  else
    warn "pay is not running; ranks are not seeded (stack.sh start payfakes pay, then seed again)"
  fi
  build_sealpaste
  info "seeding accounts"
  local users
  users=$(cd "$ROOT/web" && run_env "$QA/secrets/web.env" "$PHP" "$DEV/seed/accounts.php" "$ROOT/web" "$QA/secrets/admin.txt") ||
    die "account seeding failed"
  chmod 600 "$QA/secrets/admin.txt"
  printf '%s\n' "$users" > "$QA/run/seed-accounts.json"
  info "seeding ranks, pastes, comments, reports, pins and scanner flags"
  printf '%s' "$users" | (
    load_env "$QA/secrets/web.env"
    export DOXLAND_SEED_WEB_KEY_ID="$INTERNAL_HMAC_KEY_ID" DOXLAND_SEED_WEB_KEY="$INTERNAL_HMAC_KEY"
    if [[ $with_pay -eq 1 ]]; then
      export DOXLAND_SEED_PAY_URL=http://127.0.0.1:21100
      export DOXLAND_SEED_PAY_KEY_ID="$DOXLAND_PAY_HMAC_KEY_ID" DOXLAND_SEED_PAY_KEY="$DOXLAND_PAY_HMAC_KEY"
    fi
    load_env "$QA/secrets/scanner.env"
    export DOXLAND_SEED_SCANNER_KEY_ID="$INTERNAL_HMAC_KEY_ID" DOXLAND_SEED_SCANNER_KEY="$INTERNAL_HMAC_KEY"
    export DOXLAND_SEED_CORE_URL=http://127.0.0.1:21091 DOXLAND_SEED_CREDENTIALS_FILE="$QA/secrets/admin.txt"
    export DOXLAND_SEED_SEAL_TOOL="$ROOT/cli/bin/sealpaste"
    clean_exec DOXLAND_SEED_ python3 -I "$DEV/seed/content.py"
  ) || die "content seeding failed"
  seed_social
  info "seeded; credentials are in $QA/secrets/admin.txt (mode 600)"
}

seed_social() {
  if [[ ! -x /snap/bin/chromium ]] || ! command -v node > /dev/null; then
    warn "chromium or node missing; messages, crews and groups are not seeded"
    return 0
  fi
  if [[ ! -f "$ROOT/web/public/build/manifest.json" ]] || ! proc_running edge; then
    warn "the client build or the edge is missing; messages, crews and groups are not seeded (stack.sh build client, start edge)"
    return 0
  fi
  info "seeding messages, crews and groups through the site's own client (headless chromium)"
  (DOXLAND_SEED_CREDENTIALS_FILE="$QA/secrets/admin.txt" clean_exec DOXLAND_SEED_ node "$DEV/seed/social.mjs") || warn "messages, crews and groups were not fully seeded (the line above names the step); the rest of the seed is complete"
}

durability_now() {
  local fsync sync fpw save
  fsync="$(pg_setting fsync || true)"
  sync="$(pg_setting synchronous_commit || true)"
  fpw="$(pg_setting full_page_writes || true)"
  save="$(vk_cli config get save 2> /dev/null | tail -n 1 || true)"
  if [[ "$fsync" == on && "$sync" == on && "$fpw" == on && -n "$save" ]]; then
    printf 'prod'
  elif [[ "$fsync" == off && "$sync" == off && "$fpw" == off && -z "$save" ]]; then
    printf 'dev'
  else
    printf 'mixed'
  fi
}

cmd_durability() {
  local mode="${1:-}"
  case "$mode" in
    prod | dev) ;;
    "")
      need_data_stores
      printf '%s\n' "$(durability_now)"
      return 0
      ;;
    *) die "durability: prod or dev (stack.sh durability [prod|dev])" ;;
  esac
  ensure_dirs
  lock_stack
  need_data_stores
  local sql=() vk=()
  if [[ "$mode" == prod ]]; then
    sql=(-c "ALTER SYSTEM SET fsync = on" -c "ALTER SYSTEM SET synchronous_commit = on" -c "ALTER SYSTEM SET full_page_writes = on")
    vk=(save "3600 1" appendonly yes appendfsync everysec no-appendfsync-on-rewrite yes)
  else
    sql=(-c "ALTER SYSTEM RESET fsync" -c "ALTER SYSTEM RESET synchronous_commit" -c "ALTER SYSTEM RESET full_page_writes")
    vk=(save "" appendonly yes appendfsync everysec no-appendfsync-on-rewrite no)
  fi
  pg_admin_psql -d doxland "${sql[@]}" -c "SELECT pg_reload_conf()" > /dev/null || die "postgres refused the durability settings"
  [[ "$(vk_cli config set "${vk[@]}" 2>&1)" == OK ]] || die "valkey refused the durability settings"
  local deadline=$((SECONDS + 10))
  until [[ "$(durability_now)" == "$mode" ]]; do
    ((SECONDS < deadline)) || die "the durability settings did not take effect (stack.sh durability shows the state)"
    sleep 0.2
  done
  printf '%s %s\n' "$mode" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$DURABILITY_STATE"
  if [[ "$mode" == prod ]]; then
    warn "durability prod: PostgreSQL fsync, synchronous_commit and full_page_writes on, Valkey snapshots hourly; this slows every agent, so announce the window in your notes and run stack.sh durability dev afterwards"
  else
    info "durability dev: PostgreSQL and Valkey are back to the QA settings"
  fi
}

cmd_smoke() {
  local seeded=0
  [[ -f "$QA/secrets/admin.txt" ]] && seeded=1
  export DOXLAND_SMOKE_SEEDED="$seeded"
  [[ -f "$QA/run/seed-accounts.json" ]] && export DOXLAND_SMOKE_ACCOUNTS="$QA/run/seed-accounts.json"
  if [[ -f "$QA/secrets/pay.env" ]]; then
    export DOXLAND_SMOKE_CORE_KEY_ID DOXLAND_SMOKE_CORE_KEY DOXLAND_SMOKE_PAY_KEY_ID DOXLAND_SMOKE_PAY_KEY DOXLAND_SMOKE_CONTROL_TOKEN \
      DOXLAND_SMOKE_ANNOUNCER_KEY_ID DOXLAND_SMOKE_ANNOUNCER_KEY
    DOXLAND_SMOKE_ANNOUNCER_KEY_ID="$(env_value "$QA/secrets/tgbot.env" DOXLAND_TG_CORE_HMAC_KEY_ID || true)"
    DOXLAND_SMOKE_ANNOUNCER_KEY="$(env_value "$QA/secrets/tgbot.env" DOXLAND_TG_CORE_HMAC_KEY || true)"
    DOXLAND_SMOKE_CORE_KEY_ID="$(env_value "$QA/secrets/web.env" INTERNAL_HMAC_KEY_ID || true)"
    DOXLAND_SMOKE_CORE_KEY="$(env_value "$QA/secrets/web.env" INTERNAL_HMAC_KEY || true)"
    DOXLAND_SMOKE_PAY_KEY_ID="$(env_value "$QA/secrets/web.env" DOXLAND_PAY_HMAC_KEY_ID || true)"
    DOXLAND_SMOKE_PAY_KEY="$(env_value "$QA/secrets/web.env" DOXLAND_PAY_HMAC_KEY || true)"
    DOXLAND_SMOKE_CONTROL_TOKEN="$(env_value "$QA/secrets/fakes.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
  fi
  if [[ -f "$QA/secrets/childsafety.env" ]]; then
    export DOXLAND_SMOKE_CHILD_SAFETY_TOKEN
    DOXLAND_SMOKE_CHILD_SAFETY_TOKEN="$(env_value "$QA/secrets/childsafety.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
  fi
  export DOXLAND_SMOKE_ONION_HOST
  DOXLAND_SMOKE_ONION_HOST="$(env_value "$QA/secrets/edge.env" DOXLAND_EDGE_ONION_HOST || true)"
  case "${1:-}" in
    "") clean_exec DOXLAND_SMOKE_ python3 -I "$DEV/smoke.py" ;;
    --drills) clean_exec DOXLAND_SMOKE_ python3 -I "$DEV/smoke.py" --drills ;;
    --prod)
      local p
      for p in web-prod edge-prod front; do
        proc_running "$p" || die "smoke --prod needs the production-like parts (stack.sh start web-prod edge-prod front)"
      done
      export DOXLAND_SMOKE_PROD_CERT="$FRONT_CERT" DOXLAND_SMOKE_PROD_HOST="$PROD_HOST" DOXLAND_SMOKE_ROOT="$ROOT"
      export DOXLAND_SMOKE_PROD_CACHE="$WEB_PROD_CACHE" DOXLAND_SMOKE_PROD_RECORD="$QA/tmp/api-record/smoke-prod"
      export DOXLAND_SMOKE_CREDENTIALS="$QA/secrets/admin.txt" DOXLAND_SMOKE_PROOF_TOOL="$ROOT/cli/bin/accountproof"
      export DOXLAND_SMOKE_PROD_ROUTES="$QA/tmp/web-prod-routes.json"
      build_qa_tool accountproof
      install -d -m 0700 "$QA/tmp"
      (cd "$ROOT/web" && run_env "$QA/secrets/web-prod.env" "$PHP" artisan route:list --json --method=GET --no-ansi) > "$DOXLAND_SMOKE_PROD_ROUTES" ||
        die "php artisan route:list failed for web-prod"
      clean_exec DOXLAND_SMOKE_ python3 -I "$DEV/smoke_prod.py"
      ;;
    *) die "smoke: unknown option $1 (stack.sh smoke [--drills|--prod])" ;;
  esac
}

cmd_drill() {
  case "${1:-}" in
    kek-restart)
      clean_exec DOXLAND_SMOKE_ python3 -I "$DEV/smoke.py" --drill kek-restart
      ;;
    group-removal)
      if [[ ! -x /snap/bin/chromium ]] || ! command -v node > /dev/null; then die "the group removal drill needs chromium and node"; fi
      DOXLAND_SEED_CREDENTIALS_FILE="$QA/secrets/admin.txt" clean_exec DOXLAND_SEED_ node "$DEV/seed/social.mjs" drill-group-removal
      ;;
    *) die "drill: unknown drill ${1:-} (stack.sh drill kek-restart|group-removal)" ;;
  esac
}

age_dir() {
  local bin
  bin="$(command -v age || true)"
  [[ -n "$bin" ]] || bin="$HOME/go/bin/age"
  [[ -x "$bin" && -x "$(dirname "$bin")/age-keygen" ]] || return 1
  dirname "$bin"
}

cmd_seal_canary() {
  [[ -f "$QA/run/seed-accounts.json" ]] || die "seal-canary needs a seeded stack (stack.sh seed)"
  if ! proc_running core || ! proc_running edge; then
    die "seal-canary needs core and edge running (stack.sh start)"
  fi
  pg_running || die "seal-canary needs postgres running (stack.sh start)"
  local ages work="$QA/tmp/canary" f rc=0
  ages="$(age_dir)" || die "age is missing (go install filippo.io/age/cmd/...@v1.2.1)"
  rm -rf -- "$work"
  install -d -m 0700 "$work" "$work/backup" "$work/plain"
  "$ages/age-keygen" -o "$work/identity.txt" 2> /dev/null
  "$ages/age-keygen" -y "$work/identity.txt" > "$work/recipients.txt"
  (
    load_env "$QA/secrets/web.env"
    export DOXLAND_CANARY_CORE_KEY_ID="$INTERNAL_HMAC_KEY_ID" DOXLAND_CANARY_CORE_KEY="$INTERNAL_HMAC_KEY"
    export DOXLAND_CANARY_ACCOUNTS="$QA/run/seed-accounts.json"
    if [[ -n "${DOXLAND_PAY_HMAC_KEY:-}" ]] && pay_ready; then
      export DOXLAND_CANARY_PAY_KEY_ID="$DOXLAND_PAY_HMAC_KEY_ID" DOXLAND_CANARY_PAY_KEY="$DOXLAND_PAY_HMAC_KEY"
    fi
    clean_exec DOXLAND_CANARY_ python3 -I "$DEV/canary.py" plant "$work/canaries.json"
  ) || {
    rm -rf -- "$work"
    die "planting the canaries failed"
  }
  PGPASSFILE="$QA/secrets/pgpass" "$PSQL" -h "$QA/run" -p "$PG_PORT" -U doxland_admin -d doxland -qtAX -c "CHECKPOINT" ||
    warn "CHECKPOINT failed; relation files may lag the WAL"
  info "taking a backup with the production backup script"
  if ! PATH="$ages:$PATH" PGHOST="$QA/run" PGPORT="$PG_PORT" PGUSER=doxland_admin PGPASSFILE="$QA/secrets/pgpass" \
    DOXLAND_BACKUP_DIR="$work/backup" DOXLAND_BACKUP_RECIPIENTS="$work/recipients.txt" DOXLAND_BLOB_DIR="$QA/blobs" \
    DOXLAND_BACKUP_DUMP_AS=- DOXLAND_KEYRING="$KEYD_DIR/keyring.dxk" DOXLAND_PG_BIN="$PG_BIN" \
    bash "$ROOT/infra/prod/backup/doxland-backup.sh" create > /dev/null; then
    rm -rf -- "$work"
    die "the backup failed"
  fi
  while IFS= read -r f; do
    "$ages/age" --decrypt --identity "$work/identity.txt" --output "$work/plain/$(basename "$(dirname "$f")")-$(basename "${f%.age}")" "$f" ||
      rc=1
  done < <(find "$work/backup" -type f -name '*.age' | sort)
  [[ $rc -eq 0 ]] || {
    rm -rf -- "$work"
    die "decrypting the backup failed"
  }
  info "searching the database files, WAL, Valkey, logs, run files and the decrypted backup"
  python3 -I "$DEV/canary.py" sweep "$work/canaries.json" "$QA" "$work/plain" || rc=$?
  rm -rf -- "$work"
  return "$rc"
}

cmd_totp() {
  local who="${1:-admin}"
  case "$who" in
    admin | moderator) ;;
    *) die "totp: admin or moderator" ;;
  esac
  [[ -f "$QA/secrets/admin.txt" ]] || die "not seeded"
  python3 -I "$DEV/seed/totp.py" "$QA/secrets/admin.txt" "$who"
}

DOCTOR_FAIL=0
DOCTOR_WARN=0
DOCTOR_OK=0

check_ok() {
  DOCTOR_OK=$((DOCTOR_OK + 1))
  printf '  ok    %s\n' "$*"
}
check_warn() {
  DOCTOR_WARN=$((DOCTOR_WARN + 1))
  printf '  warn  %s\n' "$*"
}
check_fail() {
  DOCTOR_FAIL=$((DOCTOR_FAIL + 1))
  printf '  FAIL  %s\n' "$*"
}

version_line() {
  "$@" 2>&1 | head -n 1 | LC_ALL=C tr -cd '\40-\176' | cut -c1-80
}

doctor_tools() {
  printf 'tools\n'
  local tool
  for tool in curl flock ss sha256sum python3 tar; do
    if command -v "$tool" > /dev/null; then check_ok "$tool"; else check_fail "$tool missing"; fi
  done
  if ((BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4))); then
    check_ok "bash $BASH_VERSION"
  else
    check_fail "bash 4.4 or newer is needed"
  fi
  local name bin
  for name in initdb pg_ctl pg_isready; do
    if [[ -x "$PG_BIN/$name" ]]; then
      check_ok "$name ($(version_line "$PG_BIN/$name" --version))"
    else
      check_fail "$PG_BIN/$name missing (PostgreSQL 18)"
    fi
  done
  if [[ -x "$PSQL" ]]; then check_ok "psql"; else check_fail "$PSQL missing"; fi
  for bin in valkey-server valkey-cli; do
    if [[ -x "$QA/bin/$bin" ]]; then
      check_ok "$bin ($(version_line "$QA/bin/$bin" --version))"
    else
      check_fail "$QA/bin/$bin missing (infra/ci/setup-qa.sh valkey)"
    fi
  done
  if [[ -x "$PHP" ]]; then
    check_ok "php ($(version_line "$PHP" -v))"
    local ext missing=()
    for ext in intl sodium pdo_pgsql mbstring "Zend OPcache" pcntl; do
      "$PHP" -m 2> /dev/null | grep -qx "$ext" || missing+=("$ext")
    done
    if [[ ${#missing[@]} -eq 0 ]]; then check_ok "php extensions"; else check_fail "php lacks: ${missing[*]}"; fi
    local opcache
    opcache="$("$PHP" -r 'echo ini_get("opcache.validate_timestamps"), ini_get("opcache.revalidate_freq");' 2> /dev/null || true)"
    if [[ "$opcache" == 10 ]]; then
      check_ok "php opcache revalidates on every request"
    else
      check_warn "QA php.ini should set opcache.validate_timestamps=1 and opcache.revalidate_freq=0 (edits would not apply at once)"
    fi
  else
    check_fail "$PHP missing ($QA/src/php-build/scripts/build.sh)"
  fi
  if [[ -x "$COMPOSER" ]]; then check_ok "composer ($(version_line "$COMPOSER" --version --no-ansi))"; else check_fail "$COMPOSER missing"; fi
  for bin in "$CARGO" "$UV" "$NPM"; do
    if [[ -x "$bin" ]]; then check_ok "$(basename "$bin") ($(version_line "$bin" --version))"; else check_fail "$bin missing"; fi
  done
  if [[ -x "$GO" ]]; then check_ok "go ($(version_line "$GO" version))"; else check_fail "$GO missing"; fi
  local problem
  if problem="$(wasm_toolchain)"; then
    check_ok "wasm toolchain ($WASM_TARGET, wasm-bindgen $WASM_BINDGEN_VERSION)"
  else
    check_fail "$problem"
  fi
  if rust_pinned; then
    check_ok "rustc $WASM_RUST_MINOR (reproducible client bundle)"
  else
    check_warn "rustc is not $WASM_RUST_MINOR; the wasm modules will differ from the published bundle"
  fi
}

doctor_layout() {
  printf 'qa directory\n'
  [[ -d "$QA" ]] || {
    check_fail "$QA missing (stack.sh start creates it)"
    return
  }
  local d mode
  for d in "$QA" "$QA/secrets" "$QA/run" "$QA/pg" "$QA/valkey" "$QA/blobs" "$QA/logs"; do
    [[ -d "$d" ]] || {
      check_warn "$d missing"
      continue
    }
    mode="$(stat -c %a "$d")"
    if [[ "$mode" == 700 ]]; then check_ok "$d (700)"; else check_fail "$d has mode $mode, want 700"; fi
  done
  local f
  for f in "$QA"/secrets/*; do
    [[ -f "$f" ]] || continue
    mode="$(stat -c %a "$f")"
    [[ "$mode" == 600 && "$(stat -c %u "$f")" == "$EUID" ]] || check_fail "$f has mode $mode or another owner, want 600 and $USER"
  done
}

require_keys() {
  local file="$1" key missing=()
  shift
  if [[ ! -f "$QA/secrets/$file" ]]; then
    check_fail "secrets/$file missing"
    return
  fi
  for key in "$@"; do
    [[ -n "$(env_value "$QA/secrets/$file" "$key" 2> /dev/null || true)" ]] || missing+=("$key")
  done
  if [[ ${#missing[@]} -eq 0 ]]; then check_ok "secrets/$file complete"; else check_fail "secrets/$file lacks ${missing[*]}"; fi
}

same_secret() {
  local what="$1" a="$2" b="$3"
  if [[ -z "$a" || -z "$b" ]]; then
    check_fail "$what: missing on one side"
  elif [[ "$a" == "$b" ]]; then
    check_ok "$what"
  else
    check_fail "$what differs (the services will not talk to each other)"
  fi
}

url_password() {
  printf '%s' "$1" | python3 -I -c 'import sys, urllib.parse; print(urllib.parse.unquote(urllib.parse.urlsplit(sys.stdin.read()).password or ""))' 2> /dev/null || true
}

hmac_entry() {
  local list="$1" id="$2" item
  IFS=, read -r -a items <<< "$list"
  for item in "${items[@]}"; do
    [[ "${item%%:*}" == "$id" ]] && printf '%s' "${item#*:}" && return 0
  done
  return 0
}

doctor_secrets() {
  printf 'secrets\n'
  local s="$QA/secrets"
  [[ -d "$s" ]] || {
    check_fail "$s missing"
    return
  }
  require_keys admin.env PG_ADMIN_PASSWORD PG_DOXLAND_CORE_PASSWORD PG_DOXLAND_WEB_PASSWORD VALKEY_ADMIN_PASSWORD VALKEY_CORE_PASSWORD VALKEY_WEB_PASSWORD VALKEY_SCANNER_PASSWORD VALKEY_EDGE_PASSWORD VALKEY_MONITOR_PASSWORD
  require_keys core.env DOXLAND_ENV DOXLAND_CORE_DATABASE_URL DOXLAND_CORE_VALKEY_URL DOXLAND_CORE_BLOB_DIR INTERNAL_HMAC_KEYS POW_SECRET DELETE_TOKEN_PEPPER API_KEY_PEPPER CURSOR_KEY ACCESS_TOKEN_KEY
  require_keys web.env APP_KEY DB_PASSWORD REDIS_PASSWORD INTERNAL_HMAC_KEY_ID INTERNAL_HMAC_KEY
  require_keys scanner.env DOXLAND_SCANNER_VALKEY_URL INTERNAL_HMAC_KEY_ID INTERNAL_HMAC_KEY
  require_keys edge.env DOXLAND_ENV DOXLAND_EDGE_VALKEY_URL
  require_keys core-test.env DOXLAND_CORE_TEST_DATABASE_URL DOXLAND_CORE_TEST_VALKEY_URL
  require_keys web-test.env APP_KEY DB_PASSWORD
  require_keys scanner-test.env DOXLAND_SCANNER_TEST_VALKEY_URL
  require_keys edge-test.env DOXLAND_EDGE_TEST_VALKEY_URL
  if [[ -f "$s/pgpass" ]]; then check_ok "secrets/pgpass"; else check_fail "secrets/pgpass missing"; fi
  [[ -f "$s/admin.env" && -f "$s/core.env" && -f "$s/web.env" && -f "$s/edge.env" && -f "$s/scanner.env" ]] || return 0
  local hmacs
  hmacs="$(env_value "$s/core.env" INTERNAL_HMAC_KEYS || true)"
  same_secret "web signing key known to core" "$(hmac_entry "$hmacs" "$(env_value "$s/web.env" INTERNAL_HMAC_KEY_ID || true)")" "$(env_value "$s/web.env" INTERNAL_HMAC_KEY || true)"
  same_secret "scanner signing key known to core" "$(hmac_entry "$hmacs" "$(env_value "$s/scanner.env" INTERNAL_HMAC_KEY_ID || true)")" "$(env_value "$s/scanner.env" INTERNAL_HMAC_KEY || true)"
  same_secret "core database password" "$(env_value "$s/admin.env" PG_DOXLAND_CORE_PASSWORD || true)" "$(url_password "$(env_value "$s/core.env" DOXLAND_CORE_DATABASE_URL || true)")"
  same_secret "web database password" "$(env_value "$s/admin.env" PG_DOXLAND_WEB_PASSWORD || true)" "$(env_value "$s/web.env" DB_PASSWORD || true)"
  same_secret "core Valkey password" "$(env_value "$s/admin.env" VALKEY_CORE_PASSWORD || true)" "$(url_password "$(env_value "$s/core.env" DOXLAND_CORE_VALKEY_URL || true)")"
  same_secret "web Valkey password" "$(env_value "$s/admin.env" VALKEY_WEB_PASSWORD || true)" "$(env_value "$s/web.env" REDIS_PASSWORD || true)"
  same_secret "scanner Valkey password" "$(env_value "$s/admin.env" VALKEY_SCANNER_PASSWORD || true)" "$(url_password "$(env_value "$s/scanner.env" DOXLAND_SCANNER_VALKEY_URL || true)")"
  same_secret "edge Valkey password" "$(env_value "$s/admin.env" VALKEY_EDGE_PASSWORD || true)" "$(url_password "$(env_value "$s/edge.env" DOXLAND_EDGE_VALKEY_URL || true)")"
  doctor_payment_secrets
}

doctor_payment_secrets() {
  local s="$QA/secrets" v
  require_keys admin.env PG_DOXLAND_PAY_OWNER_PASSWORD PG_DOXLAND_PAY_PASSWORD PG_DOXLAND_TG_OWNER_PASSWORD PG_DOXLAND_TG_PASSWORD
  require_keys pay.env DOXLAND_ENV DOXLAND_PAY_ADDR DOXLAND_PAY_METRICS_ADDR DOXLAND_PAY_DATABASE_URL DOXLAND_PAY_DATABASE_MAX_CONNECTIONS \
    DOXLAND_PAY_HMAC_KEYS DOXLAND_PAY_CORE_URL DOXLAND_PAY_CORE_HMAC_KEY_ID DOXLAND_PAY_CORE_HMAC_KEY DOXLAND_PAY_TG_URL \
    DOXLAND_PAY_TG_HMAC_KEY_ID DOXLAND_PAY_TG_HMAC_KEY DOXLAND_PAY_ADDRESS_KEY DOXLAND_PAY_CURSOR_KEY DOXLAND_PAY_CRYPTO_ENABLED \
    DOXLAND_PAY_STARS_ENABLED DOXLAND_PAY_LOG
  require_keys pay-migrate.env DOXLAND_ENV DOXLAND_PAY_MIGRATE_DATABASE_URL
  require_keys pay-test.env DOXLAND_PAY_TEST_OWNER_URL DOXLAND_PAY_TEST_RUNTIME_URL DOXLAND_FAKES_CONTROL_TOKEN
  require_keys tgbot.env DOXLAND_ENV DOXLAND_TG_ADDR DOXLAND_TG_METRICS_ADDR DOXLAND_TG_DATABASE_URL DOXLAND_TG_DATABASE_MAX_CONNECTIONS \
    DOXLAND_TG_HMAC_KEYS DOXLAND_TG_CORE_URL DOXLAND_TG_CORE_HMAC_KEY_ID DOXLAND_TG_CORE_HMAC_KEY DOXLAND_TG_PAY_URL \
    DOXLAND_TG_PAY_HMAC_KEY_ID DOXLAND_TG_PAY_HMAC_KEY DOXLAND_TG_BOT_TOKEN DOXLAND_TG_BOT_USERNAME DOXLAND_TG_MODE \
    DOXLAND_TG_API_BASE DOXLAND_TG_CHANNEL DOXLAND_TG_CHANNEL_LOCALE DOXLAND_TG_PUBLIC_BASE_URL DOXLAND_TG_PAYLOAD_KEY \
    DOXLAND_TG_TOKEN_PEPPER DOXLAND_TG_CURSOR_KEY DOXLAND_TG_ANNOUNCE_ENABLED DOXLAND_TG_STARS_ENABLED DOXLAND_TG_LOG
  require_keys tgbot-migrate.env DOXLAND_ENV DOXLAND_TG_MIGRATE_DATABASE_URL
  require_keys tgbot-test.env DOXLAND_TG_TEST_OWNER_URL DOXLAND_TG_TEST_RUNTIME_URL DOXLAND_FAKEBOT_TOKEN DOXLAND_FAKES_CONTROL_TOKEN
  require_keys fakes.env DOXLAND_ENV DOXLAND_FAKES_CONTROL_TOKEN
  require_keys tgfake.env DOXLAND_ENV DOXLAND_FAKEBOT_TOKEN DOXLAND_FAKES_CONTROL_TOKEN
  for v in pay.env pay-migrate.env tgbot.env tgbot-migrate.env fakes.env tgfake.env; do
    [[ -f "$s/$v" ]] || return 0
  done
  local core_keys pay_keys tg_keys
  core_keys="$(env_value "$s/core.env" INTERNAL_HMAC_KEYS || true)"
  pay_keys="$(env_value "$s/pay.env" DOXLAND_PAY_HMAC_KEYS || true)"
  tg_keys="$(env_value "$s/tgbot.env" DOXLAND_TG_HMAC_KEYS || true)"
  same_secret "pay signing key known to core" "$(hmac_entry "$core_keys" pay-1)" "$(env_value "$s/pay.env" DOXLAND_PAY_CORE_HMAC_KEY || true)"
  same_secret "tgbot signing key known to core" "$(hmac_entry "$core_keys" tgbot-1)" "$(env_value "$s/tgbot.env" DOXLAND_TG_CORE_HMAC_KEY || true)"
  same_secret "web signing key known to pay" "$(hmac_entry "$pay_keys" web-1)" "$(env_value "$s/web.env" DOXLAND_PAY_HMAC_KEY || true)"
  same_secret "tgbot signing key known to pay" "$(hmac_entry "$pay_keys" tgbot-1)" "$(env_value "$s/tgbot.env" DOXLAND_TG_PAY_HMAC_KEY || true)"
  same_secret "web signing key known to tgbot" "$(hmac_entry "$tg_keys" web-1)" "$(env_value "$s/web.env" DOXLAND_TG_HMAC_KEY || true)"
  same_secret "pay signing key known to tgbot" "$(hmac_entry "$tg_keys" pay-1)" "$(env_value "$s/pay.env" DOXLAND_PAY_TG_HMAC_KEY || true)"
  same_secret "fake Bot API token equals tgbot's token" "$(env_value "$s/tgfake.env" DOXLAND_FAKEBOT_TOKEN || true)" "$(env_value "$s/tgbot.env" DOXLAND_TG_BOT_TOKEN || true)"
  same_secret "fakes share one control token" "$(env_value "$s/fakes.env" DOXLAND_FAKES_CONTROL_TOKEN || true)" "$(env_value "$s/tgfake.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
  same_secret "pay database password" "$(env_value "$s/admin.env" PG_DOXLAND_PAY_PASSWORD || true)" "$(url_password "$(env_value "$s/pay.env" DOXLAND_PAY_DATABASE_URL || true)")"
  same_secret "pay owner database password" "$(env_value "$s/admin.env" PG_DOXLAND_PAY_OWNER_PASSWORD || true)" "$(url_password "$(env_value "$s/pay-migrate.env" DOXLAND_PAY_MIGRATE_DATABASE_URL || true)")"
  same_secret "tgbot database password" "$(env_value "$s/admin.env" PG_DOXLAND_TG_PASSWORD || true)" "$(url_password "$(env_value "$s/tgbot.env" DOXLAND_TG_DATABASE_URL || true)")"
  same_secret "tgbot owner database password" "$(env_value "$s/admin.env" PG_DOXLAND_TG_OWNER_PASSWORD || true)" "$(url_password "$(env_value "$s/tgbot-migrate.env" DOXLAND_TG_MIGRATE_DATABASE_URL || true)")"
  distinct_secrets
  if [[ "$(env_value "$s/pay.env" DOXLAND_PAY_CRYPTO_ENABLED || true)" == true && -z "$(env_value "$s/pay.env" DOXLAND_PAY_PINS || true)" ]]; then
    check_warn "pay.env has crypto on but no DOXLAND_PAY_PINS yet (stack.sh start pay provisions and pins the QA addresses)"
  fi
}

distinct_secrets() {
  local s="$QA/secrets" entry file name value names=() values=() i j dup=()
  for entry in core.env:POW_SECRET core.env:DELETE_TOKEN_PEPPER core.env:API_KEY_PEPPER core.env:CURSOR_KEY \
    core.env:ACCESS_TOKEN_KEY web.env:INTERNAL_HMAC_KEY scanner.env:INTERNAL_HMAC_KEY web.env:DOXLAND_PAY_HMAC_KEY \
    web.env:DOXLAND_TG_HMAC_KEY pay.env:DOXLAND_PAY_CORE_HMAC_KEY pay.env:DOXLAND_PAY_TG_HMAC_KEY pay.env:DOXLAND_PAY_ADDRESS_KEY \
    pay.env:DOXLAND_PAY_CURSOR_KEY tgbot.env:DOXLAND_TG_CORE_HMAC_KEY tgbot.env:DOXLAND_TG_PAY_HMAC_KEY tgbot.env:DOXLAND_TG_PAYLOAD_KEY \
    tgbot.env:DOXLAND_TG_TOKEN_PEPPER tgbot.env:DOXLAND_TG_CURSOR_KEY fakes.env:DOXLAND_FAKES_CONTROL_TOKEN; do
    file="${entry%%:*}"
    name="${entry#*:}"
    value="$(env_value "$s/$file" "$name" || true)"
    if [[ ! "$value" =~ ^[0-9a-f]{64}$ ]]; then
      check_fail "$name in secrets/$file is not 64 lowercase hex characters"
      continue
    fi
    names+=("$file:$name")
    values+=("$value")
  done
  for ((i = 0; i < ${#values[@]}; i++)); do
    for ((j = i + 1; j < ${#values[@]}; j++)); do
      [[ "${values[i]}" == "${values[j]}" ]] && dup+=("${names[i]}=${names[j]}")
    done
  done
  if [[ ${#dup[@]} -eq 0 ]]; then
    check_ok "${#values[@]} keys and peppers are 32 random bytes each and pairwise distinct"
  else
    check_fail "secrets that must differ are equal: ${dup[*]}"
  fi
}

port_owner() {
  local pid
  pid="$(port_pids "$1" | head -n 1)"
  [[ -n "$pid" ]] || return 1
  printf '%s %s' "$pid" "$(tr '\0' ' ' < "/proc/$pid/cmdline" 2> /dev/null)"
}

port_part() {
  local p
  for p in core web scanner edge pay payfakes tgbot tgfake cards web-prod edge-prod front; do
    [[ " $(proc_ports "$p") " == *" $1 "* ]] && proc_running "$p" && printf '%s' "$p" && return 0
  done
  return 1
}

doctor_processes() {
  printf 'processes and ports\n'
  local p port owner
  if pg_running; then check_ok "postgres running"; else check_warn "postgres not running"; fi
  if vk_running; then
    if vk_ping; then check_ok "valkey running and answering"; else check_fail "valkey runs but does not answer PING as admin"; fi
  else
    [[ -f "$QA/run/valkey.pid" ]] && check_warn "stale $QA/run/valkey.pid"
    check_warn "valkey not running"
  fi
  for p in media payfakes tgfake childsafety core web worker scheduler scanner pay tgbot cards edge; do
    if proc_running "$p"; then
      if part_ready "$p"; then check_ok "$p running and ready"; else check_fail "$p running but not ready (stack.sh logs $p)"; fi
    elif [[ -n "$(orphans "$p")" ]]; then
      check_warn "$p runs without a pid file (stack.sh stop $p, then start)"
    elif proc_alive "$p"; then
      check_warn "$(pidfile "$p") points at a foreign process"
    else
      [[ -f "$(pidfile "$p")" ]] && check_warn "stale $(pidfile "$p")"
      check_warn "$p not running"
    fi
  done
  if proc_running tgbot && ! proc_running tgfake; then
    check_fail "tgbot runs without tgfake: it polls a Bot API that is gone (stack.sh start tgfake)"
  fi
  if proc_running pay && ! proc_running payfakes; then
    check_fail "pay runs without payfakes: every watcher and the oracle fail (stack.sh start payfakes)"
  fi
  for port in "$PG_PORT" "$VK_PORT" 21080 21081 21083 21090 21091 21092 21095 21100 21101 21105 21106 21107 21108 21110 21111 21112 21115 21116 21120 21121 21086 21087 21088 21443; do
    owner="$(port_owner "$port" || true)"
    if [[ -z "$owner" ]]; then
      if ! port_in_use "$port"; then
        check_ok "port $port free"
      elif p="$(port_part "$port")"; then
        check_ok "port $port held by $p (not dumpable, so its pid stays hidden from ss)"
      else
        check_fail "port $port is held by a process of another user"
      fi
      continue
    fi
    case "$owner" in
      *"$ROOT/"* | *"$QA/"* | */postgresql/18/bin/postgres*) check_ok "port $port held by pid ${owner%% *}" ;;
      *) check_fail "port $port held by a foreign process: $(printf '%s' "$owner" | cut -c1-80 | LC_ALL=C tr -cd '\40-\176')" ;;
    esac
  done
}

doctor_valkey() {
  printf 'valkey ACL\n'
  [[ -f "$QA/secrets/admin.env" && -f "$QA/valkey/users.acl" ]] || {
    check_warn "no rendered ACL yet"
    return
  }
  local tmp
  tmp="$(mktemp "$QA/run/acl.XXXXXX")"
  if (render_acl "$tmp") 2> /dev/null; then
    if cmp -s "$tmp" "$QA/valkey/users.acl"; then
      check_ok "rendered ACL matches infra/dev/valkey/users.acl"
    else
      check_warn "ACL on disk is out of date (stack.sh start valkey reloads it)"
    fi
  else
    check_fail "the ACL cannot be rendered from $QA/secrets/admin.env"
  fi
  rm -f "$tmp"
  if ! vk_running || ! vk_ping; then
    return 0
  fi
  local user live
  for user in core web scanner edge monitor; do
    live="$(vk_cli acl getuser "$user" 2> /dev/null | tr '\n' ' ')"
    if [[ "$live" == *flags*on* ]]; then
      check_ok "valkey user $user loaded"
    else
      check_fail "valkey user $user missing from the running server (stack.sh start valkey)"
    fi
  done
  live="$(vk_cli acl getuser core 2> /dev/null | tr '\n' ' ')"
  if [[ "$live" == *xread* ]]; then
    check_ok "core may XREAD doxland:events"
  else
    check_warn "core lacks +xread on doxland:events (stack.sh start valkey reloads the ACL)"
  fi
  if [[ "$live" == *+sadd* && "$live" == *+scard* && "$live" == *+sismember* ]]; then
    check_ok "core may count trending viewers (SADD, SCARD, SISMEMBER)"
  else
    check_warn "core lacks the trending set commands (stack.sh start valkey reloads the ACL)"
  fi
  local intset
  intset="$(vk_cli config get set-max-intset-entries 2> /dev/null | tail -n 1 || true)"
  if [[ "$intset" == 512 ]]; then
    check_ok "set-max-intset-entries 512"
  else
    check_warn "set-max-intset-entries is ${intset:-unknown}, want 512 (restart valkey)"
  fi
}

migration_count() {
  pg_admin_psql -d doxland -At -c "$1" 2> /dev/null | tr -d '[:space:]'
}

doctor_migrations() {
  printf 'migrations\n'
  pg_running || {
    check_warn "postgres not running; migrations not checked"
    return
  }
  local files applied
  files="$(find "$ROOT/core/migrations" -maxdepth 1 -name '[0-9]*.sql' | wc -l)"
  applied="$(migration_count "SELECT count(*) FROM core._sqlx_migrations WHERE success" || true)"
  if [[ ! "$applied" =~ ^[0-9]+$ ]]; then
    check_warn "core migrations table unreadable (never migrated?)"
  elif ((applied >= files)); then
    check_ok "core schema at $applied of $files migrations"
  else
    check_warn "core has $((files - applied)) pending migrations (stack.sh migrate core, or restart core)"
  fi
  files="$(find "$ROOT/web/database/migrations" -maxdepth 1 -name '*.php' | wc -l)"
  applied="$(migration_count "SELECT count(*) FROM web.migrations" || true)"
  if [[ ! "$applied" =~ ^[0-9]+$ ]]; then
    check_warn "web migrations table unreadable (never migrated?)"
  elif ((applied >= files)); then
    check_ok "web schema at $applied of $files migrations"
  else
    check_warn "web has $((files - applied)) pending migrations (stack.sh migrate web)"
  fi
  local module schema
  for module in pay tgbot; do
    module_present "$module" || continue
    schema=pay
    [[ "$module" == tgbot ]] && schema=tg
    files="$(find "$ROOT/$module/migrations" -maxdepth 1 -name '[0-9]*.sql' 2> /dev/null | wc -l)"
    applied="$(migration_count "SELECT count(*) FROM $schema.schema_migrations" || true)"
    if [[ ! "$applied" =~ ^[0-9]+$ ]]; then
      check_warn "$schema migrations table unreadable (stack.sh migrate $module)"
    elif ((applied >= files)); then
      check_ok "$schema schema at $applied of $files migrations"
    else
      check_warn "$schema has $((files - applied)) pending migrations (stack.sh migrate $module, or restart $module)"
    fi
  done
  local grants
  grants="$(migration_count "SELECT count(*) FROM information_schema.role_table_grants WHERE grantee IN ('doxland_pay', 'doxland_tg') AND privilege_type IN ('DELETE', 'UPDATE', 'TRUNCATE') AND table_name IN ('ledger_txns', 'ledger_entries', 'ledger_accounts', 'ledger_balances', 'audit', 'price_sets', 'quotes', 'crypto_refunds')" || true)"
  if [[ "$grants" == 0 ]]; then
    check_ok "runtime roles cannot update, delete or truncate ledger and audit rows"
  elif [[ "$grants" =~ ^[0-9]+$ ]]; then
    check_fail "doxland_pay or doxland_tg holds $grants UPDATE, DELETE or TRUNCATE grants on append-only tables (SPEC 22.3.5)"
  fi
}

newer_than() {
  local target="$1"
  shift
  [[ -e "$target" ]] || return 0
  [[ -n "$(find "$@" -newer "$target" -type f -not -path '*/target/*' -print -quit 2> /dev/null)" ]]
}

doctor_builds() {
  printf 'builds\n'
  if [[ ! -x "$EDGE_BIN" ]]; then
    check_warn "edge binary missing (stack.sh build edge)"
  elif newer_than "$EDGE_BIN" "$ROOT/edge/cmd" "$ROOT/edge/internal" "$ROOT/edge/go.mod" "$ROOT/edge/go.sum"; then
    check_warn "edge sources are newer than $EDGE_BIN (stack.sh build edge, then restart edge)"
  else
    check_ok "edge binary current"
  fi
  local module bin stale bins=()
  for module in pay tgbot; do
    module_present "$module" || {
      check_warn "the $module module is not in this checkout"
      continue
    }
    if [[ "$module" == pay ]]; then bins=("$PAY_BIN" "$PAYFAKES_BIN"); else bins=("$TGBOT_BIN" "$TGFAKE_BIN"); fi
    stale=""
    for bin in "${bins[@]}"; do
      if [[ ! -x "$bin" ]]; then
        stale="missing"
        break
      fi
      if newer_than "$bin" "$ROOT/$module/cmd" "$ROOT/$module/internal" "$ROOT/$module/migrations" "$ROOT/$module/go.mod" "$ROOT/$module/go.sum"; then
        stale="older than the sources"
      fi
    done
    if [[ -z "$stale" ]]; then
      check_ok "$module binaries current"
    else
      check_warn "$module binaries $stale (stack.sh build $module, then restart its parts)"
    fi
  done
  if [[ ! -x "$CORE_BIN" ]]; then
    check_warn "core binary missing (stack.sh build core)"
  elif newer_than "$CORE_BIN" "$ROOT"/core/crates/*/src "$ROOT"/core/crates/*/Cargo.toml "$ROOT/core/migrations" \
    "$ROOT/core/Cargo.toml" "$ROOT/core/Cargo.lock"; then
    check_warn "core sources, the intel models or migrations are newer than $CORE_BIN (stack.sh build core, then restart core)"
  else
    check_ok "core binary current"
  fi
  if ! client_built; then
    check_warn "client assets missing (stack.sh build client)"
  elif newer_than "$ROOT/web/public/build/manifest.json" "$ROOT/web/resources/ts" "$ROOT/web/resources/css" "$ROOT/web/lang" \
    "$ROOT/core/crates/doxland-e2e/src" "$ROOT/core/crates/doxland-text/src" "$ROOT/core/crates/doxland-intel/src" \
    "$ROOT/core/crates/doxland-intel/Cargo.toml" "$ROOT/web/package-lock.json"; then
    check_warn "TypeScript, CSS, lang, lockfile, wasm crate sources or the intel models are newer than the built assets (stack.sh build client)"
  else
    check_ok "client assets current"
  fi
  if web_deps_current; then check_ok "web vendor matches composer.lock"; else check_warn "web vendor is not installed from the current composer.lock (stack.sh build web)"; fi
  if client_deps_current; then check_ok "node_modules match package-lock.json"; else check_warn "node_modules are not installed from the current package-lock.json (stack.sh build client)"; fi
  if scanner_venv_ok; then
    if newer_than "$ROOT/scanner/.venv/pyvenv.cfg" "$ROOT/scanner/uv.lock"; then
      check_warn "scanner/uv.lock is newer than the venv (stack.sh build scanner)"
    else
      check_ok "scanner environment usable"
    fi
  else
    check_warn "scanner venv missing or broken, for example after moving the repository (delete scanner/.venv, then stack.sh build scanner)"
  fi
}

doctor_round10() {
  printf 'round 10: production-like parts and durability\n'
  local p state
  for p in "${PROD_PARTS[@]}"; do
    if proc_running "$p"; then
      if part_ready "$p"; then check_ok "$p running and ready"; else check_fail "$p running but not ready (stack.sh logs $p)"; fi
    elif [[ -n "$(orphans "$p")" ]]; then
      check_warn "$p runs without a pid file (stack.sh stop $p, then start)"
    else
      check_ok "$p not started (optional: make stack-prod)"
    fi
  done
  if [[ -f "$FRONT_KEY" ]]; then
    if [[ "$(file_mode "$FRONT_KEY")" == 600 && "$(file_mode "$FRONT_CERT")" == 600 ]]; then
      check_ok "QA front certificate and key are 0600 in $QA/etc"
    else
      check_fail "$FRONT_CERT or $FRONT_KEY is not 0600"
    fi
    if openssl x509 -in "$FRONT_CERT" -noout -checkend 604800 > /dev/null 2>&1; then
      check_ok "QA front certificate valid for at least a week (SPKI $(front_spki))"
    else
      check_warn "QA front certificate expires within a week (delete it; stack.sh start front makes a new one)"
    fi
  fi
  if proc_running web-prod && newer_than "$WEB_PROD_CACHE/routes-v7.php" "$ROOT/web/routes" "$ROOT/web/app" "$ROOT/web/config" "$ROOT/web/resources/views" "$ROOT/web/bootstrap"; then
    check_warn "web code changed after web-prod built its caches (stack.sh restart web-prod)"
  fi
  if pg_running && vk_running; then
    state="$(durability_now)"
    case "$state" in
      dev) check_ok "durability dev (QA settings)" ;;
      prod) check_warn "durability prod is on since $(cut -d' ' -f2 "$DURABILITY_STATE" 2> /dev/null || printf 'an unknown time'): every agent runs with synchronous commits (stack.sh durability dev)" ;;
      *) check_warn "durability settings are mixed (stack.sh durability dev restores the QA settings)" ;;
    esac
  fi
}

doctor_resources() {
  printf 'resources\n'
  local avail_kb mem_kb log
  avail_kb="$(df -Pk "$QA" 2> /dev/null | awk 'NR == 2 {print $4}')"
  if [[ "$avail_kb" =~ ^[0-9]+$ ]]; then
    if ((avail_kb < 512 * 1024)); then
      check_fail "only $((avail_kb / 1024)) MiB free for $QA"
    elif ((avail_kb < 2 * 1024 * 1024)); then
      check_warn "$((avail_kb / 1024)) MiB free for $QA"
    else
      check_ok "$((avail_kb / 1024 / 1024)) GiB free for $QA"
    fi
  fi
  mem_kb="$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo 2> /dev/null || true)"
  if [[ "$mem_kb" =~ ^[0-9]+$ ]]; then
    if ((mem_kb < 1024 * 1024)); then
      check_warn "$((mem_kb / 1024)) MiB of memory available; release builds may fail (DOXLAND_CORE_PROFILE=debug)"
    else
      check_ok "$((mem_kb / 1024)) MiB of memory available"
    fi
  fi
  for log in "$QA"/logs/*.log; do
    [[ -f "$log" ]] || continue
    if (($(stat -c %s "$log") > 200 * 1024 * 1024)); then
      check_warn "$log is over 200 MiB (truncate it while the part is stopped)"
    fi
  done
  return 0
}

pg_setting() {
  PGPASSFILE="$QA/secrets/pgpass" "$PSQL" -h "$QA/run" -p "$PG_PORT" -U doxland_admin -d doxland -tA -X \
    -c "SELECT setting FROM pg_settings WHERE name = '$1'" 2> /dev/null
}

doctor_round6() {
  printf 'key service and round 6\n'
  if [[ ! -x "$KEYD_BIN" ]]; then
    check_warn "keyd binary missing (stack.sh build keyd)"
  elif newer_than "$KEYD_BIN" "$ROOT/core/crates/doxland-keyd/src" "$ROOT/core/crates/doxland-seal/src" "$ROOT/core/Cargo.lock"; then
    check_warn "keyd sources are newer than $KEYD_BIN (stack.sh build keyd, then restart keyd and unseal)"
  else
    check_ok "keyd binary current"
  fi
  if [[ -f "$KEYD_DIR/keyring.dxk" ]]; then
    if [[ "$(stat -c %a "$KEYD_DIR")" == 700 && "$(stat -c %a "$KEYD_DIR/keyring.dxk")" == 600 ]]; then
      check_ok "QA keyring present, directory 0700, file 0600"
    else
      check_fail "the QA keyring or its directory is readable by others (chmod 700 $KEYD_DIR; chmod 600 $KEYD_DIR/keyring.dxk)"
    fi
    if [[ -f "$KEYD_UNSEAL" && "$(stat -c %a "$KEYD_UNSEAL")" == 600 ]]; then
      check_ok "QA unseal passphrase file is 0600"
    else
      check_fail "$KEYD_UNSEAL is missing or not 0600; keyd cannot be unsealed automatically"
    fi
  else
    check_warn "no QA keyring yet (stack.sh start keyd creates it)"
  fi
  if proc_running keyd; then
    case "$(keyd_state)" in
      unsealed) check_ok "keyd is unsealed" ;;
      sealed) check_fail "keyd is sealed: every service that seals data answers 503 (stack.sh keyd-ctl unseal)" ;;
      *) check_fail "keyd runs but does not answer on $(keyd_socket admin) (stack.sh restart keyd)" ;;
    esac
    if [[ "$(stat -c '%a %U' "$KEYD_RUN")" == "700 $(id -un)" ]]; then
      check_ok "keyd sockets sit in a 0700 directory of $(id -un)"
    else
      check_fail "$KEYD_RUN is not a 0700 directory of $(id -un); other users could reach the key service"
    fi
    local p
    for p in "${KEYD_PRINCIPALS[@]}" admin; do
      if [[ -S "$(keyd_socket "$p")" ]]; then check_ok "keyd socket $p present"; else check_fail "keyd socket $p missing (stack.sh restart keyd)"; fi
    done
  else
    check_warn "keyd is not running (stack.sh start keyd); core, web and tgbot stay sealed"
  fi
  local s="$QA/secrets" f
  for f in core.env web.env tgbot.env tgbot-migrate.env; do
    [[ -f "$s/$f" ]] || continue
    if env_value "$s/$f" DOXLAND_KEYD_SOCKET > /dev/null; then
      check_ok "$f names its keyd socket"
    else
      check_fail "$f lacks DOXLAND_KEYD_SOCKET (stack.sh start adds it)"
    fi
  done
  if env_value "$s/core.env" IP_PEPPER > /dev/null || env_value "$s/web.env" IP_PEPPER > /dev/null; then
    check_fail "core.env or web.env still sets IP_PEPPER; addresses are tagged with keyd's daily keys (stack.sh start removes it)"
  elif env_value "$s/edge.env" IP_PEPPER > /dev/null; then
    check_fail "edge.env still sets IP_PEPPER; the edge draws its pepper in memory and refuses it (stack.sh start removes it)"
  else
    check_ok "no service has a stored IP pepper"
  fi
  if [[ -f "$s/cards.env" ]]; then check_ok "cards.env present"; else check_fail "cards.env missing (stack.sh start generates it)"; fi
  if module_present cards; then
    if [[ ! -x "$CARDS_BIN" ]]; then
      check_warn "cards binary missing (stack.sh build cards)"
    elif newer_than "$CARDS_BIN" "$ROOT/cards/cmd" "$ROOT/cards/internal" "$ROOT/cards/go.mod" "$ROOT/cards/go.sum"; then
      check_warn "cards sources are newer than $CARDS_BIN (stack.sh build cards, then restart cards)"
    else
      check_ok "cards binary current"
    fi
    if cmp -s "$ROOT/cards/internal/fonts/banner-fonts.json" "$ROOT/web/resources/data/banner-fonts.json"; then
      check_ok "cards banner fonts match the client's file"
    else
      check_fail "cards/internal/fonts/banner-fonts.json differs from web/resources/data/banner-fonts.json (make cards-fonts)"
    fi
  fi
  if pg_running; then
    local name want got
    for name in log_statement:none log_min_duration_statement:-1 log_parameter_max_length:0 \
      log_parameter_max_length_on_error:0 log_connections: log_min_error_statement:panic log_error_verbosity:terse; do
      want="${name#*:}"
      got="$(pg_setting "${name%%:*}" || true)"
      if [[ "$got" == "$want" ]]; then
        check_ok "postgres ${name%%:*} = $want"
      else
        check_fail "postgres ${name%%:*} is '${got:-unknown}', want '$want' (stack.sh start postgres reloads infra/dev/postgres/doxland.conf)"
      fi
    done
  fi
}

doctor_public_host() {
  printf 'public host\n'
  local host
  if host="$(public_host_of)"; then
    check_ok "web, core, edge and tgbot agree on http://$host"
  else
    check_fail "APP_URL, DOXLAND_CORE_PUBLIC_BASE_URL, DOXLAND_EDGE_PUBLIC_HOST and DOXLAND_TG_PUBLIC_BASE_URL disagree (stack.sh public-host ${PUBLIC_HOSTS[0]})"
  fi
}

doctor_onion() {
  printf 'onion origin\n'
  local s="$QA/secrets" entry file name part value
  for entry in "${ONION_SETTINGS[@]}"; do
    IFS=: read -r file name part <<< "$entry"
    value="$(env_value "$s/$file" "$name" || true)"
    if [[ "$value" == "$QA_ONION_HOST" ]]; then
      check_ok "$part: $name is the QA onion host"
    else
      check_fail "$part: $name is '${value:-unset}', want the QA onion host (stack.sh start adds it; restart $part)"
    fi
  done
  if [[ "$(env_value "$s/edge.env" DOXLAND_EDGE_TRUSTED_PROXIES || true)" == "127.0.0.1/32" ]]; then
    check_ok "edge trusts 127.0.0.1/32, so onion requests can be sent straight to it"
  else
    check_fail "edge: DOXLAND_EDGE_TRUSTED_PROXIES must be 127.0.0.1/32 for onion requests"
  fi
}

cmd_public_host() {
  ensure_dirs
  lock_stack
  ensure_secrets
  if [[ $# -eq 0 ]]; then
    local current
    current="$(public_host_of)" ||
      die "APP_URL, DOXLAND_CORE_PUBLIC_BASE_URL, DOXLAND_EDGE_PUBLIC_HOST and DOXLAND_TG_PUBLIC_BASE_URL disagree; run stack.sh public-host ${PUBLIC_HOSTS[0]}"
    printf 'http://%s\n' "$current"
    return 0
  fi
  valid_public_host "$1" || die "public-host: one of ${PUBLIC_HOSTS[*]}"
  apply_public_host "$1"
}

file_mode() { stat -c %a "$1" 2> /dev/null; }

doctor_round7() {
  printf 'round 7: media worker, child-safety fake, pay keys\n'
  local s="$QA/secrets" token adapter
  if [[ -x "$MEDIA_BIN" ]]; then check_ok "media worker binary built"; else check_warn "media worker not built (stack.sh build media)"; fi
  if proc_running media; then
    if [[ -S "$MEDIA_SOCKET" && "$(file_mode "$MEDIA_SOCKET")" == 600 ]]; then
      check_ok "media socket $MEDIA_SOCKET is 0600"
    else
      check_fail "media socket missing or not 0600"
    fi
    if media_holds_network; then check_fail "a media worker process holds a network socket"; else check_ok "no media worker process holds a network socket"; fi
  fi
  if [[ "$(env_value "$s/core.env" DOXLAND_MEDIA_SOCKET || true)" == "$MEDIA_SOCKET" ]]; then
    check_ok "core names the media socket"
  else
    check_fail "core.env DOXLAND_MEDIA_SOCKET is not $MEDIA_SOCKET"
  fi
  if [[ -f "$s/childsafety.env" ]]; then
    if [[ "$(file_mode "$s/childsafety.env")" == 600 ]]; then check_ok "childsafety.env is 0600"; else check_fail "childsafety.env is not 0600"; fi
    token="$(env_value "$s/childsafety.env" DOXLAND_FAKES_CONTROL_TOKEN || true)"
    if ((${#token} >= 32)); then check_ok "child-safety control token is long enough"; else check_fail "child-safety control token shorter than 32 characters"; fi
    if [[ "$(env_value "$s/childsafety.env" DOXLAND_ENV || true)" == qa ]]; then check_ok "the child-safety fake runs as QA"; else check_fail "childsafety.env must set DOXLAND_ENV=qa"; fi
  else
    check_fail "childsafety.env missing (stack.sh start generates it)"
  fi
  if [[ -f "$CHILD_SAFETY_HASHES" ]]; then
    if [[ "$(file_mode "$CHILD_SAFETY_HASHES")" == 600 ]]; then check_ok "child-safety test hash file is 0600"; else check_fail "$CHILD_SAFETY_HASHES is not 0600"; fi
    if grep -qvE '^([0-9a-f]{64})?$' "$CHILD_SAFETY_HASHES"; then check_fail "the test hash file holds something other than SHA-256 hex lines"; else check_ok "the test hash file holds only SHA-256 lines"; fi
  fi
  adapter="$(env_value "$s/scanner.env" DOXLAND_CHILD_SAFETY_ADAPTER || true)"
  if [[ "$adapter" == tcp:127.0.0.1:21122 ]]; then check_ok "the scanner asks the QA fake adapter"; else check_fail "scanner.env DOXLAND_CHILD_SAFETY_ADAPTER is ${adapter:-unset}, not tcp:127.0.0.1:21122"; fi
  if [[ -f "$s/pay.env" ]]; then
    if [[ "$(env_value "$s/pay.env" DOXLAND_KEYD_SOCKET || true)" == "$(keyd_socket pay)" ]]; then check_ok "pay names its key service socket"; else check_fail "pay.env DOXLAND_KEYD_SOCKET is not $(keyd_socket pay)"; fi
  fi
  if proc_running childsafety && proc_running scanner; then
    if curl -s --max-time 2 http://127.0.0.1:21095/metrics 2> /dev/null | grep -qE '^doxland_scanner_child_safety_up 0(\.0)?$'; then
      check_warn "the scanner last found the child-safety adapter unavailable"
    else
      check_ok "the scanner reaches the child-safety adapter"
    fi
  fi
}

doctor_round8() {
  printf 'round 8: switches, messages gate, Brotli assets, seed helper\n'
  local s="$QA/secrets" entry file name value part got assets br
  for entry in "${ROUND8_SETTINGS[@]}"; do
    IFS=: read -r file name value part <<< "$entry"
    [[ -f "$s/$file" ]] || continue
    got="$(env_value "$s/$file" "$name" || true)"
    case "$name" in
      DOXLAND_MESSAGES | DOXLAND_NAV)
        if [[ "$got" == on ]]; then check_ok "$file $name is on"; elif [[ "$got" == off ]]; then check_warn "$file $name is off (QA runs with it on)"; else check_fail "$file $name is ${got:-unset}, not on or off (stack.sh start adds it)"; fi
        ;;
      *)
        if [[ "$got" =~ ^(0|[1-9][0-9]{0,4})$ ]]; then check_ok "$file $name is $got"; else check_fail "$file $name is ${got:-unset}, not a plain number"; fi
        ;;
    esac
  done
  if [[ "$(env_value "$s/core.env" DOXLAND_MESSAGES || true)" != "$(env_value "$s/tgbot.env" DOXLAND_MESSAGES || true)" ]]; then
    check_fail "core and tgbot disagree on DOXLAND_MESSAGES"
  fi
  if [[ -f "$ROOT/docs/crypto/records/messages-gate.json" ]]; then
    if python3 -I "$ROOT/infra/ci/messages_gate.py" "$ROOT/docs/crypto/records/messages-gate.json" "$ROOT/core/crates/doxland-messages/Cargo.lock" "$ROOT/docs/vectors/messages-v1.json" > /dev/null 2>&1; then
      check_ok "the messages gate record matches the locked releases and the vectors"
    else
      check_warn "the messages gate is closed (make messages-gate names the reason); QA runs with messages on regardless"
    fi
  else
    check_warn "no messages gate record yet (docs/crypto/records/messages-gate.json)"
  fi
  if [[ -d "$ROOT/web/public/build/assets" ]]; then
    assets=$(find "$ROOT/web/public/build/assets" -maxdepth 1 -type f \( -name '*.js' -o -name '*.css' -o -name '*.wasm' \) | wc -l)
    br=$(find "$ROOT/web/public/build/assets" -maxdepth 1 -type f -name '*.br' | wc -l)
    if ((assets > 0 && br >= assets)); then check_ok "every script, stylesheet and wasm asset has a Brotli sibling"; else check_warn "$br Brotli siblings for $assets assets (stack.sh build client)"; fi
  fi
  if [[ -x /snap/bin/chromium ]] && command -v node > /dev/null; then check_ok "chromium and node for the social seed"; else check_warn "chromium or node missing; stack.sh seed skips messages, crews and groups"; fi
}

cmd_doctor() {
  doctor_tools
  doctor_layout
  doctor_secrets
  doctor_public_host
  doctor_onion
  doctor_processes
  doctor_valkey
  doctor_migrations
  doctor_builds
  doctor_round6
  doctor_round7
  doctor_round8
  doctor_round10
  doctor_resources
  printf 'doctor: %d ok, %d warnings, %d failures\n' "$DOCTOR_OK" "$DOCTOR_WARN" "$DOCTOR_FAIL"
  [[ $DOCTOR_FAIL -eq 0 ]]
}

usage() {
  cat << EOF
usage: stack.sh start|stop|status|restart [part...]
       stack.sh wait [--timeout SECONDS] [part...]
       stack.sh logs [-f] [part...]
       stack.sh build [target...]
       stack.sh migrate [core|web|pay|tgbot]
       stack.sh pay-admin COMMAND...   (doxland-pay operator commands with pay.env, like doxland-pay-admin)
       stack.sh keyd-ctl COMMAND...    (doxland-keyd ctl on the QA admin socket; unseal reads the QA passphrase file)
       stack.sh seal-canary            (plant random canaries, back up, and search every QA file for readable copies)
       stack.sh seed
       stack.sh smoke [--drills]       (--drills stops keyd, scanner, media, valkey, pay and tgbot one by one, checks the fallbacks and starts them again)
       stack.sh smoke --prod           (the production-like checks through https://localhost:21443; needs web-prod edge-prod front)
       stack.sh durability [prod|dev]  (show or switch PostgreSQL and Valkey between production durability and the QA settings)
       stack.sh drill kek-restart|group-removal  (restarts keyd and compares the zero runs; removes a group member with the rotation flag withheld)
       stack.sh doctor
       stack.sh totp [admin|moderator]
       stack.sh public-host [127.0.0.1:21080|localhost:21080]
       stack.sh reset --yes
parts:   ${PARTS[*]}
         (a bare start starts the development parts; ${PROD_PARTS[*]} start only by name: make stack-prod)
targets: ${BUILDS[*]}
QA dir:  $QA
env:     DOXLAND_QA, DOXLAND_CORE_PROFILE (release|debug), DOXLAND_WEB_WORKERS (1-32),
         DOXLAND_START_TIMEOUT (5-600 s, default 30), DOXLAND_LOCK_TIMEOUT (default 1800 s), LINES_N,
         DOXLAND_QA_PUBLIC_HOST (${PUBLIC_HOSTS[*]}; applied by start and restart, then kept)
EOF
}

main() {
  local cmd="${1:-}"
  [[ $# -gt 0 ]] && shift
  case "$cmd" in
    start) cmd_start "$@" ;;
    stop) cmd_stop "$@" ;;
    status) cmd_status "$@" ;;
    restart) cmd_restart "$@" ;;
    wait) cmd_wait "$@" ;;
    reset) cmd_reset "$@" ;;
    logs) cmd_logs "$@" ;;
    build) cmd_build "$@" ;;
    migrate) cmd_migrate "$@" ;;
    pay-admin) cmd_pay_admin "$@" ;;
    keyd-ctl) cmd_keyd_ctl "$@" ;;
    seal-canary) cmd_seal_canary ;;
    seed) cmd_seed ;;
    smoke) cmd_smoke "$@" ;;
    durability) cmd_durability "$@" ;;
    drill) cmd_drill "$@" ;;
    doctor) cmd_doctor ;;
    totp) cmd_totp "$@" ;;
    public-host) cmd_public_host "$@" ;;
    -h | --help | help | "") usage ;;
    *)
      usage >&2
      exit 2
      ;;
  esac
}

main "$@"
