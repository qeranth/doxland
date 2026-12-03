#!/usr/bin/env bash
set -euo pipefail
umask 077
export LC_ALL=C

BACKUP_DIR="${DOXLAND_BACKUP_DIR:-/var/backups/doxland}"
RECIPIENTS="${DOXLAND_BACKUP_RECIPIENTS:-/etc/doxland/backup-recipients.txt}"
BLOB_DIR="${DOXLAND_BLOB_DIR:-/var/lib/doxland/blobs}"
PG_BIN="${DOXLAND_PG_BIN:-/usr/lib/postgresql/18/bin}"
DATABASE="${DOXLAND_DATABASE:-doxland}"
KEEP_DAILY="${DOXLAND_BACKUP_KEEP_DAILY:-14}"
KEEP_WEEKLY="${DOXLAND_BACKUP_KEEP_WEEKLY:-8}"
MAX_AGE_HOURS="${DOXLAND_BACKUP_MAX_AGE_HOURS:-36}"
DUMP_AS="${DOXLAND_BACKUP_DUMP_AS:-postgres}"
TEXTFILE_DIR="${DOXLAND_BACKUP_TEXTFILE_DIR:-}"
LOCK_WAIT="${DOXLAND_BACKUP_LOCK_WAIT:-600}"
KEYRING="${DOXLAND_KEYRING:-/var/lib/doxland-keyd/keyring.dxk}"
KEEP_KEY_DAYS="${DOXLAND_BACKUP_KEEP_KEY_DAYS:-7}"
KEEP_KEYRINGS="${DOXLAND_BACKUP_KEEP_KEYRINGS:-14}"
NAME_RE='^[0-9]{8}T[0-9]{6}Z$'
KEYRING_RE='^keyring-([0-9]{1,19})-[0-9]{8}T[0-9]{6}Z\.dxk\.age$'
SNAPSHOT_RE='^[0-9A-F]{8}-[0-9A-F]{8}-[0-9]{1,10}$'
TABLE_RE='^(core|web|pay|tg)\.[a-z_][a-z0-9_]{0,62}$'
KEY_TABLES='*.object_keys'
DERIVED_TABLES=(core.search_index core.similar_index)

die() { printf 'doxland-backup: %s\n' "$*" >&2; exit 1; }
info() { printf 'doxland-backup: %s\n' "$*"; }

need() {
  local c
  for c in "$@"; do
    command -v "$c" > /dev/null 2>&1 || die "missing command: $c"
  done
}

