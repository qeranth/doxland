# doxland

A fast, private paste site. Plain text first, end-to-end encrypted when you want it, and readable on anything from a terminal to a phone.

doxland is a complete, self-hostable platform: a Rust core, a Laravel web front end, a Go edge gateway, a Go command-line client, a Python content scanner and a TypeScript browser client. Everything in this repository is what runs the site.

## Features

**Pastes**
- Plain-text-first rendering. A built-in detection engine (Rust, also compiled to WebAssembly) shows text as text and switches to syntax highlighting only when it is confident the paste is code.
- Revisions with diffs, forks, collections, bookmarks, trending, Atom feeds, embeds and ASCII QR codes.
- Expiry by time or by view count. Public, unlisted and private visibility.

**Privacy and encryption**
- Every non-public paste is end-to-end encrypted in the browser or the CLI. The key travels in the URL fragment and never reaches the server.
  - Key-committing, chunked AES-256-GCM with padding.
  - Encrypted titles, metadata and comments.
  - An optional Argon2id passphrase, as a second factor or on its own.
- Public pastes and all server-side data are sealed at rest by `doxland-keyd`.
  - Its master key lives only in memory and is unsealed by the operator after each boot.
  - Key rotation is built in.
- A reproducible client bundle with Subresource Integrity, plus a `/verify` page and a `verify-site` CLI command to check that a server serves exactly the published client.
- Guests get no session or tracking cookies.

**Accounts and community**
- Passkeys and TOTP two-step sign-in.
- End-to-end encrypted direct messages and groups (Olm/Megolm through vodozemac).
- Friends, crews, reactions, replies, mentions and notifications.

**Operations**
- Reports, appeals, a moderation queue and takedowns. The scanner flags leaked secrets, spam and personal data for human review.
- A versioned REST API (`/api/v1`) with an OpenAPI description, a generated TypeScript client and server-sent events.
- A Telegram bot for notifications and Telegram Stars payments.
- Optional Tor onion service with `Onion-Location`.
- 27 interface languages, including right-to-left Arabic, Persian and Urdu.

## Architecture

| Component | Language | Directory | Role |
|---|---|---|---|
| core | Rust (Axum, sqlx) | `core/` | Pastes, accounts, search, encryption and the public and internal APIs |
| keyd | Rust | `core/crates/doxland-keyd` | Key service that seals data at rest; the master key stays in RAM |
| media | Rust | `core/crates/doxland-media*` | Isolated image re-encoding worker |
| web | PHP 8.3 (Laravel) | `web/` | Server-rendered site, accounts and admin; talks to core over an HMAC-signed internal API |
| edge | Go | `edge/` | Front gateway: routing, limits, headers and compression |
| client | TypeScript + WebAssembly | `web/resources`, `clients/typescript` | Browser encryption, proof-of-work and the generated API client |
| cli | Go | `cli/` | `doxland` command-line client |
| scanner | Python | `scanner/` | Flags secrets, links, spam and personal data for review |
| pay | Go | `pay/` | Watch-only crypto payments and Telegram Stars, with a double-entry ledger |
| tgbot | Go | `tgbot/` | Telegram bot and channel announcer |
| cards | Go | `cards/` | Open Graph preview cards |
| infra | Bash, Python | `infra/` | Development stack, CI checks, release build and production provisioning |

Data lives in PostgreSQL 18, with separate schemas and roles for core and web, and in Valkey 8.

## Requirements

The scripts are written for **Ubuntu 24.04** (or another Debian-based system with `apt`) on x86-64.

