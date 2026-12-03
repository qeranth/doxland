#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
QA="${DOXLAND_QA:-$HOME/.local/share/doxland-qa}"
VALKEY_VERSION=8.1.11
VALKEY_SHA256=db3642dfc2fb24e42313b9e9c1557cf0160acce3bf2cd366ce654ce291133b50
PGDG_FINGERPRINT=B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8

die() { printf 'setup-qa: %s\n' "$*" >&2; exit 1; }
info() { printf 'setup-qa: %s\n' "$*"; }

mkdir -p "$QA/bin" "$QA/etc"
chmod 700 "$QA"

setup_postgres() {
  if [[ ! -x /usr/lib/postgresql/18/bin/initdb ]]; then
    info "installing PostgreSQL 18"
    local key
    key="$(mktemp)"
    curl --silent --show-error --fail --proto '=https' --tlsv1.2 -o "$key" https://www.postgresql.org/media/keys/ACCC4CF8.asc
    gpg --batch --show-keys --with-colons "$key" | awk -F: '$1 == "fpr" {print $10}' | grep -qx "$PGDG_FINGERPRINT" ||
      die "PostgreSQL signing key fingerprint mismatch"
    sudo install -d -m 0755 /usr/share/postgresql-common/pgdg
    sudo install -m 0644 "$key" /usr/share/postgresql-common/pgdg/apt.postgresql.org.asc
    . /etc/os-release
    printf 'deb [signed-by=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc] https://apt.postgresql.org/pub/repos/apt %s-pgdg main\n' "$VERSION_CODENAME" |
      sudo tee /etc/apt/sources.list.d/pgdg.list > /dev/null
    sudo apt-get update -q
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends postgresql-18 postgresql-client-18
    sudo systemctl stop postgresql.service || true
  fi
}

setup_valkey() {
  if [[ ! -x "$QA/bin/valkey-server" ]]; then
    info "building Valkey $VALKEY_VERSION"
    local tmp
    tmp="$(mktemp -d)"
    curl --silent --show-error --fail --location --proto '=https' --tlsv1.2 -o "$tmp/valkey.tar.gz" \
      "https://github.com/valkey-io/valkey/archive/refs/tags/$VALKEY_VERSION.tar.gz"
    printf '%s  %s\n' "$VALKEY_SHA256" "$tmp/valkey.tar.gz" | sha256sum --quiet --strict -c - || die "Valkey checksum mismatch"
    tar -xzf "$tmp/valkey.tar.gz" -C "$tmp"
    make -C "$tmp/valkey-$VALKEY_VERSION" -j"$(nproc)" BUILD_TLS=no > /dev/null
    install -m 0755 "$tmp/valkey-$VALKEY_VERSION/src/valkey-server" "$tmp/valkey-$VALKEY_VERSION/src/valkey-cli" "$QA/bin/"
    rm -rf -- "$tmp"
  fi
}

setup_promtool() {
  [[ -x "$QA/bin/promtool" ]] && return 0
  if command -v promtool > /dev/null; then
    ln -sf "$(command -v promtool)" "$QA/bin/promtool"
    return 0
  fi
  if ! command -v apt-get > /dev/null || ! command -v dpkg-deb > /dev/null; then
    die "promtool missing and no apt-get to fetch it"
  fi
  info "fetching promtool from the distribution archive (verified against the signed package index)"
  local tmp pkg
  tmp="$(mktemp -d)"
  for pkg in promtool prometheus; do
    if (cd "$tmp" && apt-get download "$pkg" > /dev/null 2>&1); then
      dpkg-deb -x "$tmp/${pkg}_"*.deb "$tmp/root"
      if [[ -x "$tmp/root/usr/bin/promtool" ]]; then
        install -m 0755 "$tmp/root/usr/bin/promtool" "$QA/bin/promtool"
        rm -rf -- "$tmp"
        "$QA/bin/promtool" --version > /dev/null || die "the downloaded promtool does not run"
        return 0
      fi
    fi
  done
  rm -rf -- "$tmp"
  die "could not fetch promtool; install the promtool or prometheus package"
}

setup_php() {
  local php composer
  php="$(command -v php)" || die "php missing"
  composer="$(command -v composer)" || die "composer missing"
  install -m 0600 "$ROOT/infra/ci/php.ini" "$QA/etc/php.ini"
  printf '#!/usr/bin/env bash\nexport PHPRC=%q\nexec %q "$@"\n' "$QA/etc/php.ini" "$php" > "$QA/bin/php"
  printf '#!/usr/bin/env bash\nexport PHPRC=%q\nexport COMPOSER_HOME="${COMPOSER_HOME:-$HOME/.config/composer}"\nexec %q %q "$@"\n' \
    "$QA/etc/php.ini" "$php" "$composer" > "$QA/bin/composer"
  chmod 0755 "$QA/bin/php" "$QA/bin/composer"
}

parts=("$@")
[[ ${#parts[@]} -gt 0 ]] || parts=(postgres valkey)
stack=()
for p in "${parts[@]}"; do
  case "$p" in
    postgres) setup_postgres; stack+=(postgres) ;;
    valkey) setup_valkey; stack+=(valkey) ;;
    php) setup_php ;;
    promtool) setup_promtool ;;
    *) die "unknown part $p" ;;
  esac
done
if [[ ${#stack[@]} -gt 0 ]]; then
  "$ROOT/infra/dev/stack.sh" start "${stack[@]}"
fi
