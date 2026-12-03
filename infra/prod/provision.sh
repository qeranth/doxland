#!/usr/bin/env bash
set -euo pipefail
umask 022

PROD="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VALKEY_VERSION=8.1.11
VALKEY_SHA256=db3642dfc2fb24e42313b9e9c1557cf0160acce3bf2cd366ce654ce291133b50
VALKEY_URL="https://github.com/valkey-io/valkey/archive/refs/tags/$VALKEY_VERSION.tar.gz"
UV_VERSION=0.12.12
UV_SHA256=ab9b309d4586403f024e100abaceb396616e178a553e2500c36087d180f09509
UV_URL="https://github.com/astral-sh/uv/releases/download/$UV_VERSION/uv-x86_64-unknown-linux-gnu.tar.gz"
PYTHON_VERSION=3.14.4
PGDG_KEY_URL=https://www.postgresql.org/media/keys/ACCC4CF8.asc
PGDG_FINGERPRINT=B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8
PHP_MIN_VERSION=8.3.6-0ubuntu0.24.04.13
TOR_KEY_URL=https://deb.torproject.org/torproject.org/A3C4F0F979CAA22CDBA8F512EE8CBC9E886DDD89.asc
TOR_FINGERPRINT=A3C4F0F979CAA22CDBA8F512EE8CBC9E886DDD89
TOR_KEYRING=/etc/apt/keyrings/torproject.gpg
TOR_INSTANCES=(doxland probe)
ONION_DIR=/var/lib/tor-instances/doxland/onion
ONION_SITE=/etc/apache2/sites-enabled/doxland-onion.conf
ONION_PROBE=/usr/local/sbin/doxland-onion-probe
SYNTHETIC_CIRCUIT=fc00:dead:beef:4dad::ffff:fffe
RESOLVED_DROPIN=/etc/systemd/resolved.conf.d/doxland.conf
DNS_NAMES=(archive.ubuntu.com security.ubuntu.com deb.torproject.org apt.postgresql.org)
STEP_NAMES=(resolver tor firewall apache onion observability)
SERVICE_USERS=(doxland-core doxland-edge doxland-web doxland-scanner doxland-valkey doxland-pay doxland-tgbot doxland-keyd doxland-cards doxland-media doxland-child-safety)
KEYD_PRINCIPALS=(doxland-core doxland-web doxland-tgbot doxland-pay)
PAYMENT_SECRETS=(PG_DOXLAND_PAY_OWNER_PASSWORD PG_DOXLAND_PAY_PASSWORD PG_DOXLAND_TG_OWNER_PASSWORD PG_DOXLAND_TG_PASSWORD)
PAYMENT_KEYS=(HMAC_PAY_TO_CORE HMAC_TGBOT_TO_CORE HMAC_WEB_TO_PAY HMAC_TGBOT_TO_PAY HMAC_WEB_TO_TG HMAC_PAY_TO_TG)

DOMAIN=""
CONTACT=""
SSH_FROM=""
STEPS=()
ENV_CHANGED=0
OBSERVABILITY=0
OBS_PACKAGES=(prometheus prometheus-node-exporter prometheus-postgres-exporter prometheus-redis-exporter)
BUILD_PACKAGES=(build-essential pkg-config libsystemd-dev)
SSHD_REQUIRED=('permitrootlogin without-password' 'passwordauthentication no' 'kbdinteractiveauthentication no'
  'authenticationmethods publickey' 'permitemptypasswords no' 'hostbasedauthentication no' 'permituserenvironment no'
  'x11forwarding no' 'allowagentforwarding no' 'allowtcpforwarding local' 'permitopen 127.0.0.1:9090' 'permitlisten none'
  'allowstreamlocalforwarding no' 'gatewayports no' 'permittunnel no' 'persourcemaxstartups 4' 'debianbanner no'
  'kexalgorithms sntrup761x25519-sha512@openssh.com,curve25519-sha256,curve25519-sha256@libssh.org'
  'ciphers chacha20-poly1305@openssh.com,aes256-gcm@openssh.com,aes128-gcm@openssh.com'
  'macs hmac-sha2-512-etm@openssh.com,hmac-sha2-256-etm@openssh.com')
UNNEEDED_UNITS=(apport.service apport-autoreport.path apport-autoreport.timer apport-forward.socket cloud-init-hotplugd.socket
  ModemManager.service udisks2.service fwupd.service fwupd-refresh.timer motd-news.timer pollinate.service lxd-installer.socket)
SNAPD_UNITS=(snapd.service snapd.socket snapd.seeded.service snapd.apparmor.service snapd.autoimport.service snapd.core-fixup.service
  snapd.recovery-chooser-trigger.service snapd.snap-repair.timer snapd.system-shutdown.service)
JOURNALD_DROPIN=/etc/systemd/journald.conf.d/zz-doxland.conf

die() { printf 'provision: %s\n' "$*" >&2; exit 1; }
info() { printf 'provision: %s\n' "$*"; }
warn() { printf 'provision: warning: %s\n' "$*" >&2; }

usage() {
  cat << EOF
usage: provision.sh --domain DOMAIN --contact EMAIL [--ssh-from CIDR[,CIDR...]] [--observability] [--steps LIST]

Prepares an Ubuntu 24.04 host for doxland. Safe to run again: existing secrets, data and
certificates are never replaced. --observability also installs Prometheus with the doxland
rules and the node, PostgreSQL and Valkey exporters, all bound to 127.0.0.1.
--steps runs only the named steps, comma-separated, each with its own checks:
resolver, tor, firewall, apache, onion, observability (OPERATIONS section 28).
EOF
}

