#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C.UTF-8

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROD="$ROOT/infra/prod"
QA_ONION_HOST=qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion

die() { printf 'check-prod-configs: %s\n' "$*" >&2; exit 1; }
info() { printf 'check-prod-configs: %s\n' "$*"; }

[[ $EUID -eq 0 ]] || die "run as root on a disposable host"
[[ "${DOXLAND_DISPOSABLE_HOST:-}" == yes ]] || die "set DOXLAND_DISPOSABLE_HOST=yes: this script rewrites the host's Apache and PostgreSQL configuration"

export DEBIAN_FRONTEND=noninteractive
apt-get install -y -q --no-install-recommends apache2 php8.3-fpm php8.3-cli > /dev/null
getent group doxland-websock > /dev/null || groupadd --system doxland-websock
id -u doxland-web > /dev/null 2>&1 || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin doxland-web
usermod -a -G doxland-websock doxland-web

install -d -m 0700 /etc/ssl/doxland
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=doxland.test \
  -keyout /etc/ssl/doxland/origin.key -out /etc/ssl/doxland/origin.pem 2> /dev/null
cp /etc/ssl/doxland/origin.pem /etc/ssl/doxland/cloudflare-origin-pull-ca.pem
bash "$PROD/apache/modules.sh" apply
printf 'Define DOXLAND_DOMAIN doxland.test\nDefine DOXLAND_ONION_HOST %s\n' "$QA_ONION_HOST" > /etc/apache2/conf-available/doxland-domain.conf
install -m 0644 "$PROD/apache/doxland-hardening.conf" /etc/apache2/conf-available/doxland-hardening.conf
install -m 0644 "$PROD/apache/doxland-public.conf" /etc/apache2/sites-available/doxland-public.conf
install -m 0644 "$PROD/apache/doxland-web-internal.conf" /etc/apache2/sites-available/doxland-web-internal.conf
install -m 0644 "$PROD/apache/doxland-onion.conf" /etc/apache2/sites-available/doxland-onion.conf
a2enconf -q doxland-domain doxland-hardening > /dev/null
a2ensite -q doxland-public doxland-web-internal doxland-onion > /dev/null
apache2ctl -t || die "apache rejected the doxland configuration"
apache2ctl -t 2>&1 | grep -q 'is not defined' && die "an Apache variable is undefined"
bash "$PROD/apache/modules.sh" check
info "apache configuration ok with provisioning's module list and the onion vhost"
install -m 0644 "$PROD/logrotate/doxland" /etc/logrotate.d/doxland
install -d -m 0750 -o root -g adm /var/log/apache2 /var/log/doxland
touch /var/log/apache2/doxland-error.log /var/log/apache2/doxland-web-error.log /var/log/doxland/check.log
logrotate --debug /etc/logrotate.conf > /dev/null 2>&1 || die "logrotate rejects the installed configuration (a log path listed twice stops the whole file)"
info "logrotate accepts doxland's rules next to the distribution's"

install -d -m 0755 /run/doxland-web /etc/doxland/php-fpm /etc/doxland/php
chown doxland-web:doxland-web /run/doxland-web
install -m 0644 "$PROD/php/doxland-web-fpm.conf" /etc/doxland/php-fpm/doxland-web-fpm.conf
install -m 0644 "$PROD/php/doxland-web.ini" /etc/doxland/php/doxland-web.ini
runuser -u doxland-web -- /usr/sbin/php-fpm8.3 --test --fpm-config /etc/doxland/php-fpm/doxland-web-fpm.conf --php-ini /etc/doxland/php/doxland-web.ini ||
  die "php-fpm rejected the pool configuration"
php8.3 -c "$PROD/php/doxland-web-cli.ini" -r 'exit(ini_get("allow_url_fopen") === "" || ini_get("allow_url_fopen") === "0" ? 0 : 1);' ||
  die "the CLI ini enables allow_url_fopen"
fpm_info="$(runuser -u doxland-web -- /usr/sbin/php-fpm8.3 --fpm-config /etc/doxland/php-fpm/doxland-web-fpm.conf --php-ini /etc/doxland/php/doxland-web.ini -i)"
for want in 'opcache.enable => On' 'opcache.validate_timestamps => Off' 'opcache.jit_buffer_size => 0' 'allow_url_fopen => Off'; do
  grep -qF "$want" <<< "$fpm_info" || die "php-fpm runs without: $want"
done
info "php-fpm configuration ok"

