#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C

PG_BIN="${DOXLAND_PG_BIN:-/usr/lib/postgresql/18/bin}"
PORT="${DOXLAND_RESTORE_PORT:-54329}"
KEYS="${DOXLAND_RESTORE_KEYS:-}"

die() { printf 'doxland-restore-test: %s\n' "$*" >&2; exit 1; }
info() { printf 'doxland-restore-test: %s\n' "$*"; }

[[ $# -eq 2 || $# -eq 3 ]] || die "usage: doxland-restore-test.sh BACKUP_DIR AGE_IDENTITY_FILE [DOXLAND_PAY_BINARY]"
BACKUP="$(cd "$1" && pwd)"
IDENTITY="$2"
PAY_BIN="${3:-}"
[[ -z "$PAY_BIN" || -x "$PAY_BIN" ]] || die "the doxland-pay binary is not executable"
[[ -f "$IDENTITY" ]] || die "identity file missing"
[[ "$(stat -c %a "$IDENTITY")" =~ ^[0-7]00$ ]] || die "identity file must not be readable by group or others"
for c in age zstd tar sha256sum; do command -v "$c" > /dev/null || die "missing command: $c"; done
for c in initdb pg_ctl pg_restore psql; do [[ -x "$PG_BIN/$c" ]] || die "missing $PG_BIN/$c"; done

(cd "$BACKUP" && sha256sum --quiet --strict -c SHA256SUMS) || die "checksum mismatch"
info "checksums match"
SPLIT=0
if grep -qx 'keys=separate' "$BACKUP/INFO"; then
  SPLIT=1
  [[ -n "$KEYS" ]] || die "this backup keeps its data keys apart; set DOXLAND_RESTORE_KEYS to the newest key backup directory"
  KEYS="$(cd "$KEYS" && pwd)"
  (cd "$KEYS" && sha256sum --quiet --strict -c SHA256SUMS) || die "key backup checksum mismatch"
  [[ "$(LC_ALL=C sort <(awk '{print $2}' "$KEYS/SHA256SUMS") | tr '\n' ' ')" == "INFO keys.dump.age " ]] || die "the key backup lists unexpected files"
  info "key backup checksums match"
fi

WORK="$(mktemp -d "${TMPDIR:-/tmp}/doxland-restore.XXXXXXXX")"
SOCK="$(mktemp -d /tmp/doxland-rt.XXXXXX)"
cleanup() {
  "$PG_BIN/pg_ctl" -D "$WORK/pg" -m immediate stop > /dev/null 2>&1 || true
  rm -rf -- "$WORK" "$SOCK"
}
trap cleanup EXIT
mkdir -p "$WORK/blobs"

age --decrypt --identity "$IDENTITY" --output "$WORK/database.dump" "$BACKUP/database.dump.age"
[[ $SPLIT -eq 0 ]] || age --decrypt --identity "$IDENTITY" --output "$WORK/keys.dump" "$KEYS/keys.dump.age"
age --decrypt --identity "$IDENTITY" "$BACKUP/blobs.tar.zst.age" | zstd -q -d | tar --extract --file=- --directory="$WORK/blobs" --no-same-owner --no-same-permissions
info "decrypted database dump and blob archive"

"$PG_BIN/initdb" -D "$WORK/pg" -U restore --auth=trust --encoding=UTF8 \
  --locale-provider=builtin --builtin-locale=C.UTF-8 --locale=C.UTF-8 > "$WORK/initdb.log" 2>&1
"$PG_BIN/pg_ctl" -D "$WORK/pg" -l "$WORK/postgres.log" -w -t 60 \
  -o "-c listen_addresses='' -c unix_socket_directories='$SOCK' -c port=$PORT -c fsync=off" start > /dev/null

superuser_sql() {
  "$PG_BIN/psql" -X -q -v ON_ERROR_STOP=1 -h "$SOCK" -p "$PORT" -U restore -d postgres -At "$@"
}

q() {
  PGOPTIONS='-c search_path=pg_catalog' "$PG_BIN/psql" -X -q -v ON_ERROR_STOP=1 -h "$SOCK" -p "$PORT" -U restorer -d doxland -At "$@"
}

printable() {
  LC_ALL=C tr -cd '\11\12\40-\176'
}

count() {
  local n
  n="$(q -c "$1")"
  [[ "$n" =~ ^[0-9]{1,19}$ ]] || die "a check query returned a non-numeric result"
  printf '%s' "$n"
}

superuser_sql -c "CREATE ROLE restorer LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS" \
  -c "CREATE ROLE doxland_core NOLOGIN NOSUPERUSER" -c "CREATE ROLE doxland_web NOLOGIN NOSUPERUSER" \
  -c "CREATE ROLE doxland_pay_owner NOLOGIN NOSUPERUSER" -c "CREATE ROLE doxland_pay NOLOGIN NOSUPERUSER" \
  -c "CREATE ROLE doxland_tg_owner NOLOGIN NOSUPERUSER" -c "CREATE ROLE doxland_tg NOLOGIN NOSUPERUSER" \
  -c "CREATE DATABASE doxland OWNER restorer TEMPLATE template0 ENCODING 'UTF8' LOCALE_PROVIDER builtin BUILTIN_LOCALE 'C.UTF-8' LOCALE 'C.UTF-8'"
restore_section() {
  if ! "$PG_BIN/pg_restore" --exit-on-error --no-owner --no-acl --no-security-labels --no-subscriptions --no-publications \
    "$@" -h "$SOCK" -p "$PORT" -U restorer -d doxland "$WORK/database.dump" >> "$WORK/restore.log" 2>&1; then
    tail -n 20 "$WORK/restore.log" | printable >&2
    die "pg_restore failed"
  fi
}
restore_section --section=pre-data --section=data
if [[ $SPLIT -eq 1 ]]; then
  if ! "$PG_BIN/pg_restore" --exit-on-error --data-only --no-owner --no-acl -h "$SOCK" -p "$PORT" -U restorer -d doxland \
    "$WORK/keys.dump" > "$WORK/keys.log" 2>&1; then
    tail -n 20 "$WORK/keys.log" | printable >&2
    die "restoring the key backup failed"
  fi
  info "data keys restored from the key backup"
fi
restore_section --section=post-data
info "database restored without superuser rights"

expect_zero() {
  local what="$1" n
  n="$(count "$2")"
  if [[ "$n" != "0" ]]; then
    printf 'FAIL  %s (%s)\n' "$what" "$n"
    fail=1
  else
    printf 'ok    %s\n' "$what"
  fi
}

has_table() {
  [[ "$(q -c "SELECT to_regclass('$1') IS NOT NULL")" == t ]]
}

fail=0
pastes="$(count 'SELECT count(*) FROM core.pastes')"
comments="$(count 'SELECT count(*) FROM core.comments')"
users="$(count 'SELECT count(*) FROM web.users')"
core_audit="$(count 'SELECT count(*) FROM core.mod_audit')"
web_audit="$(count 'SELECT count(*) FROM web.admin_audit')"
printf 'pastes %s, comments %s, users %s, audit rows %s/%s\n' "$pastes" "$comments" "$users" "$core_audit" "$web_audit"
for table in core.paste_revisions core.collections core.collection_items core.bookmarks core.appeals core.mod_notes core.trending core.daily_stats; do
  if has_table "$table"; then
    printf '%s %s\n' "${table#core.}" "$(count "SELECT count(*) FROM $table")"
  fi
done

if [[ -f "$BACKUP/TABLES" ]]; then
  restored="$(q -c "SELECT n.nspname || '.' || c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r', 'p') AND n.nspname IN ('core', 'web', 'pay', 'tg') ORDER BY 1" | LC_ALL=C sort -u)"
  absent="$(LC_ALL=C comm -23 "$BACKUP/TABLES" <(printf '%s\n' "$restored") | printable | head -n 20)"
  if [[ -n "$absent" ]]; then
    printf 'FAIL  tables listed at backup time but missing after the restore: %s\n' "${absent//$'\n'/ }"
    fail=1
  else
    printf 'ok    all %s tables listed at backup time were restored\n' "$(wc -l < "$BACKUP/TABLES")"
  fi
  want_core="$(sed -n 's/^core_migration=\([0-9]\{1,19\}\)$/\1/p' "$BACKUP/INFO")"
  want_web="$(sed -n 's/^web_migrations=\([0-9]\{1,9\}\)$/\1/p' "$BACKUP/INFO")"
  got_core="$(count 'SELECT coalesce(max(version), 0) FROM core._sqlx_migrations WHERE success')"
  got_web="$(count 'SELECT count(*) FROM web.migrations')"
  if [[ "$want_core" == "$got_core" && "$want_web" == "$got_web" ]]; then
    printf 'ok    migrations match the backup (core %s, web %s)\n' "$got_core" "$got_web"
  else
    printf 'FAIL  migrations differ from the backup (core %s/%s, web %s/%s)\n' "$got_core" "$want_core" "$got_web" "$want_web"
    fail=1
  fi
  for schema in pay tg; do
    want="$(sed -n "s/^${schema}_migration=\([0-9]\{1,9\}\)$/\1/p" "$BACKUP/INFO")"
    [[ -n "$want" ]] || continue
    got="$(count "SELECT coalesce(max(version), 0) FROM $schema.schema_migrations")"
    if [[ "$want" == "$got" ]]; then
      printf 'ok    %s migrations match the backup (%s)\n' "$schema" "$got"
    else
      printf 'FAIL  %s migrations differ from the backup (%s/%s)\n' "$schema" "$got" "$want"
      fail=1
    fi
  done
else
  info "backup predates the table manifest; table coverage not compared"
fi

if has_table tg.object_keys && has_table tg.users; then
  expect_zero "every Telegram user row has its data key" \
    "SELECT count(*) FROM tg.users u LEFT JOIN tg.object_keys k ON k.domain = 65 AND k.ref = encode(u.tag, 'hex') WHERE k.ref IS NULL"
fi
expect_zero "every paste blob has a blob row" \
  "SELECT count(*) FROM core.pastes p LEFT JOIN core.blobs b ON b.hash = p.blob_hash WHERE p.blob_hash IS NOT NULL AND b.hash IS NULL"
if has_table core.paste_revisions; then
  expect_zero "every live revision blob has a blob row" \
    "SELECT count(*) FROM core.paste_revisions r LEFT JOIN core.blobs b ON b.hash = r.blob_hash WHERE r.blob_hash IS NOT NULL AND b.hash IS NULL"
  expect_zero "tombstoned pastes keep no revisions" \
    "SELECT count(*) FROM core.paste_revisions r JOIN core.pastes p ON p.id = r.paste_id WHERE p.status = 'deleted'"
  expect_zero "superseded revisions lie below the current revision" \
    "SELECT count(*) FROM core.paste_revisions r JOIN core.pastes p ON p.id = r.paste_id WHERE r.rev >= p.revision"
  expect_zero "no blob still in use has a zero reference count" \
    "SELECT count(*) FROM core.blobs b WHERE b.refcount = 0 AND (EXISTS (SELECT 1 FROM core.pastes p WHERE p.blob_hash = b.hash) OR EXISTS (SELECT 1 FROM core.paste_revisions r WHERE r.blob_hash = b.hash))"
fi
if has_table core.collection_items; then
  expect_zero "collection items point at live pastes" \
    "SELECT count(*) FROM core.collection_items i JOIN core.pastes p ON p.id = i.paste_id WHERE p.status = 'deleted'"
fi
expect_zero "core audit chain is linked" \
  "SELECT count(*) FROM (SELECT seq, prev_hash, lag(hash) OVER (ORDER BY seq) AS prior FROM core.mod_audit) c WHERE (prior IS NULL AND seq <> (SELECT min(seq) FROM core.mod_audit)) OR (prior IS NOT NULL AND prior <> prev_hash)"
expect_zero "web audit chain is linked" \
  "SELECT count(*) FROM (SELECT seq, prev_hash, lag(hash) OVER (ORDER BY seq) AS prior FROM web.admin_audit) c WHERE (prior IS NULL AND seq <> (SELECT min(seq) FROM web.admin_audit)) OR (prior IS NOT NULL AND prior <> prev_hash)"
expect_zero "first audit rows start from the zero hash" \
  "SELECT count(*) FROM ((SELECT prev_hash FROM core.mod_audit ORDER BY seq LIMIT 1) UNION ALL (SELECT prev_hash FROM web.admin_audit ORDER BY seq LIMIT 1)) f WHERE prev_hash <> '\\x0000000000000000000000000000000000000000000000000000000000000000'::bytea"

chain_checks() {
  local schema="$1"
  expect_zero "$schema audit chain is linked" \
    "SELECT count(*) FROM (SELECT seq, prev_hash, lag(hash) OVER (ORDER BY seq) AS prior FROM $schema.audit) c WHERE (prior IS NULL AND seq <> (SELECT min(seq) FROM $schema.audit)) OR (prior IS NOT NULL AND prior <> prev_hash)"
  expect_zero "$schema audit chain starts from the zero hash" \
    "SELECT count(*) FROM (SELECT prev_hash FROM $schema.audit ORDER BY seq LIMIT 1) f WHERE prev_hash <> '\\x0000000000000000000000000000000000000000000000000000000000000000'::bytea"
}

if has_table pay.ledger_entries; then
  printf 'ledger transactions %s, orders %s, transfers %s, stars payments %s\n' "$(count 'SELECT count(*) FROM pay.ledger_txns')" \
    "$(count 'SELECT count(*) FROM pay.orders')" "$(count 'SELECT count(*) FROM pay.transfers')" "$(count 'SELECT count(*) FROM pay.stars_payments')"
  expect_zero "every ledger transaction sums to zero per currency" \
    "SELECT count(*) FROM (SELECT txn_id, currency FROM pay.ledger_entries GROUP BY txn_id, currency HAVING sum(amount) <> 0) t"
  expect_zero "every ledger transaction has at least two entries" \
    "SELECT count(*) FROM pay.ledger_txns t WHERE (SELECT count(*) FROM pay.ledger_entries e WHERE e.txn_id = t.id) < 2"
  expect_zero "entries use the currency of their account" \
    "SELECT count(*) FROM pay.ledger_entries e JOIN pay.ledger_accounts a ON a.id = e.account_id WHERE a.currency <> e.currency"
  expect_zero "stored balances equal the sum of their entries" \
    "SELECT count(*) FROM pay.ledger_balances b LEFT JOIN (SELECT account_id, sum(amount) AS total FROM pay.ledger_entries GROUP BY account_id) e ON e.account_id = b.account_id WHERE b.balance <> coalesce(e.total, 0)"
  expect_zero "balances stay within their bounds" \
    "SELECT count(*) FROM pay.ledger_balances WHERE (lower_bound IS NOT NULL AND balance < lower_bound) OR (upper_bound IS NOT NULL AND balance > upper_bound)"
  expect_zero "every ledger account has a balance row" \
    "SELECT count(*) FROM pay.ledger_accounts a LEFT JOIN pay.ledger_balances b ON b.account_id = a.id WHERE b.account_id IS NULL"
  chain_checks pay
fi
if has_table tg.audit; then
  chain_checks tg
fi
if [[ -n "$PAY_BIN" ]] && has_table pay.ledger_entries; then
  if env -i PATH=/usr/bin:/bin LANG=C.UTF-8 TZ=UTC DOXLAND_ENV=production \
    DOXLAND_PAY_DATABASE_URL="postgres://restorer@/doxland?host=$SOCK&port=$PORT&options=-c%20search_path%3Dpay" \
    "$PAY_BIN" invariants check > "$WORK/invariants.log" 2>&1; then
    printf 'ok    doxland-pay invariants check passes on the restored copy\n'
  else
    printf 'FAIL  doxland-pay invariants check on the restored copy:\n'
    tail -n 20 "$WORK/invariants.log" | printable
    fail=1
  fi
fi

missing=0
damaged=0
while IFS= read -r hex; do
  [[ "$hex" =~ ^[0-9a-f]{64}$ ]] || { damaged=$((damaged + 1)); continue; }
  file="$WORK/blobs/${hex:0:2}/${hex:2:2}/$hex.zst"
  if [[ ! -f "$file" ]]; then
    missing=$((missing + 1))
  elif ! zstd -q -t "$file" 2> /dev/null; then
    damaged=$((damaged + 1))
  fi
done < <(q -c "SELECT encode(hash, 'hex') FROM core.blobs WHERE storage = 'file' AND refcount > 0")
if [[ $missing -eq 0 && $damaged -eq 0 ]]; then
  printf 'ok    every referenced file blob is present and decompresses\n'
else
  printf 'FAIL  file blobs: %s missing, %s damaged\n' "$missing" "$damaged"
  fail=1
fi

if has_table core.photo_variants; then
  expect_zero "every photo variant belongs to a stored photo" \
    "SELECT count(*) FROM core.photo_variants v LEFT JOIN core.photos p ON p.paste_id = v.paste_id AND p.att_id = v.att_id WHERE p.att_id IS NULL"
  missing=0
  short=0
  while IFS='|' read -r hex bytes; do
    [[ "$hex" =~ ^[0-9a-f]{64}$ && "$bytes" =~ ^[0-9]{1,9}$ ]] || { short=$((short + 1)); continue; }
    file="$WORK/blobs/media/${hex:0:2}/$hex.dxm"
    if [[ ! -f "$file" ]]; then
      missing=$((missing + 1))
    elif (($(stat -c %s "$file") < bytes + 51 * ((bytes + 65535) / 65536))); then
      short=$((short + 1))
    fi
  done < <(q -c "SELECT encode(file_tag, 'hex') || '|' || stored_bytes FROM core.photo_variants")
  if [[ $missing -eq 0 && $short -eq 0 ]]; then
    printf 'ok    every photo variant has its sealed media file\n'
  else
    printf 'FAIL  media files: %s missing, %s shorter than their records\n' "$missing" "$short"
    fail=1
  fi
fi

[[ $fail -eq 0 ]] || die "restore test failed"
info "restore test passed for $(basename "$BACKUP")"