need_value() {
  [[ $# -ge 2 && -n "$2" && "$2" != --* ]] || die "$1 needs a value"
}

parse_steps() {
  local step list=()
  IFS=, read -r -a list <<< "$1"
  [[ ${#list[@]} -gt 0 ]] || die "--steps needs at least one step"
  for step in "${list[@]}"; do
    [[ " ${STEP_NAMES[*]} " == *" $step "* ]] || die "unknown step '$step' (known: ${STEP_NAMES[*]})"
    [[ " ${STEPS[*]} " == *" $step "* ]] || STEPS+=("$step")
  done
}

parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --domain)
        need_value "$@"
        DOMAIN="$2"
        shift 2
        ;;
      --contact)
        need_value "$@"
        CONTACT="$2"
        shift 2
        ;;
      --ssh-from)
        need_value "$@"
        SSH_FROM="$2"
        shift 2
        ;;
      --observability)
        OBSERVABILITY=1
        shift
        ;;
      --steps)
        need_value "$@"
        parse_steps "$2"
        shift 2
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        printf 'provision: unknown argument %q\n' "$1" >&2
        usage >&2
        exit 2
        ;;
    esac
  done
  [[ ${#DOMAIN} -le 253 ]] || die "--domain is longer than 253 characters"
  [[ "$DOMAIN" =~ ^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$ ]] || die "--domain must be a lowercase DNS name"
  [[ "$CONTACT" =~ ^[A-Za-z0-9._%+-]{1,64}@([A-Za-z0-9-]{1,63}\.)+[A-Za-z]{2,63}$ ]] || die "--contact must be an e-mail address"
}

preflight() {
  [[ $EUID -eq 0 ]] || die "run as root"
  . /etc/os-release
  [[ "${ID:-}" == ubuntu && "${VERSION_ID:-}" == 24.04 ]] || die "Ubuntu 24.04 is required"
  [[ "$(uname -m)" == x86_64 ]] || die "x86_64 is required"
  local free_kb mem_kb
  free_kb="$(df -Pk / | awk 'NR == 2 {print $4}')"
  [[ "$free_kb" =~ ^[0-9]+$ && "$free_kb" -ge $((5 * 1024 * 1024)) ]] || die "at least 5 GiB must be free on /"
  mem_kb="$(awk '/^MemTotal:/ {print $2}' /proc/meminfo)"
  [[ "$mem_kb" =~ ^[0-9]+$ && "$mem_kb" -ge $((2 * 1024 * 1024)) ]] || warn "less than 2 GiB of memory; core, PHP-FPM and PostgreSQL will compete"
  if find /etc/doxland /var/lib/doxland /var/lib/doxland-keyd -maxdepth 2 -iname '*unseal*' 2> /dev/null | grep -q .; then
    die "a file named like an unseal secret exists on this host; the key service's passphrase and shares must never be stored on the server"
  fi
  check_swap
}

check_swap() {
  local dev name
  while read -r dev; do
    [[ -n "$dev" ]] || continue
    name="$(basename "$(readlink -f "$dev")")"
    [[ "$name" == zram* ]] && continue
    if [[ "$name" == dm-* ]]; then
      name="$(cat "/sys/block/$name/dm/name" 2> /dev/null || true)"
      awk -v n="$name" '$1 == n && $3 == "/dev/urandom" && $4 ~ /(^|,)swap(,|$)/ {found = 1} END {exit !found}' /etc/crypttab 2> /dev/null &&
        continue
    fi
    die "swap on $dev is not encrypted with a key drawn at each boot; run swapoff -a and remove it from /etc/fstab, or use a crypttab swap entry with /dev/urandom (OPERATIONS section 18.6)"
  done < <(swapon --noheadings --raw --show=NAME 2> /dev/null)
}

rand_hex() { openssl rand -hex 32; }

rand_alnum() {
  local out=""
  while [[ ${#out} -lt 40 ]]; do
    out+="$(openssl rand -base64 48 | tr -dc 'A-Za-z0-9')"
  done
  printf '%s' "${out:0:40}"
}

app_key() { printf 'base64:%s' "$(openssl rand -base64 32)"; }

download_verified() {
  local url="$1" sha="$2" dest="$3"
  curl --silent --show-error --fail --location --proto '=https' --tlsv1.2 --max-time 300 -o "$dest" "$url"
  printf '%s  %s\n' "$sha" "$dest" | sha256sum --quiet --strict -c - || die "checksum mismatch for $url"
}

install_packages() {
  info "installing packages"
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -q
  apt-get install -y -q --no-install-recommends ca-certificates curl gnupg openssl
  install -d -m 0755 /usr/share/postgresql-common/pgdg
  local key=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc
  if [[ ! -s "$key" ]]; then
    local tmpkey
    tmpkey="$(mktemp)"
    curl --silent --show-error --fail --proto '=https' --tlsv1.2 -o "$tmpkey" "$PGDG_KEY_URL"
    gpg --batch --show-keys --with-colons "$tmpkey" | awk -F: '$1 == "fpr" {print $10}' | grep -qx "$PGDG_FINGERPRINT" ||
      die "PostgreSQL signing key fingerprint mismatch"
    install -m 0644 "$tmpkey" "$key"
    rm -f "$tmpkey"
  fi
  printf 'deb [signed-by=%s] https://apt.postgresql.org/pub/repos/apt noble-pgdg main\n' "$key" > /etc/apt/sources.list.d/pgdg.list
  apt-get update -q
  apt-get install -y -q --no-install-recommends \
    apache2 php8.3-fpm php8.3-cli php8.3-pgsql php8.3-mbstring php8.3-xml php8.3-curl php8.3-bcmath php8.3-intl php8.3-opcache \
    postgresql-18 age zstd nftables logrotate unattended-upgrades \
    util-linux tar coreutils python3
  apt-get install -y -q --only-upgrade php8.3-fpm php8.3-cli php8.3-common
  local php_version
  php_version="$(dpkg-query -W -f '${Version}' php8.3-fpm)"
  dpkg --compare-versions "$php_version" ge "$PHP_MIN_VERSION" || die "php8.3-fpm $php_version is older than $PHP_MIN_VERSION"
  printf 'APT::Periodic::Update-Package-Lists "1";\nAPT::Periodic::Unattended-Upgrade "1";\n' > /etc/apt/apt.conf.d/20auto-upgrades
}

resolved_property() {
  busctl get-property org.freedesktop.resolve1 /org/freedesktop/resolve1 org.freedesktop.resolve1.Manager "$1" 2> /dev/null
}

resolver_ok() {
  [[ "$(resolved_property DNSOverTLS)" == 's "yes"' && "$(resolved_property Domains)" == *' 0 "." true'* ]] || return 1
  local name out
  for name in "${DNS_NAMES[@]}"; do
    out="$(resolvectl query --cache=no --legend=yes "$name" 2> /dev/null)" || return 1
    [[ "$out" == *"acquired via local or encrypted transport: yes"* ]] || return 1
  done
}

configure_resolver() {
  info "configuring the resolver: DNS over TLS to Quad9 and Cloudflare"
  systemctl -q is-active systemd-resolved.service || die "systemd-resolved is not running"
  [[ "$(readlink -f /etc/resolv.conf)" == /run/systemd/resolve/stub-resolv.conf ]] ||
    die "/etc/resolv.conf does not point to the systemd-resolved stub"
  install -d -m 0755 /etc/systemd/resolved.conf.d
  if ! cmp -s "$PROD/resolved/doxland.conf" "$RESOLVED_DROPIN"; then
    install -m 0644 "$PROD/resolved/doxland.conf" "$RESOLVED_DROPIN"
    systemctl restart systemd-resolved.service
  fi
  local i
  for ((i = 0; i < 15; i++)); do
    resolver_ok && break
    sleep 2
  done
  if ! resolver_ok || ! apt-get update -qq; then
    rm -f "$RESOLVED_DROPIN"
    systemctl restart systemd-resolved.service
    die "the resolvers did not answer over DNS over TLS or apt-get update failed; $RESOLVED_DROPIN was removed and the link's resolvers serve again"
  fi
  install -m 0755 "$PROD/scripts/dns-check.sh" /usr/local/sbin/doxland-dns-check
  install -m 0644 "$PROD/systemd/doxland-dns-check.service" "$PROD/systemd/doxland-dns-check.timer" /etc/systemd/system/
  systemctl daemon-reload
  systemctl enable --now doxland-dns-check.timer > /dev/null 2>&1
  systemctl start --no-block doxland-dns-check.service
  info "every name resolves through DNS over TLS and apt-get update succeeds"
}

verify_torrc() {
  local name="$1" defaults
  defaults="$(mktemp)"
  sed -e "s/@@NAME@@/$name/g" /usr/share/tor/tor-service-defaults-torrc-instances > "$defaults"
  if ! tor --defaults-torrc "$defaults" -f "/etc/tor/instances/$name/torrc" --verify-config > /dev/null; then
    rm -f "$defaults"
    die "tor rejects /etc/tor/instances/$name/torrc"
  fi
  rm -f "$defaults"
}

fetch_tor_key() {
  local tmp
  tmp="$(mktemp -d)"
  install -d -m 0700 "$tmp/gnupg"
  curl --silent --show-error --fail --proto '=https' --tlsv1.2 --max-time 60 -o "$tmp/key.asc" "$TOR_KEY_URL"
  if [[ "$(GNUPGHOME="$tmp/gnupg" gpg --batch --show-keys --with-colons "$tmp/key.asc" 2> /dev/null |
    awk -F: '$1 == "pub" {want = 1; next} want && $1 == "fpr" {print $10; want = 0}')" != "$TOR_FINGERPRINT" ]]; then
    rm -rf -- "$tmp"
    die "the Tor Project's archive key is not exactly the pinned primary key $TOR_FINGERPRINT"
  fi
  GNUPGHOME="$tmp/gnupg" gpg --batch --dearmor < "$tmp/key.asc" > "$tmp/torproject.gpg"
  install -d -m 0755 /etc/apt/keyrings
  cmp -s "$tmp/torproject.gpg" "$TOR_KEYRING" || install -m 0644 "$tmp/torproject.gpg" "$TOR_KEYRING"
  rm -rf -- "$tmp"
}

install_tor() {
  info "installing Tor from the Tor Project's repository"
  export DEBIAN_FRONTEND=noninteractive
  if ! command -v gpg > /dev/null || ! command -v curl > /dev/null; then
    apt-get install -y -q --no-install-recommends ca-certificates curl gnupg
  fi
  fetch_tor_key
  printf 'deb [signed-by=%s] https://deb.torproject.org/torproject.org noble main\n' "$TOR_KEYRING" > /etc/apt/sources.list.d/torproject.list
  install -m 0644 "$PROD/apt/doxland-tor.pref" /etc/apt/preferences.d/doxland-tor
  install -m 0644 "$PROD/apt/52doxland-tor" /etc/apt/apt.conf.d/52doxland-tor
  systemctl mask tor@default.service > /dev/null 2>&1
  apt-get update -q
  apt-get install -y -q --no-install-recommends tor
  apt-cache policy tor | awk '/\*\*\*/ {getline; print}' | grep -q ' https://deb.torproject.org/torproject.org noble/main ' ||
    die "the installed tor does not come from the Tor Project's repository"
  tor --list-modules | grep -qx 'pow: yes' || die "the installed tor lacks the proof-of-work module"
  info "$(tor --version | head -n 1 | sed 's/\.$//') from the Tor Project, pow: yes"
  install -m 0644 "$PROD/tor/tmpfiles.conf" /etc/tmpfiles.d/doxland-tor.conf
  systemd-tmpfiles --create /etc/tmpfiles.d/doxland-tor.conf
  local name restart=()
  for name in "${TOR_INSTANCES[@]}"; do
    id -u "_tor-$name" > /dev/null 2>&1 || tor-instance-create "$name"
    if ! cmp -s "$PROD/tor/$name.torrc" "/etc/tor/instances/$name/torrc" ||
      ! cmp -s "$PROD/tor/tor@$name.conf" "/etc/systemd/system/tor@$name.service.d/doxland.conf"; then
      restart+=("tor@$name.service")
    fi
    install -m 0644 -o root -g root "$PROD/tor/$name.torrc" "/etc/tor/instances/$name/torrc"
    install -d -m 0755 "/etc/systemd/system/tor@$name.service.d"
    install -m 0644 "$PROD/tor/tor@$name.conf" "/etc/systemd/system/tor@$name.service.d/doxland.conf"
    verify_torrc "$name"
  done
  systemctl daemon-reload
  [[ ${#restart[@]} -eq 0 ]] || systemctl try-restart "${restart[@]}"
}

create_users() {
  info "creating service users"
  getent group doxland-websock > /dev/null || groupadd --system doxland-websock
  local g
  for g in doxland-keyd-clients doxland-media-clients doxland-child-safety-clients; do
    getent group "$g" > /dev/null || groupadd --system "$g"
  done
  local u
  for u in "${SERVICE_USERS[@]}"; do
    id -u "$u" > /dev/null 2>&1 ||
      useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$u"
  done
  usermod -a -G doxland-websock www-data
}

create_dirs() {
  info "creating directories"
  install -d -m 0751 -o root -g root /etc/doxland
  install -d -m 0750 -o root -g doxland-valkey /etc/doxland/valkey
  install -d -m 0755 -o root -g root /etc/doxland/php /etc/doxland/php-fpm /etc/nftables.d
  install -d -m 0755 -o root -g root /opt/doxland /opt/doxland/releases /opt/doxland/tools /var/lib/doxland
  install -d -m 0700 -o doxland-core -g doxland-core /var/lib/doxland/blobs
  install -d -m 0700 -o doxland-keyd -g doxland-keyd /var/lib/doxland-keyd
  install -d -m 0750 -o doxland-web -g doxland-web /var/lib/doxland/web /var/lib/doxland/web/storage
  local d
  for d in app app/public framework framework/cache framework/cache/data framework/sessions framework/views logs; do
    install -d -m 0750 -o doxland-web -g doxland-web "/var/lib/doxland/web/storage/$d"
  done
  install -d -m 0700 -o doxland-web -g doxland-web /var/lib/doxland/web/storage/framework/breaker
  install -d -m 0700 -o root -g root /var/backups/doxland /var/log/doxland /var/cache/doxland-uv
  install -d -m 0700 -o root -g root /etc/ssl/doxland
  install -d -m 0755 -o root -g root /usr/local/lib/doxland
  install -d -m 0750 -o root -g doxland-child-safety /etc/doxland/child-safety
}

install_uv_python() {
  if [[ ! -x /opt/doxland/tools/uv || "$(/opt/doxland/tools/uv --version | awk '{print $2}')" != "$UV_VERSION" ]]; then
    info "installing uv $UV_VERSION"
    local tmp
    tmp="$(mktemp -d)"
    download_verified "$UV_URL" "$UV_SHA256" "$tmp/uv.tar.gz"
    tar -xzf "$tmp/uv.tar.gz" -C "$tmp"
    install -m 0755 "$tmp/uv-x86_64-unknown-linux-gnu/uv" /opt/doxland/tools/uv
    rm -rf -- "$tmp"
  fi
  info "installing CPython $PYTHON_VERSION"
  UV_PYTHON_INSTALL_DIR=/opt/doxland/python UV_CACHE_DIR=/var/cache/doxland-uv \
    /opt/doxland/tools/uv python install --no-bin "$PYTHON_VERSION"
  chmod -R go-w /opt/doxland/python
}

installed_packages() {
  dpkg-query -W -f '${db:Status-Abbrev} ${Package}\n' | awk '$1 == "ii" {print $2}' | sort -u
}

install_valkey() {
  local prefix="/opt/valkey/$VALKEY_VERSION"
  if [[ ! -x "$prefix/bin/valkey-server" ]]; then
    info "building Valkey $VALKEY_VERSION from the verified source archive"
    local tmp
    tmp="$(mktemp -d)"
    download_verified "$VALKEY_URL" "$VALKEY_SHA256" "$tmp/valkey.tar.gz"
    tar -xzf "$tmp/valkey.tar.gz" -C "$tmp"
    installed_packages > "$tmp/before"
    apt-get install -y -q --no-install-recommends "${BUILD_PACKAGES[@]}"
    make -C "$tmp/valkey-$VALKEY_VERSION" -j"$(nproc)" USE_SYSTEMD=yes BUILD_TLS=no > /dev/null
    make -C "$tmp/valkey-$VALKEY_VERSION" PREFIX="$prefix" install > /dev/null
    info "removing the compilers and every other package the Valkey build installed"
    local added=()
    mapfile -t added < <(installed_packages | comm -13 "$tmp/before" -)
    rm -rf -- "$tmp"
    [[ ${#added[@]} -eq 0 ]] || apt-get purge -y -q "${added[@]}"
  fi
  install -m 0640 -o root -g doxland-valkey "$PROD/valkey/valkey.conf" /etc/doxland/valkey/valkey.conf
}

ensure_secret() {
  local name="$1" value="${2:-}"
  grep -q "^$name=" /etc/doxland/secrets.env && return 0
  [[ -n "$value" ]] || value="$(rand_alnum)"
  printf '%s=%s\n' "$name" "$value" >> /etc/doxland/secrets.env
  chmod 0600 /etc/doxland/secrets.env
}

webhook_secret() {
  openssl rand -base64 36 | tr '+/' '-_' | tr -d '=\n'
}

ensure_env_line() {
  local file="$1" name="$2" value="$3"
  [[ -f "$file" ]] || return 0
  grep -q "^$name=" "$file" && return 0
  printf '%s=%s\n' "$name" "$value" >> "$file"
  chmod 0600 "$file"
}

drop_env_line() {
  local file="$1" name="$2" tmp
  [[ -f "$file" ]] && grep -q "^$name=" "$file" || return 0
  tmp="$(mktemp /etc/doxland/.env.XXXXXX)"
  grep -v "^$name=" "$file" > "$tmp" || true
  chmod 0600 "$tmp"
  chown --reference="$file" "$tmp"
  mv -f "$tmp" "$file"
}

render_keyd_config() {
  local tmp u uid
  tmp="$(mktemp /etc/doxland/.keyd.XXXXXX)"
  cp "$PROD/keyd/keyd.toml" "$tmp"
  for u in "${KEYD_PRINCIPALS[@]}"; do
    uid="$(id -u "$u")" || die "service user $u missing"
    sed -i "s#@UID_$u@#$uid#" "$tmp"
  done
  if grep -q '@UID_' "$tmp"; then
    rm -f "$tmp"
    die "unrendered placeholder in the key service configuration"
  fi
  chmod 0644 "$tmp"
  chown root:root "$tmp"
  mv -f "$tmp" /etc/doxland/keyd.toml
}

ensure_hmac_entry() {
  local file="$1" id="$2" value="$3" line tmp
  [[ -f "$file" ]] || return 0
  line="$(grep -m1 '^INTERNAL_HMAC_KEYS=' "$file")" || die "$file lacks INTERNAL_HMAC_KEYS"
  [[ ",${line#*=}," == *",$id:"* ]] && return 0
  tmp="$(mktemp /etc/doxland/.env.XXXXXX)"
  while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$line" == INTERNAL_HMAC_KEYS=* ]]; then
      printf '%s,%s:%s\n' "$line" "$id" "$value"
    else
      printf '%s\n' "$line"
    fi
  done < "$file" > "$tmp"
  chmod 0600 "$tmp"
  chown --reference="$file" "$tmp"
  mv -f "$tmp" "$file"
}

render_template() {
  local src="$1" dst="$2" content name
  [[ -e "$dst" ]] && return 0
  content="$(< "$src")"$'\n'
  while [[ "$content" == *@RANDOM_HEX@* ]]; do
    content="${content/@RANDOM_HEX@/$(rand_hex)}"
  done
  for name in DOMAIN TG_WEBHOOK_SECRET "${PAYMENT_SECRETS[@]}" "${PAYMENT_KEYS[@]}"; do
    content="${content//@$name@/${!name}}"
  done
  [[ ! "$content" =~ @[A-Z][A-Z0-9_]*@ ]] || die "unrendered placeholder in $src"
  local tmp
  tmp="$(mktemp /etc/doxland/.env.XXXXXX)"
  printf '%s' "$content" > "$tmp"
  chmod 0600 "$tmp"
  chown root:root "$tmp"
  mv -f "$tmp" "$dst"
}

payment_secrets() {
  local name
  for name in "${PAYMENT_SECRETS[@]}"; do
    ensure_secret "$name"
  done
  for name in "${PAYMENT_KEYS[@]}"; do
    ensure_secret "$name" "$(rand_hex)"
  done
  ensure_secret TG_WEBHOOK_SECRET "$(webhook_secret)"
  . /etc/doxland/secrets.env
  ensure_hmac_entry /etc/doxland/core.env pay-1 "$HMAC_PAY_TO_CORE"
  ensure_hmac_entry /etc/doxland/core.env tgbot-1 "$HMAC_TGBOT_TO_CORE"
  ensure_env_line /etc/doxland/web.env DOXLAND_PAY_INTERNAL_URL http://127.0.0.1:21100
  ensure_env_line /etc/doxland/web.env DOXLAND_PAY_HMAC_KEY_ID web-1
  ensure_env_line /etc/doxland/web.env DOXLAND_PAY_HMAC_KEY "$HMAC_WEB_TO_PAY"
  ensure_env_line /etc/doxland/web.env DOXLAND_TG_INTERNAL_URL http://127.0.0.1:21110
  ensure_env_line /etc/doxland/web.env DOXLAND_TG_HMAC_KEY_ID web-1
  ensure_env_line /etc/doxland/web.env DOXLAND_TG_HMAC_KEY "$HMAC_WEB_TO_TG"
  ensure_env_line /etc/doxland/web.env DOXLAND_TG_BOT_USERNAME doxlandnet_bot
  ensure_env_line /etc/doxland/web.env DOXLAND_TG_CHANNEL_USERNAME doxlandnet
  ensure_env_line /etc/doxland/edge.env DOXLAND_EDGE_TG_UPSTREAM http://127.0.0.1:21111
  local f
  for f in pay pay-migrate tgbot tgbot-migrate; do
    render_template "$PROD/env/$f.env.example" "/etc/doxland/$f.env"
  done
  ensure_env_line /etc/doxland/tgbot.env DOXLAND_KEYD_SOCKET /run/doxland-keyd/keyd.sock
  ensure_env_line /etc/doxland/tgbot.env DOXLAND_TG_NOTIFY_ENABLED true
  ensure_env_line /etc/doxland/tgbot.env DOXLAND_MESSAGES on
  ensure_env_line /etc/doxland/tgbot-migrate.env DOXLAND_KEYD_SOCKET /run/doxland-keyd/keyd.sock
  ensure_env_line /etc/doxland/pay.env DOXLAND_KEYD_SOCKET /run/doxland-keyd/keyd.sock
  [[ -n "$(sed -n 's/^DOXLAND_TG_BOT_TOKEN=//p' /etc/doxland/tgbot.env)" ]] ||
    warn "/etc/doxland/tgbot.env has no bot token yet; write it with an editor (OPERATIONS section 17), never on a command line"
}

write_env() {
  local file="$1" owner_group="$2"
  shift 2
  [[ -e "$file" ]] && return 0
  local tmp
  tmp="$(mktemp /etc/doxland/.env.XXXXXX)"
  printf '%s\n' "$@" > "$tmp"
  chmod 0600 "$tmp"
  chown "root:$owner_group" "$tmp"
  mv -f "$tmp" "$file"
}

generate_secrets() {
  info "generating secrets (existing files are kept)"
  if [[ ! -e /etc/doxland/secrets.env ]]; then
    write_env /etc/doxland/secrets.env root \
      "PG_DOXLAND_CORE_PASSWORD=$(rand_alnum)" \
      "PG_DOXLAND_WEB_PASSWORD=$(rand_alnum)" \
      "VALKEY_ADMIN_PASSWORD=$(rand_alnum)" \
      "VALKEY_CORE_PASSWORD=$(rand_alnum)" \
      "VALKEY_WEB_PASSWORD=$(rand_alnum)" \
      "VALKEY_SCANNER_PASSWORD=$(rand_alnum)" \
      "VALKEY_EDGE_PASSWORD=$(rand_alnum)" \
      "VALKEY_MONITOR_PASSWORD=$(rand_alnum)" \
      "PG_DOXLAND_MONITOR_PASSWORD=$(rand_alnum)" \
      "INTERNAL_HMAC_KEY_WEB=$(rand_hex)" \
      "INTERNAL_HMAC_KEY_SCANNER=$(rand_hex)"
  fi
  ensure_secret VALKEY_MONITOR_PASSWORD
  ensure_secret PG_DOXLAND_MONITOR_PASSWORD
  ensure_secret INTERNAL_HMAC_KEY_CARDS "$(rand_hex)"
  ensure_secret PG_DOXLAND_CORE_OWNER_PASSWORD
  ensure_secret PG_DOXLAND_WEB_OWNER_PASSWORD
  . /etc/doxland/secrets.env
  local vk=127.0.0.1:21379 pg=127.0.0.1:5432
  write_env /etc/doxland/core.env root \
    DOXLAND_ENV=production \
    DOXLAND_CORE_PUBLIC_ADDR=127.0.0.1:21090 \
    DOXLAND_CORE_INTERNAL_ADDR=127.0.0.1:21091 \
    DOXLAND_CORE_METRICS_ADDR=127.0.0.1:21092 \
    "DOXLAND_CORE_DATABASE_URL=postgres://doxland_core:$PG_DOXLAND_CORE_PASSWORD@$pg/doxland" \
    DOXLAND_CORE_DATABASE_MAX_CONNECTIONS=32 \
    "DOXLAND_CORE_VALKEY_URL=redis://core:$VALKEY_CORE_PASSWORD@$vk/0" \
    DOXLAND_CORE_BLOB_DIR=/var/lib/doxland/blobs \
    "DOXLAND_CORE_PUBLIC_BASE_URL=https://$DOMAIN" \
    DOXLAND_CORE_TRUSTED_PROXIES=127.0.0.1/32 \
    DOXLAND_CORE_LOG=info \
    "INTERNAL_HMAC_KEYS=web-1:$INTERNAL_HMAC_KEY_WEB,scanner-1:$INTERNAL_HMAC_KEY_SCANNER,cards-1:$INTERNAL_HMAC_KEY_CARDS" \
    "POW_SECRET=$(rand_hex)" \
    DOXLAND_KEYD_SOCKET=/run/doxland-keyd/keyd.sock \
    "DELETE_TOKEN_PEPPER=$(rand_hex)" \
    "API_KEY_PEPPER=$(rand_hex)" \
    "CURSOR_KEY=$(rand_hex)" \
    "ACCESS_TOKEN_KEY=$(rand_hex)"
  write_env /etc/doxland/core-migrate.env root \
    "DOXLAND_CORE_DATABASE_URL=postgres://doxland_core_owner:$PG_DOXLAND_CORE_OWNER_PASSWORD@$pg/doxland"
  write_env /etc/doxland/web-migrate.env root \
    DB_USERNAME=doxland_web_owner \
    "DB_PASSWORD=$PG_DOXLAND_WEB_OWNER_PASSWORD"
  write_env /etc/doxland/core-blue.env root DOXLAND_CORE_METRICS_ADDR=127.0.0.1:21092
  write_env /etc/doxland/core-green.env root DOXLAND_CORE_METRICS_ADDR=127.0.0.1:21192
  write_env /etc/doxland/web.env root \
    APP_NAME=doxland \
    APP_ENV=production \
    APP_DEBUG=false \
    "APP_KEY=$(app_key)" \
    "APP_URL=https://$DOMAIN" \
    APP_LOCALE=en \
    APP_FALLBACK_LOCALE=en \
    LOG_CHANNEL=stderr \
    LOG_LEVEL=info \
    DB_CONNECTION=pgsql \
    DB_HOST=127.0.0.1 \
    DB_PORT=5432 \
    DB_DATABASE=doxland \
    DB_USERNAME=doxland_web \
    "DB_PASSWORD=$PG_DOXLAND_WEB_PASSWORD" \
    DB_SEARCH_PATH=web \
    DB_SSLMODE=disable \
    REDIS_CLIENT=predis \
    REDIS_HOST=127.0.0.1 \
    REDIS_PORT=21379 \
    REDIS_USERNAME=web \
    "REDIS_PASSWORD=$VALKEY_WEB_PASSWORD" \
    REDIS_PREFIX=doxland:web: \
    REDIS_DB=0 \
    REDIS_CACHE_DB=0 \
    CACHE_STORE=redis \
    SESSION_DRIVER=redis \
    SESSION_LIFETIME=120 \
    SESSION_SECURE_COOKIE=true \
    QUEUE_CONNECTION=redis \
    DOXLAND_WEB_ADDR=127.0.0.1:21081 \
    DOXLAND_TRUSTED_PROXIES=127.0.0.1 \
    "DOXLAND_CONTACT_EMAIL=$CONTACT" \
    DOXLAND_CORE_INTERNAL_URL=http://127.0.0.1:21091 \
    INTERNAL_HMAC_KEY_ID=web-1 \
    "INTERNAL_HMAC_KEY=$INTERNAL_HMAC_KEY_WEB" \
    DOXLAND_KEYD_SOCKET=/run/doxland-keyd/keyd.sock
  write_env /etc/doxland/scanner.env root \
    "DOXLAND_SCANNER_VALKEY_URL=redis://scanner:$VALKEY_SCANNER_PASSWORD@$vk/0" \
    DOXLAND_SCANNER_CORE_INTERNAL_URL=http://127.0.0.1:21091 \
    DOXLAND_SCANNER_HEALTH_ADDR=127.0.0.1:21095 \
    DOXLAND_SCANNER_LOG=info \
    INTERNAL_HMAC_KEY_ID=scanner-1 \
    "INTERNAL_HMAC_KEY=$INTERNAL_HMAC_KEY_SCANNER"
  write_env /etc/doxland/edge.env root \
    DOXLAND_ENV=production \
    DOXLAND_EDGE_ADDR=127.0.0.1:21080 \
    DOXLAND_EDGE_METRICS_ADDR=127.0.0.1:21083 \
    "DOXLAND_EDGE_PUBLIC_HOST=$DOMAIN" \
    DOXLAND_EDGE_PUBLIC_SCHEME=https \
    DOXLAND_EDGE_HSTS=true \
    DOXLAND_EDGE_WEB_UPSTREAM=http://127.0.0.1:21081 \
    DOXLAND_EDGE_CORE_UPSTREAM=http://127.0.0.1:21090 \
    "DOXLAND_EDGE_VALKEY_URL=redis://edge:$VALKEY_EDGE_PASSWORD@$vk/0" \
    DOXLAND_EDGE_TRUSTED_PROXIES=127.0.0.1/32 \
    DOXLAND_EDGE_TRUSTED_PROXIES_FILE=/etc/doxland/cloudflare-ranges.txt \
    DOXLAND_EDGE_CARDS_UPSTREAM=http://127.0.0.1:21120 \
    DOXLAND_EDGE_LOG=info
  write_env /etc/doxland/cards.env root \
    DOXLAND_ENV=production \
    DOXLAND_CARDS_ADDR=127.0.0.1:21120 \
    DOXLAND_CARDS_METRICS_ADDR=127.0.0.1:21121 \
    DOXLAND_CARDS_CORE_INTERNAL_URL=http://127.0.0.1:21091 \
    INTERNAL_HMAC_KEY_ID=cards-1 \
    "INTERNAL_HMAC_KEY=$INTERNAL_HMAC_KEY_CARDS" \
    DOXLAND_CARDS_LOG=info
  ensure_hmac_entry /etc/doxland/core.env cards-1 "$INTERNAL_HMAC_KEY_CARDS"
  ensure_env_line /etc/doxland/core.env DOXLAND_KEYD_SOCKET /run/doxland-keyd/keyd.sock
  ensure_env_line /etc/doxland/web.env DOXLAND_KEYD_SOCKET /run/doxland-keyd/keyd.sock
  ensure_env_line /etc/doxland/edge.env DOXLAND_EDGE_CARDS_UPSTREAM http://127.0.0.1:21120
  ensure_env_line /etc/doxland/core.env DOXLAND_MEDIA_SOCKET /run/doxland-media/media.sock
  ensure_env_line /etc/doxland/core.env DOXLAND_MEDIA_WORKERS 2
  ensure_env_line /etc/doxland/core.env DOXLAND_PUBLIC_PHOTOS off
  ensure_env_line /etc/doxland/core.env DOXLAND_CHILD_SAFETY_HOLD_DAYS 0
  ensure_env_line /etc/doxland/web.env DOXLAND_PUBLIC_PHOTOS off
  ensure_env_line /etc/doxland/scanner.env DOXLAND_ENV production
  ensure_env_line /etc/doxland/scanner.env DOXLAND_CHILD_SAFETY_ADAPTER unix:/run/doxland-child-safety/adapter.sock
  ensure_env_line /etc/doxland/core.env DOXLAND_MESSAGES on
  ensure_env_line /etc/doxland/web.env DOXLAND_MESSAGES on
  ensure_env_line /etc/doxland/web.env DOXLAND_NAV on
  ensure_env_line /etc/doxland/edge.env DOXLAND_EDGE_NAV_CACHE_MB 32
  ensure_env_line /etc/doxland/edge.env DOXLAND_EDGE_NAV_CACHE_ENTRIES 4096
  drop_env_line /etc/doxland/edge.env IP_PEPPER
  drop_env_line /etc/doxland/core.env IP_PEPPER
  drop_env_line /etc/doxland/web.env IP_PEPPER
  drop_env_line /etc/doxland/secrets.env IP_PEPPER
  render_keyd_config
  payment_secrets
  render_valkey_acl
}

sha256_of() { printf '%s' "$1" | sha256sum | cut -d' ' -f1; }

render_valkey_acl() {
  local tmp
  tmp="$(mktemp /etc/doxland/valkey/.acl.XXXXXX)"
  sed -e "s#@ADMIN_HASH@#$(sha256_of "$VALKEY_ADMIN_PASSWORD")#" \
    -e "s#@CORE_HASH@#$(sha256_of "$VALKEY_CORE_PASSWORD")#" \
    -e "s#@WEB_HASH@#$(sha256_of "$VALKEY_WEB_PASSWORD")#" \
    -e "s#@SCANNER_HASH@#$(sha256_of "$VALKEY_SCANNER_PASSWORD")#" \
    -e "s#@EDGE_HASH@#$(sha256_of "$VALKEY_EDGE_PASSWORD")#" \
    -e "s#@MONITOR_HASH@#$(sha256_of "$VALKEY_MONITOR_PASSWORD")#" \
    "$PROD/valkey/users.acl" > "$tmp"
  if grep -q '@[A-Z_]*_HASH@' "$tmp"; then
    rm -f "$tmp"
    die "unrendered placeholder in the Valkey ACL"
  fi
  chmod 0640 "$tmp"
  chown root:doxland-valkey "$tmp"
  mv -f "$tmp" /etc/doxland/valkey/users.acl
}

configure_postgres() {
  info "configuring PostgreSQL 18"
  install -m 0644 "$PROD/postgres/doxland.conf" /etc/postgresql/18/main/conf.d/doxland.conf
  [[ -e /etc/postgresql/18/main/pg_hba.conf.dist ]] || cp -p /etc/postgresql/18/main/pg_hba.conf /etc/postgresql/18/main/pg_hba.conf.dist
  install -m 0640 -o postgres -g postgres "$PROD/postgres/pg_hba.conf" /etc/postgresql/18/main/pg_hba.conf
  systemctl enable postgresql.service > /dev/null
  systemctl restart postgresql.service
  {
    printf "\\\\set core_password '%s'\n" "$PG_DOXLAND_CORE_PASSWORD"
    printf "\\\\set web_password '%s'\n" "$PG_DOXLAND_WEB_PASSWORD"
    printf "\\\\set monitor_password '%s'\n" "$PG_DOXLAND_MONITOR_PASSWORD"
    printf "\\\\set pay_owner_password '%s'\n" "$PG_DOXLAND_PAY_OWNER_PASSWORD"
    printf "\\\\set pay_password '%s'\n" "$PG_DOXLAND_PAY_PASSWORD"
    printf "\\\\set tg_owner_password '%s'\n" "$PG_DOXLAND_TG_OWNER_PASSWORD"
    printf "\\\\set tg_password '%s'\n" "$PG_DOXLAND_TG_PASSWORD"
    printf "\\\\set core_owner_password '%s'\n" "$PG_DOXLAND_CORE_OWNER_PASSWORD"
    printf "\\\\set web_owner_password '%s'\n" "$PG_DOXLAND_WEB_OWNER_PASSWORD"
    cat "$PROD/postgres/roles.sql"
    cat "$PROD/postgres/passwords.sql"
  } | runuser -u postgres -- psql -X -q -d postgres -f - > /dev/null
}

configure_php() {
  info "configuring PHP-FPM"
  install -m 0644 "$PROD/php/doxland-web-fpm.conf" /etc/doxland/php-fpm/doxland-web-fpm.conf
  install -m 0644 "$PROD/php/doxland-web.ini" /etc/doxland/php/doxland-web.ini
  install -m 0644 "$PROD/php/doxland-web-cli.ini" /etc/doxland/php/doxland-web-cli.ini
  systemctl disable --now php8.3-fpm.service > /dev/null 2>&1 || true
  systemctl mask php8.3-fpm.service > /dev/null
}

onion_host() {
  [[ -f "$ONION_DIR/hs_ed25519_secret_key" ]] || return 0
  id -u _tor-doxland > /dev/null 2>&1 || die "an onion key is installed but _tor-doxland does not exist; run provision.sh --steps tor"
  chown -R _tor-doxland:_tor-doxland "$ONION_DIR"
  find "$ONION_DIR" -type d -exec chmod 0700 {} +
  find "$ONION_DIR" -type f -exec chmod 0600 {} +
  python3 -I "$PROD/scripts/onion-key-check.py" "$ONION_DIR" || die "the installed onion key fails its check (OPERATIONS section 28.4)"
}

apache_onion_files() {
  local host="$1"
  bash "$PROD/apache/modules.sh" apply
  {
    printf 'Define DOXLAND_DOMAIN %s\n' "$DOMAIN"
    [[ -z "$host" ]] || printf 'Define DOXLAND_ONION_HOST %s\n' "$host"
  } > /etc/apache2/conf-available/doxland-domain.conf
  install -m 0644 "$PROD/apache/doxland-onion.conf" /etc/apache2/sites-available/doxland-onion.conf
  a2enconf -q doxland-domain > /dev/null
}

configure_apache() {
  info "configuring Apache"
  local host
  host="$(onion_host)"
  apache_onion_files "$host"
  [[ -n "$host" ]] || a2dissite -q doxland-onion > /dev/null 2>&1 || true
  install -m 0644 "$PROD/apache/doxland-hardening.conf" /etc/apache2/conf-available/doxland-hardening.conf
  install -m 0644 "$PROD/apache/doxland-public.conf" /etc/apache2/sites-available/doxland-public.conf
  install -m 0644 "$PROD/apache/doxland-web-internal.conf" /etc/apache2/sites-available/doxland-web-internal.conf
  a2enconf -q doxland-domain doxland-hardening > /dev/null
  a2dissite -q 000-default default-ssl > /dev/null 2>&1 || true
  a2ensite -q doxland-web-internal > /dev/null
  local cert
  for cert in origin.pem origin.key cloudflare-origin-pull-ca.pem; do
    if [[ ! -s "/etc/ssl/doxland/$cert" ]]; then
      warn "/etc/ssl/doxland/$cert missing; the public site stays disabled until the Cloudflare origin certificate, its key and the origin pull CA are installed"
      a2dissite -q doxland-public > /dev/null 2>&1 || true
      apache2ctl -t > /dev/null 2>&1 || die "apache configuration test failed"
      systemctl reload-or-restart apache2.service
      return 0
    fi
  done
  chmod 0600 /etc/ssl/doxland/origin.key
  a2ensite -q doxland-public > /dev/null
  apache2ctl -t > /dev/null 2>&1 || die "apache configuration test failed"
  systemctl reload-or-restart apache2.service
}

check_journald() {
  local effective line key
  effective="$(systemd-analyze cat-config systemd/journald.conf)" || die "systemd-analyze cannot read the journald configuration"
  while IFS= read -r line; do
    [[ "$line" == *=* ]] || continue
    key="${line%%=*}"
    [[ "$(grep -E "^$key=" <<< "$effective" | tail -n 1)" == "$line" ]] ||
      die "journald does not apply '$line': a drop-in sorted after $JOURNALD_DROPIN overrides it"
  done < "$PROD/journald/doxland.conf"
}

install_units() {
  info "installing systemd units"
  local f
  for f in "$PROD"/systemd/*; do
    install -m 0644 "$f" "/etc/systemd/system/$(basename "$f")"
  done
  install -m 0755 "$PROD/backup/doxland-backup.sh" /usr/local/sbin/doxland-backup
  install -m 0755 "$PROD/scripts/cloudflare-ranges.sh" /usr/local/sbin/doxland-cloudflare-ranges
  install -m 0755 "$PROD/scripts/assets-prune.sh" /usr/local/sbin/doxland-assets-prune
  install -m 0700 "$PROD/scripts/telegram-ranges.sh" /usr/local/sbin/doxland-telegram-ranges
  install -m 0700 "$PROD/scripts/doxland-pay-admin.sh" /usr/local/sbin/doxland-pay-admin
  install -m 0644 "$PROD/logrotate/doxland" /etc/logrotate.d/doxland
  install -d -m 0755 /etc/systemd/journald.conf.d
  rm -f /etc/systemd/journald.conf.d/doxland.conf
  install -m 0644 "$PROD/journald/doxland.conf" "$JOURNALD_DROPIN"
  check_journald
  systemctl daemon-reload
  systemctl restart systemd-journald.service
  if [[ -d /var/log/journal ]]; then
    find /var/log/journal -mindepth 1 -delete
  fi
  systemctl enable doxland.target doxland-edge.socket doxland-valkey.service \
    doxland-web-scheduler.timer doxland-backup.timer doxland-backup-verify.timer doxland-cloudflare-ranges.timer \
    doxland-telegram-ranges.path doxland-keyd.socket doxland-keyd-admin.socket doxland-keyd-status.timer \
    doxland-media.socket doxland-child-safety.socket doxland-assets-prune.timer > /dev/null
  systemctl start doxland-keyd.socket doxland-keyd-admin.socket doxland-media.socket doxland-backup.timer \
    doxland-backup-verify.timer doxland-cloudflare-ranges.timer doxland-telegram-ranges.path doxland-assets-prune.timer
  [[ -x /usr/local/lib/doxland/child-safety-adapter ]] ||
    warn "no child-safety adapter at /usr/local/lib/doxland/child-safety-adapter; public photos stay off (DOXLAND_PUBLIC_PHOTOS=off) until the operator installs one (OPERATIONS section 20.2)"
  [[ -f /var/lib/doxland-keyd/keyring.dxk ]] ||
    info "the key service has no keyring yet: the first deploy.sh install stops for its initialisation ceremony (OPERATIONS section 18.1)"
  systemctl restart doxland-valkey.service
  [[ -s /etc/doxland/backup-recipients.txt ]] ||
    warn "/etc/doxland/backup-recipients.txt missing; backups stay off until it holds the age public keys of the offline backup identities"
}

configure_firewall() {
  info "configuring nftables"
  install -m 0644 "$PROD/nftables/doxland.nft" /etc/nftables.conf
  if [[ -z "$SSH_FROM" ]]; then
    warn "--ssh-from not given; SSH stays reachable from any address (rate limited, keys only)"
    SSH_FROM="0.0.0.0/0,::/0"
  fi
  local v4=() v6=() cidr
  IFS=, read -r -a cidrs <<< "$SSH_FROM"
  for cidr in "${cidrs[@]}"; do
    python3 -I -c 'import ipaddress, sys; ipaddress.ip_network(sys.argv[1], strict=True)' "$cidr" 2> /dev/null || die "invalid --ssh-from range $cidr"
    if [[ "$cidr" == *:* ]]; then v6+=("$cidr"); else v4+=("$cidr"); fi
  done
  {
    [[ ${#v4[@]} -gt 0 ]] && printf 'add element inet doxland ssh_v4 { %s }\n' "$(IFS=,; printf '%s' "${v4[*]}")"
    [[ ${#v6[@]} -gt 0 ]] && printf 'add element inet doxland ssh_v6 { %s }\n' "$(IFS=,; printf '%s' "${v6[*]}")"
    true
  } > /etc/nftables.d/doxland-ssh.nft
  chmod 0600 /etc/nftables.d/doxland-ssh.nft
  if [[ ! -s /etc/nftables.d/doxland-cloudflare.nft ]]; then
    : > /etc/nftables.d/doxland-cloudflare.nft
  fi
  render_tor_rules
  if ! nft -c -f /etc/nftables.conf; then
    rm -f /etc/nftables.d/doxland-tor.nft
    die "nftables ruleset check failed; the Tor rules were removed so a reboot still loads the previous ruleset"
  fi
  systemctl enable nftables.service > /dev/null
  systemctl reload-or-restart nftables.service
  /usr/local/sbin/doxland-cloudflare-ranges || warn "Cloudflare ranges not refreshed; HTTP(S) stays closed until they are"
  if [[ -s /etc/doxland/telegram-ranges.txt ]]; then
    /usr/local/sbin/doxland-telegram-ranges || warn "Telegram ranges not loaded; doxland-tgbot cannot reach Telegram until they are"
  else
    warn "/etc/doxland/telegram-ranges.txt missing; doxland-tgbot cannot reach Telegram until the operator writes it (OPERATIONS section 17)"
  fi
}

render_tor_rules() {
  local file=/etc/nftables.d/doxland-tor.nft tmp u
  for u in _tor-doxland _tor-probe debian-tor; do
    if ! id -u "$u" > /dev/null 2>&1; then
      rm -f "$file"
      return 0
    fi
  done
  tmp="$(mktemp)"
  sed -e "s/@UID_TOR_DOXLAND@/$(id -u _tor-doxland)/g" -e "s/@UID_TOR_PROBE@/$(id -u _tor-probe)/g" \
    -e "s/@UID_DEBIAN_TOR@/$(id -u debian-tor)/g" "$PROD/nftables/doxland-tor.nft" > "$tmp"
  if grep -q '@UID_' "$tmp"; then
    rm -f "$tmp"
    die "unrendered placeholder in the Tor firewall rules"
  fi
  install -m 0600 "$tmp" "$file"
  rm -f "$tmp"
}

set_env_line() {
  local file="$1" name="$2" value="$3" current="" count tmp
  [[ -f "$file" ]] || return 0
  count="$(grep -c "^$name=" "$file" || true)"
  if [[ "$count" -gt 0 ]]; then
    current="$(grep "^$name=" "$file" | tail -n 1)"
    current="${current#*=}"
  fi
  [[ "$count" -eq 1 && "$current" == "$value" ]] && return 0
  tmp="$(mktemp /etc/doxland/.env.XXXXXX)"
  grep -v "^$name=" "$file" > "$tmp" || true
  printf '%s=%s\n' "$name" "$value" >> "$tmp"
  chmod 0600 "$tmp"
  chown --reference="$file" "$tmp"
  mv -f "$tmp" "$file"
  [[ "$current" == "$value" ]] || ENV_CHANGED=1
}

onion_self_check() {
  local host="$1" tmp code ok=0
  tmp="$(mktemp -d)"
  code="$(curl -s -o "$tmp/body" -D "$tmp/headers" -w '%{http_code}' --max-time 10 -H "Host: $host" \
    -H "X-Forwarded-For: $SYNTHETIC_CIRCUIT" http://127.0.0.1:21080/onion 2> /dev/null || true)"
  if [[ "$code" == 200 ]] && ! grep -qi '^strict-transport-security:' "$tmp/headers" && grep -qF ">$host<" "$tmp/body"; then
    ok=1
  fi
  rm -rf -- "$tmp"
  [[ $ok -eq 1 ]]
}

onion_off() {
  if [[ -e "$ONION_SITE" ]]; then
    a2dissite -q doxland-onion > /dev/null
    apache2ctl -t > /dev/null 2>&1 || die "apache configuration test failed"
    systemctl reload apache2.service
  fi
  systemctl stop tor@doxland.service
}

intro_points() {
  curl -s --max-time 5 http://127.0.0.1:21084/metrics 2> /dev/null |
    awk -v name="tor_hs_intro_established_count{onion=\"${1%.onion}\"}" '$1 == name {printf "%d", $2}'
}

wait_onion_tor() {
  local host="$1" deadline=$((SECONDS + 300)) err="" attempt
  until [[ "$(intro_points "$host")" -ge 3 ]]; do
    ((SECONDS < deadline)) || die "tor@doxland established no introduction points within 5 minutes; it keeps running for diagnosis (OPERATIONS section 28.6)"
    sleep 10
  done
  sleep 60
  for attempt in 1 2 3; do
    err="$("$ONION_PROBE" --check tor 2>&1 > /dev/null)" && break
    [[ $attempt -lt 3 ]] || die "the onion was not reachable through Tor (${err:-no reason}); tor@doxland keeps running for diagnosis (OPERATIONS section 28.6)"
    sleep 90
  done
  [[ "$(python3 -I "$PROD/scripts/onion-key-check.py" "$ONION_DIR")" == "$host" ]] ||
    die "the hostname Tor wrote does not match $host"
}

configure_onion() {
  info "configuring the onion service"
  if ! id -u _tor-doxland > /dev/null 2>&1 || ! id -u _tor-probe > /dev/null 2>&1; then
    die "the Tor instances do not exist; run provision.sh --steps tor first"
  fi
  [[ -s /etc/nftables.d/doxland-tor.nft ]] || die "the Tor firewall rules are not installed; run provision.sh --steps firewall first"
  install -m 0755 "$PROD/scripts/onion-probe.py" "$ONION_PROBE"
  install -m 0644 "$PROD/systemd/doxland-onion-probe.service" "$PROD/systemd/doxland-onion-probe.timer" /etc/systemd/system/
  systemctl daemon-reload
  local host
  host="$(onion_host)"
  ENV_CHANGED=0
  set_env_line /etc/doxland/edge.env DOXLAND_EDGE_ONION_HOST "$host"
  set_env_line /etc/doxland/web.env DOXLAND_ONION_HOST "$host"
  set_env_line /etc/doxland/core.env DOXLAND_CORE_ONION_HOST "$host"
  [[ $ENV_CHANGED -eq 0 ]] ||
    warn "the onion host in edge.env, web.env and core.env is now '${host:-empty}'; run deploy.sh reconfigure (or the next deploy.sh install) so the running services use it"
  apache_onion_files "$host"
  systemctl reset-failed tor@probe.service 2> /dev/null || true
  systemctl start tor@probe.service
  "$ONION_PROBE" --check bootstrap --timeout 300 > /dev/null || die "tor@probe did not bootstrap within 5 minutes; see journalctl -u tor@probe"
  systemctl enable --now doxland-onion-probe.timer > /dev/null 2>&1
  if [[ -z "$host" ]]; then
    onion_off
    warn "no onion key installed; the onion service stays off (OPERATIONS section 28)"
    return 0
  fi
  if ! onion_self_check "$host"; then
    onion_off
    warn "the running release does not serve the onion yet; run deploy.sh reconfigure or deploy.sh install, then provision.sh --steps onion"
    return 0
  fi
  a2ensite -q doxland-onion > /dev/null
  if ! apache2ctl -t > /dev/null 2>&1; then
    a2dissite -q doxland-onion > /dev/null
    die "apache configuration test failed with the onion vhost; it stays disabled"
  fi
  systemctl reload apache2.service
  if ! "$ONION_PROBE" --check local; then
    onion_off
    die "the onion vhost failed its local check and was disabled again"
  fi
  systemctl start tor@doxland.service
  systemctl -q is-active tor@doxland.service || die "tor@doxland did not start; see journalctl -u tor@doxland"
  wait_onion_tor "$host"
  systemctl start --no-block doxland-onion-probe.service
  info "the onion service answers at http://$host/"
}

mask_units() {
  local u
  for u in "$@"; do
    [[ -n "$(systemctl list-unit-files --no-legend "$u" 2> /dev/null)" ]] || continue
    systemctl mask --now "$u" > /dev/null 2>&1 || warn "could not mask $u"
    systemctl reset-failed "$u" 2> /dev/null || true
  done
}

disable_unneeded_units() {
  mask_units "${UNNEEDED_UNITS[@]}"
  compgen -G '/var/lib/snapd/snaps/*.snap' > /dev/null || mask_units "${SNAPD_UNITS[@]}"
  if command -v dmsetup > /dev/null && dmsetup ls --target multipath 2>&1 | grep -qx 'No devices found'; then
    mask_units multipathd.service multipathd.socket
  fi
  if ! command -v iscsiadm > /dev/null || ! iscsiadm -m session > /dev/null 2>&1; then
    mask_units iscsid.service iscsid.socket open-iscsi.service
  fi
}

retire_cloud_user() {
  local u=ubuntu rules=/etc/sudoers.d/90-cloud-init-users
  id -u "$u" > /dev/null 2>&1 || return 0
  if [[ "${SUDO_USER:-}" == "$u" || -s "/home/$u/.ssh/authorized_keys" ]]; then
    warn "the cloud image user $u can still log in; lock it once root or a named administrator has key access"
    return 0
  fi
  usermod --lock --expiredate 1 --shell /usr/sbin/nologin "$u"
  if [[ -f "$rules" ]] && ! grep -vE "^\s*(#|$)|^$u\s" "$rules" | grep -q .; then
    rm -f "$rules"
  fi
}

harden_host() {
  info "applying host hardening"
  install -m 0644 "$PROD/sysctl/99-doxland.conf" /etc/sysctl.d/99-doxland.conf
  /usr/lib/systemd/systemd-sysctl /etc/sysctl.d/99-doxland.conf || die "the kernel refused a setting of /etc/sysctl.d/99-doxland.conf"
  systemctl mask --now systemd-coredump.socket > /dev/null 2>&1 || true
  if systemctl list-unit-files rsyslog.service > /dev/null 2>&1; then
    systemctl disable --now rsyslog.service > /dev/null 2>&1 || true
    systemctl mask rsyslog.service > /dev/null
    rm -f /var/log/syslog* /var/log/auth.log* /var/log/kern.log* /var/log/mail.log* /var/log/mail.err*
  fi
  disable_unneeded_units
  [[ ! -d /etc/needrestart/conf.d ]] || install -m 0644 "$PROD/needrestart/doxland.conf" /etc/needrestart/conf.d/doxland.conf
  grep -qw 'lockdown=confidentiality' /proc/cmdline ||
    warn "the kernel runs without lockdown=confidentiality; add it to the boot command line where the boot chain allows it (OPERATIONS section 18.6)"
  if [[ -d /etc/cloud && ! -e /etc/cloud/cloud-init.disabled ]]; then
    touch /etc/cloud/cloud-init.disabled
    info "cloud-init disabled: the provider's user data no longer runs at boot"
  fi
  if [[ -e /etc/cloud/cloud-init.disabled && -d /var/lib/cloud/instances ]] && command -v cloud-init > /dev/null; then
    cloud-init clean --logs > /dev/null
    info "cloud-init's cached user data and logs removed: they can hold the provider's initial root password"
  fi
  systemctl reset-failed 'cloud-init*' 2> /dev/null || true
  retire_cloud_user
  install -m 0644 "$PROD/ssh/00-doxland.conf" /etc/ssh/sshd_config.d/00-doxland.conf
  if ! sshd -t; then
    rm -f /etc/ssh/sshd_config.d/00-doxland.conf
    die "sshd rejected the hardening drop-in; it was removed"
  fi
  local effective want
  effective="$(sshd -T)" || die "sshd -T failed"
  for want in "${SSHD_REQUIRED[@]}"; do
    grep -qx "$want" <<< "$effective" ||
      die "sshd does not apply '$want': an earlier file in /etc/ssh/sshd_config.d or the main configuration overrides /etc/ssh/sshd_config.d/00-doxland.conf"
  done
  systemctl reload ssh.service 2> /dev/null || systemctl reload sshd.service 2> /dev/null || true
}

write_default() {
  local file="$1"
  shift
  local tmp
  tmp="$(mktemp /etc/default/.doxland.XXXXXX)"
  printf '%s\n' "$@" > "$tmp"
  chmod 0600 "$tmp"
  chown root:root "$tmp"
  mv -f "$tmp" "$file"
}

wait_metrics() {
  local name="$1" url="$2" i
  for ((i = 0; i < 30; i++)); do
    if curl -s -o /dev/null --max-time 2 -w '%{http_code}' "$url" 2> /dev/null | grep -qx 200; then
      info "$name answers on $url"
      return 0
    fi
    sleep 1
  done
  warn "$name does not answer on $url; see journalctl -u $name"
}

configure_observability() {
  [[ $OBSERVABILITY -eq 1 ]] || return 0
  info "installing Prometheus and the exporters"
  apt-get install -y -q --no-install-recommends "${OBS_PACKAGES[@]}"
  printf 'add rule inet doxland output meta skuid %s counter reject\n' "$(id -u prometheus)" > /etc/nftables.d/doxland-observability.nft
  chmod 0600 /etc/nftables.d/doxland-observability.nft
  nft -c -f /etc/nftables.conf || die "nftables ruleset check failed"
  systemctl reload nftables.service
  install -d -m 0755 -o root -g root /etc/prometheus /etc/prometheus/rules
  install -m 0644 "$PROD/observability/prometheus/prometheus.yml" /etc/prometheus/prometheus.yml
  install -m 0644 "$PROD"/observability/prometheus/rules/*.yml /etc/prometheus/rules/
  promtool check config /etc/prometheus/prometheus.yml > /dev/null || die "promtool rejected /etc/prometheus/prometheus.yml"
  install -d -m 0755 -o root -g prometheus /var/lib/prometheus/node-exporter
  write_default /etc/default/prometheus \
    'ARGS="--config.file=/etc/prometheus/prometheus.yml --web.listen-address=127.0.0.1:9090 --storage.tsdb.path=/var/lib/prometheus/metrics2 --storage.tsdb.retention.time=30d"'
  write_default /etc/default/prometheus-node-exporter \
    'ARGS="--web.listen-address=127.0.0.1:9100 --collector.textfile.directory=/var/lib/prometheus/node-exporter"'
  write_default /etc/default/prometheus-postgres-exporter \
    "DATA_SOURCE_NAME=postgresql://doxland_monitor:$PG_DOXLAND_MONITOR_PASSWORD@127.0.0.1:5432/doxland?sslmode=disable" \
    'ARGS="--web.listen-address=127.0.0.1:9187 --no-collector.stat_bgwriter --collector.stat_statements"'
  write_default /etc/default/prometheus-redis-exporter \
    "REDIS_ADDR=redis://127.0.0.1:21379" \
    "REDIS_USER=monitor" \
    "REDIS_PASSWORD=$VALKEY_MONITOR_PASSWORD" \
    "REDIS_EXPORTER_CONFIG_COMMAND=-" \
    'ARGS="--web.listen-address=127.0.0.1:9121 --check-single-streams=db0=doxland:events"'
  local unit
  for unit in "${OBS_PACKAGES[@]}"; do
    systemctl enable "$unit.service" > /dev/null
    systemctl restart "$unit.service"
  done
  wait_metrics prometheus http://127.0.0.1:9090/-/ready
  wait_metrics prometheus-node-exporter http://127.0.0.1:9100/metrics
  wait_metrics prometheus-postgres-exporter http://127.0.0.1:9187/metrics
  wait_metrics prometheus-redis-exporter http://127.0.0.1:9121/metrics
  info "import infra/prod/observability/grafana/doxland-overview.json into Grafana (it reads Prometheus at 127.0.0.1:9090 through an SSH tunnel)"
}

run_steps() {
  local step
  for step in "${STEP_NAMES[@]}"; do
    [[ " ${STEPS[*]} " == *" $step "* ]] || continue
    case "$step" in
      resolver) configure_resolver ;;
      tor) install_tor ;;
      firewall) configure_firewall ;;
      apache) configure_apache ;;
      onion) configure_onion ;;
      observability)
        OBSERVABILITY=1
        . /etc/doxland/secrets.env
        configure_observability
        ;;
    esac
  done
  info "done: ${STEPS[*]}"
}

main() {
  parse_args "$@"
  preflight
  if [[ ${#STEPS[@]} -gt 0 ]]; then
    run_steps
    return 0
  fi
  configure_resolver
  install_packages
  install_tor
  create_users
  create_dirs
  install_uv_python
  install_valkey
  generate_secrets
  configure_postgres
  configure_php
  install_units
  configure_apache
  configure_firewall
  configure_onion
  configure_observability
  harden_host
  info "done; next: install the origin certificate files, write /etc/doxland/backup-recipients.txt, then run deploy.sh install"
}

main "$@"