conf=/etc/postgresql/18/main
[[ -d "$conf" ]] || die "PostgreSQL 18 cluster missing"
install -m 0644 "$PROD/postgres/doxland.conf" "$conf/conf.d/doxland.conf"
install -m 0640 -o postgres -g postgres "$PROD/postgres/pg_hba.conf" "$conf/pg_hba.conf"
systemctl restart postgresql.service
{
  printf "\\\\set core_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set web_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set monitor_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set pay_owner_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set pay_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set tg_owner_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set tg_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set core_owner_password '%s'\n" "$(openssl rand -hex 20)"
  printf "\\\\set web_owner_password '%s'\n" "$(openssl rand -hex 20)"
  cat "$PROD/postgres/roles.sql" "$PROD/postgres/roles.sql" "$PROD/postgres/passwords.sql"
} | runuser -u postgres -- psql -X -q -d postgres -f - > /dev/null || die "role bootstrap failed"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT count(*) FROM pg_namespace WHERE nspname IN ('core', 'web', 'pay', 'tg')" | grep -qx 4 ||
  die "schemas missing after bootstrap"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT string_agg(nspname || ':' || pg_get_userbyid(nspowner), ',' ORDER BY nspname) FROM pg_namespace WHERE nspname IN ('pay', 'tg')" |
  grep -qx 'pay:doxland_pay_owner,tg:doxland_tg_owner' || die "pay and tg must belong to their owner roles"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT has_schema_privilege('doxland_pay', 'pay', 'USAGE') AND NOT has_schema_privilege('doxland_pay', 'pay', 'CREATE') AND has_schema_privilege('doxland_tg', 'tg', 'USAGE') AND NOT has_schema_privilege('doxland_tg', 'tg', 'CREATE') AND NOT has_schema_privilege('doxland_pay', 'tg', 'USAGE') AND NOT has_schema_privilege('doxland_tg', 'pay', 'USAGE') AND NOT has_schema_privilege('doxland_web', 'pay', 'USAGE') AND NOT has_schema_privilege('doxland_core', 'tg', 'USAGE')" |
  grep -qx t || die "runtime roles must use only their own schema and never create in it"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT bool_and(NOT rolsuper AND NOT rolcreatedb AND NOT rolcreaterole AND rolconnlimit = CASE WHEN rolname LIKE '%_owner' THEN 2 ELSE 24 END) FROM pg_roles WHERE rolname IN ('doxland_pay_owner', 'doxland_pay', 'doxland_tg_owner', 'doxland_tg')" |
  grep -qx t || die "pay and tg roles must be unprivileged with their connection limits"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT rolcanlogin AND NOT rolsuper AND pg_has_role('doxland_monitor', 'pg_monitor', 'MEMBER') AND NOT has_schema_privilege('doxland_monitor', 'core', 'USAGE') FROM pg_roles WHERE rolname = 'doxland_monitor'" | grep -qx t ||
  die "doxland_monitor must log in with pg_monitor only and no access to the core schema"
info "postgres configuration and idempotent bootstrap ok"
runuser -u postgres -- psql -X -At -d doxland -c "SELECT 'doxland-canary-literal-8128' AS stats_probe" > /dev/null
runuser -u postgres -- psql -X -At -d doxland -c "SET ROLE doxland_monitor; SELECT count(*) FILTER (WHERE query LIKE '%doxland-canary-literal%') = 0 AND count(*) FILTER (WHERE query LIKE '%stats_probe%') > 0 FROM stats.pg_stat_statements" |
  tail -n 1 | grep -qx t || die "pg_stat_statements must be readable by doxland_monitor and hold normalised statements without literal values"
info "pg_stat_statements on, normalised, readable by the monitor role only through pg_read_all_stats"

as_pg() {
  runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 -d doxland "$@" > /dev/null 2>&1
}
as_pg -c "SET ROLE doxland_core; CREATE TABLE core.audit_probe (id int PRIMARY KEY);
  CREATE FUNCTION core.audit_probe_refuse() RETURNS trigger LANGUAGE plpgsql AS \$\$BEGIN RAISE EXCEPTION 'append only'; END\$\$;
  CREATE TRIGGER audit_probe_append BEFORE UPDATE OR DELETE ON core.audit_probe FOR EACH ROW EXECUTE FUNCTION core.audit_probe_refuse();" ||
  die "the runtime role could not create the audit probe before the split"
runuser -u postgres -- psql -X -q -v forward=true -f "$PROD/postgres/split-roles.sql" > /dev/null || die "split-roles.sql failed"
[[ "$(runuser -u postgres -- psql -X -At -d doxland -c "SELECT string_agg(nspname || ':' || pg_get_userbyid(nspowner), ',' ORDER BY nspname) FROM pg_namespace WHERE nspname IN ('core', 'web')")" == core:doxland_core_owner,web:doxland_web_owner ]] ||
  die "core and web must belong to their owner roles after the split"
as_pg -c "SET ROLE doxland_core; INSERT INTO core.audit_probe VALUES (1)" || die "the runtime role lost DML after the split"
for stmt in "ALTER TABLE core.audit_probe DISABLE TRIGGER ALL" "DROP TRIGGER audit_probe_append ON core.audit_probe" \
  "DROP TABLE core.audit_probe" "DELETE FROM core.audit_probe" "CREATE TABLE core.audit_probe_2 (id int)"; do
  if as_pg -c "SET ROLE doxland_core; $stmt"; then
    die "after the split the runtime role may still: $stmt"
  fi
done
as_pg -c "BEGIN; SET LOCAL ROLE doxland_core_owner; ALTER TABLE core.audit_probe DISABLE TRIGGER ALL; ROLLBACK" ||
  die "the owner role cannot manage its tables"
as_pg -c "SET ROLE doxland_core_owner; CREATE TABLE core.audit_probe_2 (id int)" || die "the owner role cannot migrate"
as_pg -c "SET ROLE doxland_core; INSERT INTO core.audit_probe_2 VALUES (1)" || die "default privileges do not reach new tables"
runuser -u postgres -- psql -X -q -v forward=false -f "$PROD/postgres/split-roles.sql" > /dev/null || die "the reverse step failed"
[[ "$(runuser -u postgres -- psql -X -At -d doxland -c "SELECT pg_get_userbyid(nspowner) FROM pg_namespace WHERE nspname = 'core'")" == doxland_core ]] ||
  die "the reverse step must return core to doxland_core"
as_pg -c "DROP TABLE core.audit_probe, core.audit_probe_2; DROP FUNCTION core.audit_probe_refuse()" || die "cleanup failed"
info "role split: runtime roles keep DML only and cannot alter, disable or drop audit triggers; the reverse step restores ownership"