| Tool | Version |
|---|---|
| Rust | 1.97 or newer, through `rustup`, with the `wasm32-unknown-unknown` target |
| wasm-bindgen CLI | 0.2.130 |
| Go | 1.26 |
| PHP | 8.3, with Composer and the `intl`, `sodium`, `pdo_pgsql`, `mbstring`, `xml`, `curl`, `bcmath`, `opcache` and `pcntl` extensions |
| Node.js | 22.22 or newer, with npm |
| Python | 3.14, with [uv](https://docs.astral.sh/uv/) |
| PostgreSQL | 18 (installed by the setup script) |
| Valkey | 8.1 (built from source by the setup script) |
| Other | `bash` 4.4+, `curl`, `flock`, `ss`, `tar`, `zstd`, `age` |

Chromium is optional. The seeder uses it to create sample social content.

## Quick start

These steps give you a complete local copy of the site at <http://127.0.0.1:21080>. Everything the stack creates (databases, secrets, logs and uploads) lives in `~/.local/share/doxland-qa`, or in `$DOXLAND_QA` if you set it.

```bash
git clone https://github.com/qeranth/doxland.git
cd doxland

# 1. Install PostgreSQL 18 (asks for sudo), build Valkey, and wire up PHP
infra/ci/setup-qa.sh postgres valkey php promtool

# 2. Install the PHP, Node and Python dependencies
make deps

# 3. Build every component
infra/dev/stack.sh build

# 4. Start the stack. Secrets are generated on the first start.
infra/dev/stack.sh start

# 5. Fill it with sample users, pastes and content
infra/dev/stack.sh seed
```

Open <http://127.0.0.1:21080>.

The seeded admin and moderator credentials are written to `~/.local/share/doxland-qa/secrets/admin.txt`. Print the current two-step code with:

```bash
infra/dev/stack.sh totp admin
```

Passkeys need a hostname instead of an IP address:

```bash
infra/dev/stack.sh public-host localhost:21080
infra/dev/stack.sh restart
```

Then use <http://localhost:21080>.

### Everyday commands

| Command | What it does |
|---|---|
| `infra/dev/stack.sh status` | Show every part and whether it is healthy |
| `infra/dev/stack.sh logs -f [part…]` | Follow the logs |
| `infra/dev/stack.sh restart [part…]` | Restart everything or the named parts |
| `infra/dev/stack.sh build [target…]` | Rebuild (`core keyd media web client scanner edge pay tgbot cards`) |
| `infra/dev/stack.sh migrate [core\|web\|pay\|tgbot]` | Run database migrations |
| `infra/dev/stack.sh doctor` | Check tools, builds, configuration and running services |
| `infra/dev/stack.sh smoke` | End-to-end smoke test of the running stack |
| `infra/dev/stack.sh stop` | Stop everything |
| `infra/dev/stack.sh reset --yes` | Delete all local data and start over |

### Local ports

| Service | Address |
|---|---|
| Site (edge) | `127.0.0.1:21080` |
| Web | `127.0.0.1:21081` |
| Core public / internal / metrics | `127.0.0.1:21090` / `21091` / `21092` |
| Scanner | `127.0.0.1:21095` |
| Payments | `127.0.0.1:21100` |
| Telegram bot | `127.0.0.1:21110` |
| Preview cards | `127.0.0.1:21120` |
| PostgreSQL | `127.0.0.1:21432` |
| Valkey | `127.0.0.1:21379` |
| Production-like front (`make stack-prod`) | `https://localhost:21443` |

Payments and the Telegram bot run against local fakes in development. No real funds or bot tokens are involved.

## Tests and checks

```bash
make check     # lint, tests, fuzzing, build, dependency audit, benchmarks and the reproducible client check
make test      # tests only
make lint      # linters only
```

Every component also has its own targets, for example `make core-test`, `make web-test`, `make edge-test` or `make scanner-test`. The cross-language encryption test vectors in `docs/vectors` are checked byte for byte against the Rust, Go and TypeScript implementations.

## Production deployment

The production scripts prepare a single **Ubuntu 24.04** host. On that host:
- every service runs as its own system user under hardened systemd units;
- PostgreSQL, Valkey, the core and the web front end listen only on localhost;
- Apache terminates TLS for traffic that arrives through **Cloudflare**, with Authenticated Origin Pulls;
- a Tor onion service can run next to it.

### 1. Build a release

On a build machine with the toolchains above, run from a clean checkout:

```bash
make release
```

This writes `dist/doxland-<version>.tar.zst` with its `.sha256` file, plus a CLI archive.

### 2. Provision the host

Copy the repository (at least `infra/`) to the server and run as root:

```bash
infra/prod/provision.sh --domain example.org --contact admin@example.org \
  --ssh-from 203.0.113.0/24 --observability
```

The script is safe to run again: it never replaces existing secrets, data or certificates. It installs PostgreSQL 18, Valkey, PHP, uv and Python, Tor and Apache. It also sets up the firewall, the users, the directories and the generated secrets in `/etc/doxland`. `--observability` adds Prometheus with the doxland alert rules, bound to localhost.

Then:
- Install the Cloudflare origin certificate, its key and the origin pull CA as `/etc/ssl/doxland/origin.pem`, `origin.key` and `cloudflare-origin-pull-ca.pem`.
- Put the [age](https://age-encryption.org) public keys of your offline backup identities in `/etc/doxland/backup-recipients.txt`. Backups stay off until you do.
- To enable payments or the Telegram bot, fill in `/etc/doxland/pay.env` and `/etc/doxland/tgbot.env`, using `infra/prod/env/*.example` as a reference.

### 3. Initialise the key service (first install only)

The first install stops until the key service has a keyring. Create it once, and keep whatever it prints offline:

```bash
sudo -u doxland-keyd /opt/doxland/keyd/bin/doxland-keyd init \
  --keyring-dir /var/lib/doxland-keyd --passphrase
```

`--shares K/N` splits the root key into K-of-N shares instead of, or in addition to, a passphrase.

### 4. Install

```bash
infra/prod/deploy.sh install dist/doxland-<version>.tar.zst <sha256>
```

The deploy checks the archive and migrates the databases. It switches services one by one and rolls back on its own if a health check fails.

Other deploy commands:
- `deploy.sh status` shows the current state.
- `deploy.sh rollback` returns to the previous release.
- `deploy.sh reconfigure` applies edited env files.
- `deploy.sh keyd-upgrade` moves the key service to a new binary. Run it in a maintenance window, because a restart seals the key service.

### 5. Unseal after every boot

The key service always starts sealed, and the site cannot read sealed data until you unseal it:

```bash
/opt/doxland/keyd/bin/doxland-keyd ctl --socket /run/doxland-keyd/admin.sock unseal
```

Use `ctl … status` to check its state and `ctl … kek rotate` to rotate the key-encryption key.

### 6. Create the first admin

```bash
systemd-run --pty --quiet --collect --uid=doxland-web --gid=doxland-web \
  -p SupplementaryGroups=doxland-keyd-clients -p EnvironmentFile=/etc/doxland/web.env \
  -p WorkingDirectory=/opt/doxland/current/web \
  /usr/bin/php8.3 -c /etc/doxland/php/doxland-web-cli.ini artisan doxland:create-admin
```

The admin area requires two-step sign-in, so enrol TOTP or a passkey on first sign-in.

### Optional: onion service

The `onion` provisioning step (`provision.sh --steps tor,onion`) publishes the site as a Tor v3 onion service and adds `Onion-Location` to the clearnet pages.

To keep an existing address, such as a vanity one, pipe a tar archive of `hostname`, `hs_ed25519_public_key` and `hs_ed25519_secret_key` into the installer as root:

```bash
tar -cf - hostname hs_ed25519_public_key hs_ed25519_secret_key | infra/prod/scripts/onion-key-install.sh
```

## Command-line client

```bash
make cli-build                                    # builds cli/bin/doxland
cli/bin/doxland paste notes.txt                   # create a paste
cli/bin/doxland get <url>                         # print it, decrypting when the URL carries the key
cli/bin/doxland --help                            # every command
```

The client talks to the server in `--url`, then `$DOXLAND_URL`, then its config file. Its commands are:
- `paste`, `edit` and `get` to write and read pastes;
- `history`, `diff`, `fork`, `revision`, `forks` and `delete` for revisions and copies;
- `list`, `trending` and `collection` to browse;
- `qr`, `whoami`, `ping`, `config` and `completion`;
- `verify-site`, which checks a live site against a local reproducible build.

Run `make cli-docs` to build the manual page and the shell completions.

## API

The REST API lives under `/api/v1`. Its OpenAPI sources are in `docs/api`, and `make api-bundle` assembles them into a single document. `clients/typescript` holds the generated TypeScript client.

## Security

Please do not open public issues for vulnerabilities. Report them privately through GitHub's **Report a vulnerability** button on the Security tab.

## License

doxland is free software under the [GNU Affero General Public License v3.0](LICENSE). If you run a modified version as a network service, you must offer its source code to its users.