validate_settings() {
  [[ "$KEEP_DAILY" =~ ^[0-9]{1,4}$ && "$KEEP_DAILY" -ge 1 ]] || die "DOXLAND_BACKUP_KEEP_DAILY must be a number of at least 1"
  [[ "$KEEP_WEEKLY" =~ ^[0-9]{1,4}$ ]] || die "DOXLAND_BACKUP_KEEP_WEEKLY must be a number"
  [[ "$MAX_AGE_HOURS" =~ ^[0-9]{1,5}$ && "$MAX_AGE_HOURS" -ge 1 ]] || die "DOXLAND_BACKUP_MAX_AGE_HOURS must be a number of at least 1"
  [[ "$LOCK_WAIT" =~ ^[0-9]{1,5}$ ]] || die "DOXLAND_BACKUP_LOCK_WAIT must be a number of seconds"
  [[ "$KEEP_KEY_DAYS" =~ ^[0-9]{1,3}$ && "$KEEP_KEY_DAYS" -ge 1 ]] || die "DOXLAND_BACKUP_KEEP_KEY_DAYS must be a number of at least 1"
  [[ "$KEEP_KEYRINGS" =~ ^[0-9]{1,3}$ && "$KEEP_KEYRINGS" -ge 1 ]] || die "DOXLAND_BACKUP_KEEP_KEYRINGS must be a number of at least 1"
  [[ "$KEYRING" == /* && "$KEYRING" != *..* ]] || die "DOXLAND_KEYRING must be an absolute path"
  [[ "$DATABASE" =~ ^[a-z_][a-z0-9_]{0,62}$ ]] || die "DOXLAND_DATABASE must be a plain PostgreSQL identifier"
  [[ "$DUMP_AS" == "-" || "$DUMP_AS" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "DOXLAND_BACKUP_DUMP_AS must be a user name or -"
  [[ "$BACKUP_DIR" == /* && "$BACKUP_DIR" != *..* ]] || die "DOXLAND_BACKUP_DIR must be an absolute path"
  [[ -z "$TEXTFILE_DIR" || ("$TEXTFILE_DIR" == /* && "$TEXTFILE_DIR" != *..*) ]] || die "DOXLAND_BACKUP_TEXTFILE_DIR must be an absolute path"
}

acquire_lock() {
  mkdir -p "$BACKUP_DIR"
  chmod 700 "$BACKUP_DIR"
  exec 9> "$BACKUP_DIR/.lock"
  if ! flock -n 9; then
    info "another doxland-backup run holds $BACKUP_DIR/.lock; waiting up to ${LOCK_WAIT}s"
    flock -w "$LOCK_WAIT" 9 || die "gave up waiting for $BACKUP_DIR/.lock"
  fi
}

backups() {
  local d
  [[ -d "$BACKUP_DIR" ]] || return 0
  for d in "$BACKUP_DIR"/*; do
    [[ -d "$d" && ! -L "$d" ]] || continue
    if [[ "$(basename "$d")" =~ $NAME_RE ]]; then
      printf '%s\n' "$(basename "$d")"
    fi
  done | sort
}

run_pg_dump() {
  if [[ "$DUMP_AS" == "-" ]]; then
    "$PG_BIN/pg_dump" "$@"
  else
    setpriv --reuid="$DUMP_AS" --regid="$DUMP_AS" --init-groups -- "$PG_BIN/pg_dump" "$@"
  fi
}

run_psql() {
  if [[ "$DUMP_AS" == "-" ]]; then
    "$PG_BIN/psql" -X -q -At "$@"
  else
    setpriv --reuid="$DUMP_AS" --regid="$DUMP_AS" --init-groups -- "$PG_BIN/psql" -X -q -At "$@"
  fi
}

check_recipients() {
  [[ -s "$RECIPIENTS" ]] || die "no recipients in $RECIPIENTS"
  local line count=0
  while IFS= read -r line || [[ -n "$line" ]]; do
    [[ -z "$line" ]] && continue
    [[ "$line" =~ ^age1[0-9a-z]{58}$ ]] || die "recipient file holds something other than age public keys"
    count=$((count + 1))
  done < "$RECIPIENTS"
  [[ $count -ge 1 && $count -le 16 ]] || die "between 1 and 16 recipients are needed in $RECIPIENTS"
}

write_metrics() {
  [[ -n "$TEXTFILE_DIR" && -d "$TEXTFILE_DIR" ]] || return 0
  local name="$1" tmp
  shift
  tmp="$(mktemp "$TEXTFILE_DIR/.$name.XXXXXX")" || return 0
  printf '%s\n' "$@" > "$tmp"
  chmod 0644 "$tmp"
  mv -f -- "$tmp" "$TEXTFILE_DIR/$name.prom"
}

estimate_bytes() {
  local db blobs
  db="$(run_psql --dbname="$DATABASE" -c "SELECT pg_database_size(current_database())" 2> /dev/null || true)"
  [[ "$db" =~ ^[0-9]+$ ]] || db=0
  blobs="$(du -sb -- "$BLOB_DIR" 2> /dev/null | awk '{print $1}')"
  [[ "$blobs" =~ ^[0-9]+$ ]] || blobs=0
  printf '%s' "$((db + blobs))"
}

check_space() {
  local need free
  need="$(estimate_bytes)"
  free="$(df -PB1 -- "$BACKUP_DIR" | awk 'NR == 2 {print $4}')"
  [[ "$free" =~ ^[0-9]+$ ]] || die "cannot read the free space of $BACKUP_DIR"
  if ((free < need + 1024 * 1024 * 1024)); then
    die "only $((free / 1024 / 1024)) MiB free in $BACKUP_DIR; a backup of up to $((need / 1024 / 1024)) MiB plus 1 GiB of headroom is needed"
  fi
}

verify_one() {
  local dir="$1" f name listed
  name="$(basename "$dir")"
  [[ -f "$dir/SHA256SUMS" && -f "$dir/INFO" ]] || die "$name: SHA256SUMS or INFO missing"
  listed="$(awk '{print $2}' "$dir/SHA256SUMS" | LC_ALL=C sort)"
  [[ "$listed" == $'INFO\nTABLES\nblobs.tar.zst.age\ndatabase.dump.age' || "$listed" == $'INFO\nblobs.tar.zst.age\ndatabase.dump.age' ]] ||
    die "$name: SHA256SUMS lists unexpected files"
  (cd "$dir" && sha256sum --quiet --strict -c SHA256SUMS) || die "$name: checksum mismatch"
  for f in database.dump.age blobs.tar.zst.age; do
    [[ -s "$dir/$f" && ! -L "$dir/$f" ]] || die "$name: $f empty or a link"
    [[ "$(head -c 21 "$dir/$f")" == "age-encryption.org/v1" ]] || die "$name: $f is not an age file"
  done
  grep -qxE 'format=(1|2)' "$dir/INFO" || die "$name: unknown backup format"
  if grep -qx 'keys=separate' "$dir/INFO"; then
    verify_keys "$BACKUP_DIR/keys/$name" "$name"
  fi
  if [[ "$listed" == *TABLES* ]]; then
    [[ -s "$dir/TABLES" && ! -L "$dir/TABLES" ]] || die "$name: TABLES empty or a link"
    if grep -vqE "$TABLE_RE" "$dir/TABLES"; then
      die "$name: TABLES names something other than core, web, pay and tg tables"
    fi
    LC_ALL=C sort -c -u "$dir/TABLES" 2> /dev/null || die "$name: TABLES is not a sorted list without repeats"
  fi
}

verify_keys() {
  local dir="$1" name="$2"
  [[ -d "$dir" && ! -L "$dir" ]] || die "$name: its key backup is missing"
  [[ "$(awk '{print $2}' "$dir/SHA256SUMS" 2> /dev/null | sort | tr '\n' ' ')" == "INFO keys.dump.age " ]] ||
    die "$name: the key backup lists unexpected files"
  (cd "$dir" && sha256sum --quiet --strict -c SHA256SUMS) || die "$name: key backup checksum mismatch"
  [[ "$(head -c 21 "$dir/keys.dump.age")" == "age-encryption.org/v1" ]] || die "$name: the key backup is not an age file"
}

schema_manifest() {
  local out="$1" core web schema version
  run_psql --dbname="$DATABASE" -c "SELECT n.nspname || '.' || c.relname FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r', 'p') AND n.nspname IN ('core', 'web', 'pay', 'tg') ORDER BY 1" |
    LC_ALL=C sort -u > "$out/TABLES" || die "cannot list the core, web, pay and tg tables"
  [[ -s "$out/TABLES" ]] || die "the database has no core or web tables"
  if grep -vqE "$TABLE_RE" "$out/TABLES"; then
    die "a table name is outside the expected pattern"
  fi
  core="$(run_psql --dbname="$DATABASE" -c "SELECT coalesce(max(version), 0) FROM core._sqlx_migrations WHERE success")" ||
    die "cannot read the core migration version"
  web="$(run_psql --dbname="$DATABASE" -c "SELECT count(*) FROM web.migrations")" || die "cannot read the web migrations"
  [[ "$core" =~ ^[0-9]{1,19}$ && "$web" =~ ^[0-9]{1,9}$ ]] || die "unexpected migration state"
  printf 'core_migration=%s\nweb_migrations=%s\n' "$core" "$web"
  for schema in pay tg; do
    grep -qx "$schema.schema_migrations" "$out/TABLES" || continue
    version="$(run_psql --dbname="$DATABASE" -c "SELECT coalesce(max(version), 0) FROM $schema.schema_migrations")" ||
      die "cannot read the $schema migration version"
    [[ "$version" =~ ^[0-9]{1,9}$ ]] || die "unexpected $schema migration state"
    printf '%s_migration=%s\n' "$schema" "$version"
  done
}

SNAPSHOT_IN=""
SNAPSHOT_OUT=""
SNAPSHOT_ID=""
CLEANUP=()

open_snapshot() {
  coproc SNAPSHOT { run_psql --dbname="$DATABASE" -v ON_ERROR_STOP=1; }
  SNAPSHOT_IN="${SNAPSHOT[1]}"
  SNAPSHOT_OUT="${SNAPSHOT[0]}"
  printf 'BEGIN ISOLATION LEVEL SERIALIZABLE, READ ONLY, DEFERRABLE;\nSELECT pg_export_snapshot();\n' >&"$SNAPSHOT_IN"
  IFS= read -r -t 600 SNAPSHOT_ID <&"$SNAPSHOT_OUT" || die "no snapshot from PostgreSQL"
  [[ "$SNAPSHOT_ID" =~ $SNAPSHOT_RE ]] || die "unexpected snapshot id from PostgreSQL"
}

close_snapshot() {
  [[ -n "$SNAPSHOT_IN" ]] || return 0
  printf 'COMMIT;\n\\q\n' 1>&"$SNAPSHOT_IN" 2> /dev/null || true
  exec {SNAPSHOT_IN}>&- {SNAPSHOT_OUT}<&-
  wait "${SNAPSHOT_PID:-}" 2> /dev/null || true
  SNAPSHOT_IN=""
}

keyring_revision() {
  local file="$1" hex
  [[ -f "$file" && ! -L "$file" ]] || return 1
  case "$(head -c 5 "$file" | od -An -tx1 | tr -d ' \n')" in
    44584b5201 | 44584b5202) ;;
    *) return 1 ;;
  esac
  hex="$(od -An -tx1 -j21 -N8 "$file" | tr -d ' \n')"
  [[ "$hex" =~ ^[0-9a-f]{16}$ ]] || return 1
  printf '%s' "$((16#$hex))"
}

keyrings() {
  local f
  [[ -d "$BACKUP_DIR/keyring" ]] || return 0
  for f in "$BACKUP_DIR"/keyring/*; do
    if [[ -f "$f" && ! -L "$f" && "$(basename "$f")" =~ $KEYRING_RE ]]; then
      printf '%s %s\n' "${BASH_REMATCH[1]}" "$(basename "$f")"
    fi
  done | sort -n -k1,1 -k2,2
}

copy_keyring() {
  local stamp="$1" revision newest
  [[ -f "$KEYRING" ]] || {
    info "no keyring at $KEYRING yet; nothing to copy"
    return 0
  }
  revision="$(keyring_revision "$KEYRING")" || die "$KEYRING is not a keyring file"
  install -d -m 0700 "$BACKUP_DIR/keyring"
  newest="$(keyrings | tail -n 1 | awk '{print $1}')"
  [[ "$newest" == "$revision" ]] && return 0
  age --encrypt --recipients-file "$RECIPIENTS" --output "$BACKUP_DIR/keyring/.keyring-$revision-$stamp.tmp" "$KEYRING" ||
    die "keyring copy failed"
  mv -T -- "$BACKUP_DIR/keyring/.keyring-$revision-$stamp.tmp" "$BACKUP_DIR/keyring/keyring-$revision-$stamp.dxk.age"
  info "copied keyring revision $revision"
  local all=() i
  mapfile -t all < <(keyrings | awk '{print $2}')
  for ((i = 0; i < ${#all[@]} - KEEP_KEYRINGS; i++)); do
    rm -f -- "$BACKUP_DIR/keyring/${all[i]}"
  done
}

key_backups() {
  local d
  [[ -d "$BACKUP_DIR/keys" ]] || return 0
  for d in "$BACKUP_DIR"/keys/*; do
    if [[ -d "$d" && ! -L "$d" && "$(basename "$d")" =~ $NAME_RE ]]; then
      basename "$d"
    fi
  done | sort
}

prune_keys() {
  local cutoff name created
  cutoff=$(($(date -u +%s) - KEEP_KEY_DAYS * 86400))
  while IFS= read -r name; do
    created="$(date -u -d "${name:0:4}-${name:4:2}-${name:6:2}T${name:9:2}:${name:11:2}:${name:13:2}Z" +%s)"
    if ((created < cutoff)); then
      rm -rf -- "${BACKUP_DIR:?}/keys/$name"
      info "pruned key backup $name"
    fi
  done < <(key_backups)
  find "$BACKUP_DIR/keys" -maxdepth 1 -name '.partial-*' -mmin +720 -exec rm -rf -- {} + 2> /dev/null || true
}

cmd_create() {
  need age zstd tar setpriv sha256sum flock du df od
  [[ -x "$PG_BIN/pg_dump" ]] || die "pg_dump missing in $PG_BIN"
  [[ -d "$BLOB_DIR" ]] || die "blob directory $BLOB_DIR missing"
  check_recipients
  acquire_lock
  check_space
  local stamp work final started
  started="$(date -u +%s)"
  stamp="$(date -u +%Y%m%dT%H%M%SZ)"
  work="$BACKUP_DIR/.partial-$stamp"
  final="$BACKUP_DIR/$stamp"
  [[ -e "$final" || -e "$work" ]] && die "backup $stamp already exists"
  mkdir -m 700 "$work"
  CLEANUP=("$work")
  trap 'rm -rf -- "${CLEANUP[@]}"' EXIT
  local migrations keys="$BACKUP_DIR/keys/.partial-$stamp" derived=() t
  migrations="$(schema_manifest "$work")"
  install -d -m 0700 "$BACKUP_DIR/keys"
  mkdir -m 700 "$keys"
  CLEANUP+=("$keys")
  trap 'close_snapshot; rm -rf -- "${CLEANUP[@]}"' EXIT
  open_snapshot
  for t in "${DERIVED_TABLES[@]}"; do derived+=("--exclude-table-data=$t"); done
  run_pg_dump --format=custom --compress=zstd:3 --snapshot="$SNAPSHOT_ID" --dbname="$DATABASE" \
    "--exclude-table-data=$KEY_TABLES" "${derived[@]}" |
    age --encrypt --recipients-file "$RECIPIENTS" --output "$work/database.dump.age" ||
    die "database dump failed"
  run_pg_dump --format=custom --compress=zstd:3 --snapshot="$SNAPSHOT_ID" --dbname="$DATABASE" --data-only \
    "--table=$KEY_TABLES" |
    age --encrypt --recipients-file "$RECIPIENTS" --output "$keys/keys.dump.age" ||
    die "key dump failed"
  close_snapshot
  printf 'format=2\ncreated=%s\nmain=%s\n' "$stamp" "$stamp" > "$keys/INFO"
  (cd "$keys" && sha256sum keys.dump.age INFO > SHA256SUMS)
  tar --create --file=- --directory="$BLOB_DIR" --numeric-owner --sort=name --warning=no-file-changed . |
    zstd -q -3 -T2 |
    age --encrypt --recipients-file "$RECIPIENTS" --output "$work/blobs.tar.zst.age" ||
    die "blob archive failed"
  {
    printf 'format=2\n'
    printf 'created=%s\n' "$stamp"
    printf 'keys=separate\n'
    printf 'database=%s\n' "$DATABASE"
    printf 'pg_dump=%s\n' "$("$PG_BIN/pg_dump" --version | awk '{print $3}')"
    printf '%s\n' "$migrations"
  } > "$work/INFO"
  (cd "$work" && sha256sum database.dump.age blobs.tar.zst.age INFO TABLES > SHA256SUMS)
  verify_one "$work"
  sync -f "$work/SHA256SUMS" "$keys/SHA256SUMS"
  mv -T -- "$keys" "$BACKUP_DIR/keys/$stamp"
  mv -T -- "$work" "$final"
  sync -f "$BACKUP_DIR"
  trap - EXIT
  copy_keyring "$stamp"
  prune_keys
  local size duration
  size="$(du -sb -- "$final" | awk '{print $1}')"
  duration=$(($(date -u +%s) - started))
  write_metrics doxland_backup_create \
    '# HELP doxland_backup_last_created_timestamp_seconds Unix time of the newest complete backup.' \
    '# TYPE doxland_backup_last_created_timestamp_seconds gauge' \
    "doxland_backup_last_created_timestamp_seconds $(date -u +%s)" \
    '# HELP doxland_backup_last_size_bytes Size of the newest backup directory.' \
    '# TYPE doxland_backup_last_size_bytes gauge' \
    "doxland_backup_last_size_bytes $size" \
    '# HELP doxland_backup_last_duration_seconds Duration of the newest backup run.' \
    '# TYPE doxland_backup_last_duration_seconds gauge' \
    "doxland_backup_last_duration_seconds $duration"
  info "created $final ($((size / 1024 / 1024)) MiB in ${duration}s)"
  prune_locked
}

verify_newest() {
  local newest
  newest="$(backups | tail -n 1)"
  [[ -n "$newest" ]] || die "no backups in $BACKUP_DIR"
  verify_one "$BACKUP_DIR/$newest"
  local created now age_h
  created="$(date -u -d "${newest:0:4}-${newest:4:2}-${newest:6:2}T${newest:9:2}:${newest:11:2}:${newest:13:2}Z" +%s)"
  now="$(date -u +%s)"
  ((created <= now + 300)) || die "newest backup $newest lies in the future; check the clock"
  age_h=$(((now - created) / 3600))
  [[ $age_h -le $MAX_AGE_HOURS ]] || die "newest backup $newest is ${age_h}h old"
  printf '%s %s\n' "$newest" "$((now - created))"
}

cmd_verify() {
  need sha256sum
  local result status=0 newest age
  result="$(verify_newest)" || status=$?
  if [[ $status -ne 0 ]]; then
    write_metrics doxland_backup_verify \
      '# HELP doxland_backup_last_verify_success 1 when the newest backup passed verification.' \
      '# TYPE doxland_backup_last_verify_success gauge' \
      'doxland_backup_last_verify_success 0'
    exit "$status"
  fi
  read -r newest age <<< "$result"
  write_metrics doxland_backup_verify \
    '# HELP doxland_backup_last_verify_success 1 when the newest backup passed verification.' \
    '# TYPE doxland_backup_last_verify_success gauge' \
    'doxland_backup_last_verify_success 1' \
    '# HELP doxland_backup_last_verified_timestamp_seconds Unix time of the last successful verification.' \
    '# TYPE doxland_backup_last_verified_timestamp_seconds gauge' \
    "doxland_backup_last_verified_timestamp_seconds $(date -u +%s)" \
    '# HELP doxland_backup_newest_age_seconds Age of the newest backup when it was verified.' \
    '# TYPE doxland_backup_newest_age_seconds gauge' \
    "doxland_backup_newest_age_seconds $age"
  info "newest backup $newest verified ($((age / 3600))h old)"
}

prune_locked() {
  local all=() keep=() name week i
  mapfile -t all < <(backups)
  local n=${#all[@]}
  declare -A weeks=()
  for ((i = n - 1; i >= 0; i--)); do
    name="${all[i]}"
    if [[ $((n - 1 - i)) -lt $KEEP_DAILY ]]; then
      keep+=("$name")
      continue
    fi
    week="$(date -u -d "${name:0:4}-${name:4:2}-${name:6:2}" +%G-%V)"
    if [[ -z "${weeks[$week]:-}" && ${#weeks[@]} -lt $KEEP_WEEKLY ]]; then
      weeks[$week]=1
      keep+=("$name")
    fi
  done
  [[ ${#keep[@]} -ge 1 || $n -eq 0 ]] || die "pruning would remove every backup; refusing"
  for name in "${all[@]}"; do
    if [[ " ${keep[*]} " != *" $name "* ]]; then
      rm -rf -- "${BACKUP_DIR:?}/$name"
      info "pruned $name"
    fi
  done
  find "$BACKUP_DIR" -maxdepth 1 -name '.partial-*' -mmin +720 -exec rm -rf -- {} +
}

cmd_prune() {
  acquire_lock
  prune_locked
  prune_keys
}

cmd_prune_keyring() {
  [[ "${1:-}" == --before && "${2:-}" =~ ^[0-9]{1,19}$ && $# -eq 2 ]] || die "usage: doxland-backup prune-keyring --before REVISION"
  acquire_lock
  local revision name removed=0
  while read -r revision name; do
    if ((revision < $2)); then
      rm -f -- "$BACKUP_DIR/keyring/$name"
      removed=$((removed + 1))
    fi
  done < <(keyrings)
  info "removed $removed keyring copies older than revision $2"
}

cmd_list() {
  backups
  key_backups | sed 's/^/keys /'
  keyrings | awk '{print "keyring " $2}'
}

validate_settings
case "${1:-}" in
  create) cmd_create ;;
  verify) cmd_verify ;;
  prune) cmd_prune ;;
  prune-keyring)
    shift
    cmd_prune_keyring "$@"
    ;;
  list) cmd_list ;;
  *)
    printf 'usage: doxland-backup create|verify|prune|prune-keyring --before REVISION|list\n' >&2
    exit 2
    ;;
esac
