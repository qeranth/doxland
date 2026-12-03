#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROD="$ROOT/infra/prod"
QA="${DOXLAND_QA:-}"
RELEASE=/opt/doxland/releases/ci
DOMAIN=doxland.test
FPM_ENV=/etc/doxland/web.env
FPM_PID=""

die() { printf 'check-prod-host: %s\n' "$*" >&2; exit 1; }
info() { printf 'check-prod-host: %s\n' "$*"; }

[[ $EUID -eq 0 ]] || die "run as root on a disposable host"
[[ "${DOXLAND_DISPOSABLE_HOST:-}" == yes ]] || die "set DOXLAND_DISPOSABLE_HOST=yes: this script installs a release under /opt/doxland and rewrites Apache"
[[ -n "$QA" && -f "$QA/secrets/web.env" ]] || die "DOXLAND_QA must name a QA directory whose stack started PostgreSQL and Valkey (infra/ci/setup-qa.sh postgres valkey php)"
[[ -f "$ROOT/web/vendor/autoload.php" && -f "$ROOT/web/public/build/manifest.json" ]] ||
  die "build web first: composer install --no-dev and make client-build"

cleanup() {
  [[ -z "$FPM_PID" ]] || kill "$FPM_PID" 2> /dev/null || true
}
trap cleanup EXIT

export DEBIAN_FRONTEND=noninteractive
apt-get install -y -q --no-install-recommends apache2 php8.3-fpm php8.3-cli php8.3-pgsql php8.3-intl php8.3-mbstring php8.3-xml php8.3-curl > /dev/null
getent group doxland-websock > /dev/null || groupadd --system doxland-websock
id -u doxland-web > /dev/null 2>&1 || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin doxland-web
usermod -a -G doxland-websock doxland-web
usermod -a -G doxland-websock www-data

info "installing the release copy of web under $RELEASE"
rm -rf -- "$RELEASE"
install -d -m 0755 "$RELEASE" /var/lib/doxland/web
cp -a "$ROOT/web" "$RELEASE/web"
rm -rf -- "$RELEASE/web/node_modules" "$RELEASE/web/bootstrap/cache"/*.php "$RELEASE/web/storage"
install -d -m 0750 -o doxland-web -g doxland-web /var/lib/doxland/web/storage /var/lib/doxland/web/storage/framework \
  /var/lib/doxland/web/storage/framework/cache /var/lib/doxland/web/storage/framework/sessions /var/lib/doxland/web/storage/logs
ln -s /var/lib/doxland/web/storage "$RELEASE/web/storage"
chown -R root:root "$RELEASE"
chmod -R go-w "$RELEASE"
ln -sfn "$RELEASE" /opt/doxland/current

install -d -m 0750 /etc/doxland
{
  grep -vE '^(APP_ENV|APP_DEBUG|APP_URL|SESSION_SECURE_COOKIE|LOG_CHANNEL|LOG_LEVEL|DOXLAND_KEYD_SOCKET)=' "$QA/secrets/web.env"
  printf '%s\n' APP_ENV=production APP_DEBUG=false "APP_URL=https://$DOMAIN" SESSION_SECURE_COOKIE=true LOG_CHANNEL=stderr LOG_LEVEL=info \
    DOXLAND_KEYD_SOCKET=/run/doxland-keyd/web.sock
} > "$FPM_ENV"
chmod 0640 "$FPM_ENV"
chgrp doxland-web "$FPM_ENV"

info "building the release caches as doxland-web"
install -d -m 0750 -o doxland-web -g doxland-web "$RELEASE/web/bootstrap/cache" "$RELEASE/web/compiled-views"
for cmd in config:cache route:cache view:cache event:cache; do
  (cd "$RELEASE/web" && runuser -u doxland-web -- env -i PATH=/usr/bin:/bin VIEW_COMPILED_PATH="$RELEASE/web/compiled-views" \
    bash -c 'set -a; . "$1"; set +a; shift; exec "$@"' cache "$FPM_ENV" php8.3 -c "$PROD/php/doxland-web-cli.ini" artisan "$cmd" --no-interaction > /dev/null) ||
    die "artisan $cmd failed"
done
chown -R root:root "$RELEASE/web/bootstrap/cache" "$RELEASE/web/compiled-views"

info "starting PHP-FPM with the production pool and ini"
install -d -m 0755 /run/doxland-web /etc/doxland/php-fpm /etc/doxland/php
chown doxland-web:doxland-web /run/doxland-web
install -m 0644 "$PROD/php/doxland-web-fpm.conf" /etc/doxland/php-fpm/doxland-web-fpm.conf
install -m 0644 "$PROD/php/doxland-web.ini" /etc/doxland/php/doxland-web.ini
env -i PATH=/usr/bin:/bin bash -c 'set -a; . "$1"; set +a; shift; exec "$@"' fpm "$FPM_ENV" \
  /usr/sbin/php-fpm8.3 --nodaemonize --force-stderr --fpm-config /etc/doxland/php-fpm/doxland-web-fpm.conf --php-ini /etc/doxland/php/doxland-web.ini &
FPM_PID=$!
for _ in $(seq 1 50); do
  [[ -S /run/doxland-web/fpm.sock ]] && break
  sleep 0.2
done
[[ -S /run/doxland-web/fpm.sock ]] || die "php-fpm did not open its socket"

info "configuring Apache with provisioning's module list and the internal vhost"
bash "$PROD/apache/modules.sh" apply
printf 'Define DOXLAND_DOMAIN %s\n' "$DOMAIN" > /etc/apache2/conf-available/doxland-domain.conf
install -m 0644 "$PROD/apache/doxland-hardening.conf" /etc/apache2/conf-available/doxland-hardening.conf
install -m 0644 "$PROD/apache/doxland-web-internal.conf" /etc/apache2/sites-available/doxland-web-internal.conf
a2enconf -q doxland-domain doxland-hardening > /dev/null
a2dissite -q 000-default default-ssl doxland-public > /dev/null 2>&1 || true
a2ensite -q doxland-web-internal > /dev/null
bash "$PROD/apache/modules.sh" check
apache2ctl -t > /dev/null 2>&1 || die "apache rejected the configuration"
systemctl restart apache2.service

type_of() {
  case "$1" in
    *.png) printf 'image/png' ;;
    *.svg) printf 'image/svg+xml' ;;
    *.ico) printf 'image/' ;;
    *.webmanifest) printf 'application/manifest+json' ;;
    *.txt) printf 'text/plain' ;;
    *.js | *.mjs) printf 'text/javascript' ;;
    *.css) printf 'text/css' ;;
    *.wasm) printf 'application/wasm' ;;
    *.woff2) printf 'font/woff2' ;;
    *.json) printf 'application/json' ;;
    *) printf '' ;;
  esac
}

info "sweeping every file under web/public through the internal vhost"
count=0
failures=()
while IFS= read -r file; do
  rel="${file#"$RELEASE/web/public"}"
  [[ "$rel" == /index.php || "$rel" == *.br ]] && continue
  read -r status ctype < <(curl -s -o /tmp/doxland-sweep.body -w '%{http_code} %{content_type}\n' --max-time 10 "http://127.0.0.1:21081$rel")
  want="$(type_of "$rel")"
  if [[ "$status" != 200 ]] || [[ -n "$want" && "$ctype" != "$want"* ]] || ! cmp -s /tmp/doxland-sweep.body "$file"; then
    failures+=("$rel $status ${ctype:-none}")
  fi
  count=$((count + 1))
done < <(find "$RELEASE/web/public" -type f | sort)
rm -f /tmp/doxland-sweep.body
((count >= 20)) || die "only $count public files found; is the client built?"
[[ ${#failures[@]} -eq 0 ]] || die "${#failures[@]} of $count public files are not served as released: ${failures[*]:0:10}"
info "$count public files served with status 200, their type and their bytes (/icons/ included)"

status="$(curl -s -o /dev/null -w '%{http_code}' --max-time 10 http://127.0.0.1:21081/up)"
[[ "$status" == 200 ]] || die "/up through Apache and PHP-FPM with the release caches answered $status"
info "/up answers 200 through PHP-FPM with the production caches"
