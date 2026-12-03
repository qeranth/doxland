import base64
import hashlib
import hmac
import json
import os
import re
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zlib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent


RATE_LIMIT_ATTEMPTS = 12
RATE_LIMIT_WAIT = 120


class SeedError(Exception):
    pass


@dataclass(frozen=True)
class Key:
    key_id: str
    secret: bytes = field(repr=False)


@dataclass(frozen=True)
class Sample:
    title: str
    syntax: str
    content: str
    display: str = "auto"
    visibility: str = "public"
    expiry: str = "never"
    burn_after_read: bool = False
    password: str | None = field(default=None, repr=False)
    comments_enabled: bool = True

    @property
    def protected(self) -> bool:
        return self.visibility != "public" or self.burn_after_read or self.password is not None


@dataclass
class Flagged:
    sample: Sample
    flag: dict[str, Any] | None


@dataclass(frozen=True)
class Catalogue:
    pinned: list[Sample]
    pastes: list[Sample]
    anonymous: list[Sample]
    flagged: list[Flagged]


MEMBERS = frozenset(
    {"file", "title", "syntax", "display", "visibility", "expiry", "burn_after_read", "password", "comments_enabled"}
)
LISTS = ("pinned", "pastes", "anonymous", "flagged")
DISPLAYS = frozenset({"auto", "text", "code"})
VISIBILITIES = frozenset({"public", "unlisted", "private"})
EXPIRIES = frozenset({"never", "10m", "1h", "1d", "1w", "1M", "1y"})
EXPIRY_SECONDS = {"10m": 600, "1h": 3600, "1d": 86400, "1w": 604800, "1M": 2592000, "1y": 31536000}
SEAL_TIMEOUT = 120
FILE_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,99}(?:/[A-Za-z0-9][A-Za-z0-9._-]{0,99}){0,2}")
SYNTAX = re.compile(r"[a-z0-9_+-]{1,32}")
MAX_TITLE = 120
MAX_SAMPLE_BYTES = 2 * 1024 * 1024
REQUIRED_TITLES = (
    "welcome to doxland",
    "fizzbuzz in python",
    "tiny http server in go",
    "rust: parse key=value lines",
    "debounce helper",
    "Türkçe not: alışveriş listesi",
    "release notes draft",
    "laravel route with constraint",
    "BEST DEALS CLICK NOW",
    "newsletter export",
    "deploy key (do not use)",
    "aws credentials sample",
)


def member(item: dict[str, Any], name: str, kind: type, default: Any) -> Any:
    value = item.get(name, default)
    if type(value) is not kind:
        raise SeedError(f"sample {item.get('file')!r}: {name} must be a {kind.__name__}")
    return value


def sample_from(item: object, extra: frozenset[str] = frozenset()) -> Sample:
    if not isinstance(item, dict):
        raise SeedError("every sample entry is a JSON object")
    unknown = sorted(set(item) - MEMBERS - extra)
    if unknown:
        raise SeedError(f"sample {item.get('file')!r}: unknown member {unknown[0]!r}")
    name = member(item, "file", str, "")
    if FILE_NAME.fullmatch(name) is None:
        raise SeedError(f"sample file {name!r} is not a relative path under infra/dev/seed/pastes")
    title, syntax = member(item, "title", str, ""), member(item, "syntax", str, "")
    display = member(item, "display", str, "auto" if syntax in {"auto", "text"} else "code")
    visibility, expiry = member(item, "visibility", str, "public"), member(item, "expiry", str, "never")
    if len(title) > MAX_TITLE or SYNTAX.fullmatch(syntax) is None:
        raise SeedError(f"sample {name!r}: title over {MAX_TITLE} characters or malformed syntax")
    if display not in DISPLAYS or visibility not in VISIBILITIES or expiry not in EXPIRIES:
        raise SeedError(f"sample {name!r}: display, visibility or expiry outside its list")
    if display != "code" and syntax not in {"auto", "text"}:
        raise SeedError(f"sample {name!r}: display {display} needs syntax text or auto (SPEC §21.6.4)")
    root = (HERE / "pastes").resolve()
    path = (root / name).resolve()
    if not path.is_relative_to(root) or not path.is_file():
        raise SeedError(f"sample file {name!r} is missing from infra/dev/seed/pastes")
    data = path.read_bytes()
    if not 0 < len(data) <= MAX_SAMPLE_BYTES or b"\0" in data:
        raise SeedError(f"sample {name!r}: content must be 1 byte to 2 MiB without NUL")
    return Sample(
        title=title,
        syntax=syntax,
        content=data.decode("utf-8"),
        display=display,
        visibility=visibility,
        expiry=expiry,
        burn_after_read=member(item, "burn_after_read", bool, False),
        password=secrets.token_urlsafe(12) if member(item, "password", bool, False) else None,
        comments_enabled=member(item, "comments_enabled", bool, True),
    )


def flag_of(item: dict[str, Any]) -> dict[str, Any] | None:
    flag = item.get("flag")
    if flag is not None and not isinstance(flag, dict):
        raise SeedError(f"sample {item.get('file')!r}: flag must be an object")
    return flag


def entries(raw: dict[str, Any], name: str) -> list[Any]:
    value = raw.get(name)
    if not isinstance(value, list):
        raise SeedError(f"samples.json: {name} must be a list")
    return value


def load_catalogue() -> Catalogue:
    try:
        raw = json.loads((HERE / "samples.json").read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, ValueError) as exc:
        raise SeedError(f"samples.json unreadable ({type(exc).__name__})") from None
    if not isinstance(raw, dict) or set(raw) != set(LISTS):
        raise SeedError(f"samples.json must hold exactly the lists {', '.join(LISTS)}")
    flagged = [Flagged(sample_from(i, frozenset({"flag"})), flag_of(i)) for i in entries(raw, "flagged")]
    cat = Catalogue(
        pinned=[sample_from(i) for i in entries(raw, "pinned")],
        pastes=[sample_from(i) for i in entries(raw, "pastes")],
        anonymous=[sample_from(i) for i in entries(raw, "anonymous")],
        flagged=flagged,
    )
    samples = [*cat.pinned, *cat.pastes, *cat.anonymous, *(f.sample for f in cat.flagged)]
    titles: set[str] = set()
    for sample in samples:
        if sample.title in titles:
            raise SeedError(f"samples.json: the title {sample.title!r} is used twice")
        titles.add(sample.title)
    missing = [t for t in REQUIRED_TITLES if t not in titles]
    if missing:
        raise SeedError(f"samples.json: the demo needs the sample titled {missing[0]!r}")
    if sum(1 for s in cat.pastes if s.password) > 1:
        raise SeedError("samples.json: at most one locked sample")
    return cat


@dataclass(frozen=True)
class Actor:
    header: str
    name: str
    ip: str


@dataclass(frozen=True)
class Account:
    id: str
    username: str
    role: str

    def actor(self, ip: str) -> Actor:
        return Actor(f"user:{self.id}:{self.role}", self.username, ip)


SCANNER = Actor("service:scanner", "-", "-")
UNRESERVED = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")


def encode(value: str) -> str:
    return "".join(chr(b) if b in UNRESERVED else f"%{b:02X}" for b in value.encode())


def canonical_query(query: dict[str, str]) -> str:
    return "&".join(f"{encode(k)}={encode(v)}" for k, v in sorted(query.items()))


class Core:
    def __init__(self, base: str, web: Key, scanner: Key, prefix: str = "DOXLAND-HMAC-SHA256") -> None:
        parsed = urllib.parse.urlsplit(base)
        if parsed.scheme != "http" or parsed.hostname not in {"127.0.0.1", "::1"}:
            raise SeedError("internal URLs must be loopback http URLs")
        self.base = base.rstrip("/")
        self.web = web
        self.scanner = scanner
        self.prefix = prefix
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def call(
        self,
        method: str,
        path: str,
        actor: Actor,
        body: dict[str, Any] | None = None,
        query: dict[str, str] | None = None,
    ) -> tuple[int, dict[str, Any]]:
        key = self.scanner if actor is SCANNER else self.web
        full = "/internal/v1" + path
        raw = json.dumps(body, separators=(",", ":")).encode() if body is not None else b""
        stamp = str(int(time.time()))
        nonce = base64.urlsafe_b64encode(secrets.token_bytes(16)).rstrip(b"=").decode()
        cq = canonical_query(query or {})
        canonical = "\n".join(
            [
                self.prefix,
                method,
                full,
                cq,
                stamp,
                nonce,
                key.key_id,
                actor.header,
                actor.name,
                actor.ip,
                hashlib.sha256(raw).hexdigest(),
            ]
        )
        headers = {
            "X-Doxland-Key-Id": key.key_id,
            "X-Doxland-Timestamp": stamp,
            "X-Doxland-Nonce": nonce,
            "X-Doxland-Actor": actor.header,
            "X-Doxland-Actor-Name": actor.name,
            "X-Doxland-Client-Ip": actor.ip,
            "X-Doxland-Signature": hmac.new(key.secret, canonical.encode(), hashlib.sha256).hexdigest(),
            "X-Request-Id": secrets.token_hex(16),
            "Accept": "application/json",
        }
        if body is not None:
            headers["Content-Type"] = "application/json"
        url = self.base + full + ("?" + cq if cq else "")
        request = urllib.request.Request(url, data=raw if body is not None else None, method=method, headers=headers)
        try:
            with self.opener.open(request, timeout=20) as response:
                status = response.status
                payload = response.read()
        except urllib.error.HTTPError as exc:
            status = exc.code
            payload = exc.read()
        except OSError as exc:
            raise SeedError(f"{method} {path}: {self.base} unreachable ({type(exc).__name__})") from None
        data: dict[str, Any] = {}
        if payload:
            try:
                parsed_body = json.loads(payload)
            except ValueError:
                raise SeedError(f"{method} {path}: response is not JSON") from None
            if isinstance(parsed_body, dict):
                data = parsed_body
        return status, data

    def expect(
        self,
        step: str,
        expected: set[int],
        method: str,
        path: str,
        actor: Actor,
        body: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        status, data = self.call(method, path, actor, body)
        if status not in expected:
            error = data.get("error")
            code = error.get("code") if isinstance(error, dict) else None
            raise SeedError(f"{step}: core answered {status} {code or ''}".rstrip())
        return data


def leading_zero_bits(digest: bytes) -> int:
    value = int.from_bytes(digest, "big")
    return len(digest) * 8 - value.bit_length()


def solve(challenge: str, bits: int) -> str:
    nonce = 0
    while True:
        if leading_zero_bits(hashlib.sha256(f"{challenge}:{nonce}".encode()).digest()) >= bits:
            return str(nonce)
        nonce += 1


def pow_for(core: Core, scope: str, actor: Actor) -> dict[str, str]:
    data = core.expect(f"pow challenge ({scope})", {200}, "POST", "/pow/challenge", actor, {"scope": scope})
    challenge = str(data["challenge"])
    return {"challenge": challenge, "nonce": solve(challenge, int(data["bits"]))}


def seal(sample: Sample, expiry: str) -> tuple[str, str]:
    tool = os.environ.get("DOXLAND_SEED_SEAL_TOOL", "")
    if not tool or not os.access(tool, os.X_OK):
        raise SeedError("protected samples are sealed end to end; DOXLAND_SEED_SEAL_TOOL must name cli/bin/sealpaste")
    hint = {"text": "plain", "code": sample.syntax}.get(sample.display, "auto")
    request = {
        "content": sample.content,
        "title": sample.title,
        "syntax_hint": hint,
        "expires_at": int(time.time()) + EXPIRY_SECONDS[expiry] if expiry in EXPIRY_SECONDS else 0,
        "burn_after_read": sample.burn_after_read,
        "passphrase": sample.password or "",
    }
    try:
        done = subprocess.run(
            [tool], input=json.dumps(request).encode(), capture_output=True, timeout=SEAL_TIMEOUT, check=False
        )
        sealed = json.loads(done.stdout) if done.returncode == 0 else None
    except OSError, subprocess.TimeoutExpired, ValueError:
        sealed = None
    if not isinstance(sealed, dict) or not isinstance(sealed.get("content"), str):
        raise SeedError(f"sealing {sample.title!r} failed")
    return str(sealed["content"]), str(sealed.get("fragment", ""))


def create(core: Core, sample: Sample, actor: Actor, needs_pow: bool, expiry: str) -> tuple[str, str]:
    content, fragment = seal(sample, expiry) if sample.protected else (sample.content, "")
    body: dict[str, Any] = {
        "title": "" if sample.protected else sample.title,
        "content": content,
        "syntax": "text" if sample.protected else sample.syntax,
        "display": "auto" if sample.protected else sample.display,
        "expiry": expiry,
        "visibility": sample.visibility,
        "burn_after_read": sample.burn_after_read,
        "password": None,
        "encrypted": sample.protected,
        "comments_enabled": sample.comments_enabled and not sample.burn_after_read,
        "max_views": None,
        "fork_of": None,
        "e2e": None,
        "pow": None,
        "idempotency_key": None,
    }
    data = post_paste(core, actor, body, f"create paste {sample.title!r}", needs_pow)
    return str(data["paste"]["id"]), fragment


def post_paste(core: Core, actor: Actor, body: dict[str, Any], step: str, needs_pow: bool) -> dict[str, Any]:
    for _ in range(RATE_LIMIT_ATTEMPTS):
        body["pow"] = pow_for(core, "paste", actor) if needs_pow else None
        status, data = core.call("POST", "/pastes", actor, body)
        if status == 201:
            return data
        error = data.get("error")
        code = error.get("code") if isinstance(error, dict) else None
        if status != 429 or not isinstance(error, dict):
            raise SeedError(f"{step}: core answered {status} {code or ''}".rstrip())
        wait = error.get("retry_after")
        time.sleep(min(wait if isinstance(wait, int) and wait > 0 else RATE_LIMIT_WAIT, RATE_LIMIT_WAIT) + 1)
    raise SeedError(f"{step}: core still answers 429 rate_limited")


def documentation_ip(n: int) -> str:
    nets = ("192.0.2", "198.51.100", "203.0.113")
    return f"{nets[n % 3]}.{10 + n % 240}"


def load_accounts() -> dict[str, Account]:
    raw = json.load(sys.stdin)
    accounts: dict[str, Account] = {}
    for item in raw["accounts"]:
        a = Account(id=str(item["id"]), username=str(item["username"]), role=str(item["role"]))
        accounts[a.username] = a
    for required in ("qa_admin", "qa_moderator", "ayla_dev", "deniz_ops", "mert_codes", "zoe_writes"):
        if required not in accounts:
            raise SeedError(f"account {required} missing from the account seed")
    return accounts


def key_from_env(prefix: str) -> Key:
    key_id = os.environ.get(f"{prefix}_KEY_ID", "")
    secret_hex = os.environ.get(f"{prefix}_KEY", "")
    if not key_id or len(secret_hex) != 64:
        raise SeedError(f"{prefix}_KEY_ID and {prefix}_KEY are required")
    return Key(key_id, bytes.fromhex(secret_hex))


def credentials_path() -> str:
    return os.environ.get("DOXLAND_SEED_CREDENTIALS_FILE", "")


def read_credentials() -> dict[str, str]:
    path = credentials_path()
    if not path or not os.path.exists(path):
        return {}
    values: dict[str, str] = {}
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            name, sep, value = line.rstrip("\n").partition("=")
            if sep:
                values[name] = value
    return values


def append_credentials(lines: list[str]) -> None:
    path = credentials_path()
    if not path:
        return
    fd = os.open(path, os.O_WRONLY | os.O_APPEND)
    with os.fdopen(fd, "a", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")


def error_code(data: dict[str, Any]) -> str | None:
    error = data.get("error")
    if isinstance(error, dict):
        code = error.get("code")
        return code if isinstance(code, str) else None
    return None


def list_all(core: Core, path: str, actor: Actor) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    after: str | None = None
    while True:
        query = {"limit": "100"}
        if after:
            query["after"] = after
        status, data = core.call("GET", path, actor, query=query)
        if status != 200:
            raise SeedError(f"list {path}: core answered {status} {error_code(data) or ''}".rstrip())
        page = data.get("items")
        if not isinstance(page, list):
            raise SeedError(f"list {path}: malformed page")
        items.extend(i for i in page if isinstance(i, dict))
        nxt = data.get("next")
        if not isinstance(nxt, str) or not nxt:
            return items
        after = nxt


class Tiers:
    def __init__(self, core: Core) -> None:
        self.core = core
        self.cache: dict[str, dict[str, Any] | None] = {}

    def of(self, actor: Actor) -> dict[str, Any] | None:
        if actor.header in self.cache:
            return self.cache[actor.header]
        if actor.header == "anon":
            status, data = self.core.call("GET", "/ranks/limits", actor)
            tiers = data.get("tiers") if status == 200 else None
            tier = (
                next((t for t in tiers if isinstance(t, dict) and t.get("tier") == "guest"), None)
                if isinstance(tiers, list)
                else None
            )
        else:
            status, data = self.core.call("GET", "/account/limits", actor)
            found = data.get("tier") if status == 200 else None
            tier = found if isinstance(found, dict) else None
        if status not in {200, 404} or (status == 200 and tier is None):
            raise SeedError(f"tier limits: core answered {status} {error_code(data) or ''}".rstrip())
        self.cache[actor.header] = tier
        return tier


def expiry_for(sample: Sample, tier: dict[str, Any] | None) -> str:
    if tier is None:
        return sample.expiry
    allowed = tier.get("expiries")
    if isinstance(allowed, list) and sample.expiry in allowed:
        return sample.expiry
    default = tier.get("default_expiry")
    if not isinstance(default, str) or default not in EXPIRIES:
        raise SeedError(f"tier {tier.get('tier')!r} has no usable default expiry")
    return default


class Pastes:
    def __init__(self, core: Core, staff: Actor) -> None:
        self.core = core
        self.tiers = Tiers(core)
        self.known: dict[tuple[str, str | None], str] = {}
        self.fragments: dict[str, str] = {}
        self.hidden: set[str] = set()
        for item in list_all(core, "/mod/pastes", staff):
            if item.get("status") not in {"active", "hidden"}:
                continue
            owner = item.get("owner_name")
            key = (str(item.get("title") or ""), owner if isinstance(owner, str) else None)
            self.known.setdefault(key, str(item["id"]))
            if item.get("status") == "hidden":
                self.hidden.add(str(item["id"]))
        self.created = 0

    def fresh(self, sample: Sample, actor: Actor, *, anonymous_pow: bool = False) -> str:
        tier = self.tiers.of(actor)
        needs_pow = anonymous_pow if tier is None else tier.get("pow") == "required"
        self.created += 1
        pid, fragment = create(self.core, sample, actor, needs_pow, expiry_for(sample, tier))
        if fragment:
            self.fragments[pid] = fragment
        return pid

    def ensure(self, sample: Sample, owner: str | None, actor: Actor, *, anonymous_pow: bool = False) -> str:
        key = (sample.title, owner)
        if key in self.known:
            return self.known[key]
        pid = self.fresh(sample, actor, anonymous_pow=anonymous_pow)
        self.known[key] = pid
        return pid


def seed(core: Core, accounts: dict[str, Account], cat: Catalogue) -> dict[str, int]:
    counts = {
        "pastes": 0,
        "comments": 0,
        "reports": 0,
        "flags": 0,
        "pins": 0,
        "moderated": 0,
        "photo pastes": 0,
        "name styles": 0,
    }
    admin = accounts["qa_admin"]
    moderator = accounts["qa_moderator"]
    writers = [accounts[n] for n in ("ayla_dev", "deniz_ops", "mert_codes", "zoe_writes")]
    admin_actor = admin.actor("192.0.2.200")
    mod_actor = moderator.actor("192.0.2.201")
    pastes = Pastes(core, admin_actor)
    credentials = read_credentials()

    for sample in cat.pinned:
        pid = pastes.ensure(sample, admin.username, admin_actor)
        core.expect("pin paste", {204}, "POST", f"/mod/pastes/{pid}/pin", admin_actor)
        counts["pins"] += 1

    by_title: dict[str, str] = {}
    for i, sample in enumerate(cat.pastes):
        author = writers[i % len(writers)]
        if sample.protected:
            name = "DOXLAND_QA_E2E_" + re.sub(r"[^A-Z0-9]+", "_", sample.title.upper()).strip("_")
            recorded = credentials.get(name + "_ID")
            if recorded and recorded in pastes.known.values():
                by_title[sample.title] = recorded
                continue
            pid = pastes.fresh(sample, author.actor(documentation_ip(i)))
            lines = [f"{name}_ID={pid}", f"{name}_LINK=/p/{pid}#{pastes.fragments.get(pid, '')}"]
            if sample.password:
                lines.append(f"{name}_PASSPHRASE={sample.password}")
            append_credentials(lines)
            by_title[sample.title] = pid
            continue
        by_title[sample.title] = pastes.ensure(sample, author.username, author.actor(documentation_ip(i)))

    for i, sample in enumerate(cat.anonymous):
        anon = Actor("anon", "-", documentation_ip(100 + i))
        by_title[sample.title] = pastes.ensure(sample, None, anon, anonymous_pow=True)
    v6_sample = Sample("note from an ipv6 client", "text", "hello from 2001:db8::/32\n")
    by_title[v6_sample.title] = pastes.ensure(
        v6_sample, None, Actor("anon", "-", "2001:db8:5eed::42"), anonymous_pow=True
    )

    flagged: dict[str, str] = {}
    for i, entry in enumerate(cat.flagged):
        author = writers[(i + 1) % len(writers)]
        flagged[entry.sample.title] = pastes.ensure(
            entry.sample, author.username, author.actor(documentation_ip(50 + i))
        )

    comment_plan = [
        (
            "fizzbuzz in python",
            [
                "classic. the modulo order matters less than people think.",
                "could use a dict of divisors for the general case",
            ],
        ),
        (
            "tiny http server in go",
            ["remember ReadHeaderTimeout or slow clients will pin goroutines", "nice and small"],
        ),
        ("rust: parse key=value lines", ["split_once is the right call here"]),
        ("debounce helper", ["leading-edge variant would be handy too", "works, thanks"]),
        ("Türkçe not: alışveriş listesi", ["çay bitmesin :)"]),
        ("release notes draft", ["typo in the second bullet"]),
    ]
    rude_text = "this is useless, nobody asked. log off."
    rude_id = ""
    hidden_comments: set[str] = set()
    for j, (title, bodies) in enumerate(comment_plan):
        pid = by_title[title]
        listed = list_all(core, f"/pastes/{pid}/comments", admin_actor)
        existing = {str(c.get("body")): str(c["id"]) for c in listed}
        hidden_comments.update(str(c["id"]) for c in listed if c.get("status") == "hidden")
        wanted = [(text, writers[(j + k + 1) % len(writers)]) for k, text in enumerate(bodies)]
        if title == "debounce helper":
            wanted.append((rude_text, writers[3]))
        for text, author in wanted:
            if text in existing:
                cid = existing[text]
            else:
                data = core.expect(
                    "comment",
                    {201},
                    "POST",
                    f"/pastes/{pid}/comments",
                    author.actor(documentation_ip(150 + j)),
                    {"body": text},
                )
                cid = str(data["comment"]["id"])
                counts["comments"] += 1
            if text == rude_text:
                rude_id = cid

    spam_id = flagged["BEST DEALS CLICK NOW"]
    dump_id = flagged["newsletter export"]
    debounce_id = by_title["debounce helper"]
    route_id = by_title["laravel route with constraint"]
    reports: list[tuple[Actor, dict[str, Any]]] = [
        (
            writers[2].actor(documentation_ip(180)),
            {"paste_id": spam_id, "comment_id": None, "reason": "spam", "details": "same line repeated, link farm"},
        ),
        (
            writers[1].actor(documentation_ip(181)),
            {"paste_id": dump_id, "comment_id": None, "reason": "personal_data", "details": "list of e-mail addresses"},
        ),
        (
            writers[2].actor(documentation_ip(182)),
            {"paste_id": debounce_id, "comment_id": rude_id, "reason": "harassment", "details": ""},
        ),
        (
            writers[0].actor(documentation_ip(183)),
            {"paste_id": route_id, "comment_id": None, "reason": "other", "details": "looks fine, reported by mistake"},
        ),
    ]
    anon_reporter = Actor("anon", "-", documentation_ip(190))
    anon_body: dict[str, Any] = {
        "paste_id": flagged["deploy key (do not use)"],
        "comment_id": None,
        "reason": "malware",
        "details": "private key posted publicly",
    }
    reports.append((anon_reporter, anon_body))

    def report_index() -> dict[tuple[str, str | None, str], str]:
        index: dict[tuple[str, str | None, str], str] = {}
        for r in list_all(core, "/mod/reports", mod_actor):
            target_comment = r.get("comment_id")
            comment_key = target_comment if isinstance(target_comment, str) else None
            report_key = (str(r.get("paste_id")), comment_key, str(r.get("reason")))
            if report_key not in index or r.get("status") == "open":
                index[report_key] = str(r["id"])
        return index

    filed = report_index()
    for actor, body in reports:
        if (body["paste_id"], body["comment_id"], body["reason"]) in filed:
            continue
        if body["paste_id"] in pastes.hidden or body["comment_id"] in hidden_comments:
            continue
        solution = pow_for(core, "report", actor) if actor.header == "anon" else None
        report_body = {**body, "collection_id": None, "review_token": None, "pow": solution}
        status, data = core.call("POST", "/reports", actor, report_body)
        if status == 201:
            counts["reports"] += 1
        elif not (status == 409 and error_code(data) == "duplicate_report"):
            raise SeedError(f"report: core answered {status} {error_code(data) or ''}".rstrip())
    report_ids = report_index()

    flag_ids: dict[str, str] = {}
    for entry in cat.flagged:
        if entry.flag is None:
            continue
        pid = flagged[entry.sample.title]
        target = core.expect("scan target", {200}, "GET", f"/scanner/pastes/{pid}", SCANNER)
        flag_body = {**entry.flag, "paste_id": pid, "blob_hash": target["blob_hash"]}
        data = core.expect(f"flag {entry.sample.title!r}", {200, 201}, "POST", "/scanner/flags", SCANNER, flag_body)
        flag_ids[entry.sample.title] = str(data["flag"]["id"])
        if data.get("created") is True:
            counts["flags"] += 1

    actions: list[tuple[str, str, dict[str, Any]]] = [
        (
            "dismiss flag",
            f"/mod/flags/{flag_ids['aws credentials sample']}/resolve",
            {"status": "dismissed", "note": "AWS documentation example key"},
        ),
        (
            "dismiss report",
            f"/mod/reports/{report_ids[(route_id, None, 'other')]}/resolve",
            {"status": "dismissed", "note": "no violation"},
        ),
        (
            "resolve report",
            f"/mod/reports/{report_ids[(debounce_id, rude_id, 'harassment')]}/resolve",
            {"status": "resolved", "note": "comment hidden"},
        ),
        ("hide comment", f"/mod/comments/{rude_id}/hide", {"reason": "harassment"}),
        ("hide paste", f"/mod/pastes/{dump_id}/hide", {"reason": "personal data pending review"}),
    ]
    for step, path, body in actions:
        status, data = core.call("POST", path, mod_actor, body)
        if status == 200:
            counts["moderated"] += 1
        elif not (status == 409 and error_code(data) == "invalid_transition"):
            raise SeedError(f"{step}: core answered {status} {error_code(data) or ''}".rstrip())

    counts["pastes"] = pastes.created
    counts["photo pastes"] = seed_photos(core, accounts, pastes)
    counts["name styles"] = seed_styles(core, accounts)
    counts["friendships"] = seed_friends(core, accounts)
    return counts


UPLOAD_CHUNK = 1_048_576
UPLOAD_WAIT_SECONDS = 90
NOT_SERVED = frozenset({404, 405, 501})
PHOTO_OFF = frozenset({"photo_unavailable", "photo_busy", "media_suspended"})
STYLE_CHOICES = (("mert_codes", "amber", "glow"), ("zoe_writes", "dawn", "shimmer"))
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def png_chunk(kind: bytes, data: bytes) -> bytes:
    return len(data).to_bytes(4, "big") + kind + data + zlib.crc32(kind + data).to_bytes(4, "big")


def synthetic_png(width: int, height: int, seed: int) -> bytes:
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows += bytes(((x * 255) // width, (y * 255) // height, (x * 7 + y * 13 + seed * 31) & 0xFF))
    header = width.to_bytes(4, "big") + height.to_bytes(4, "big") + bytes((8, 2, 0, 0, 0))
    return (
        PNG_MAGIC
        + png_chunk(b"IHDR", header)
        + png_chunk(b"IDAT", zlib.compress(bytes(rows), 9))
        + png_chunk(b"IEND", b"")
    )


class Uploads:
    def __init__(self, core: Core, public_base: str) -> None:
        parsed = urllib.parse.urlsplit(public_base)
        if parsed.scheme != "http" or parsed.hostname not in {"127.0.0.1", "::1"}:
            raise SeedError("the core public URL must be a loopback http URL")
        self.core = core
        self.base = public_base.rstrip("/")

    def chunk(
        self, method: str, upload: str, token: str, total: int, start: int = 0, data: bytes | None = None
    ) -> dict[str, Any]:
        headers = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
        if data is not None:
            headers["Content-Type"] = "application/octet-stream"
            headers["Content-Range"] = f"bytes {start}-{start + len(data) - 1}/{total}"
        request = urllib.request.Request(f"{self.base}/up/{upload}", data=data, method=method, headers=headers)
        try:
            with self.core.opener.open(request, timeout=20) as response:
                payload = response.read()
        except urllib.error.HTTPError as exc:
            raise SeedError(f"{method} /up: core answered {exc.code}") from None
        except OSError as exc:
            raise SeedError(f"{method} /up: core unreachable ({type(exc).__name__})") from None
        parsed = json.loads(payload)
        if not isinstance(parsed, dict):
            raise SeedError(f"{method} /up: the answer is not an object")
        return parsed

    def public(self, actor: Actor, image: bytes) -> str | None:
        body = {"purpose": "paste_photo", "mode": "public", "declared_bytes": len(image), "orientation": 1}
        status, data = self.core.call("POST", "/uploads", actor, body)
        if status in NOT_SERVED or (status in {403, 503} and error_code(data) in PHOTO_OFF):
            sys.stderr.write(f"seed: public photo uploads are not available yet ({status} {error_code(data) or ''})\n")
            return None
        if status != 201:
            raise SeedError(f"stage a photo upload: core answered {status} {error_code(data) or ''}".rstrip())
        upload, token = str(data["id"]), str(data["token"])
        for start in range(0, len(image), UPLOAD_CHUNK):
            self.chunk("PUT", upload, token, len(image), start, image[start : start + UPLOAD_CHUNK])
        deadline = time.monotonic() + UPLOAD_WAIT_SECONDS
        while True:
            state = self.chunk("GET", upload, token, len(image))
            if state.get("state") == "complete":
                return upload
            if state.get("state") in {"failed", "expired"}:
                raise SeedError(f"the seeded photo failed in core ({state.get('failure')})")
            if time.monotonic() > deadline:
                raise SeedError("core did not prepare the seeded photo within 90 s")
            time.sleep(0.5)


def seed_styles(core: Core, accounts: dict[str, Account]) -> int:
    chosen = 0
    for username, colour, effect in STYLE_CHOICES:
        actor = accounts[username].actor(documentation_ip(260))
        status, data = core.call("PUT", "/account/style", actor, {"colour": colour, "effect": effect})
        if status == 200:
            chosen += 1
        elif status in NOT_SERVED or error_code(data) == "style_not_allowed":
            sys.stderr.write(f"seed: name style of {username} skipped ({status} {error_code(data) or ''})\n")
        else:
            raise SeedError(f"name style of {username}: core answered {status} {error_code(data) or ''}".rstrip())
    return chosen


PHOTO_PASTES: tuple[tuple[str, str, tuple[tuple[str, int, int], ...]], ...] = (
    (
        "ayla_dev",
        "QA photos: three synthetic gradients",
        (("gradient one", 320, 240), ("gradient two", 360, 240), ("", 400, 240)),
    ),
    ("deniz_ops", "QA photos: one synthetic tile", (("a synthetic tile", 320, 240),)),
    ("zoe_writes", "QA photos: two synthetic panels", (("a wide panel", 1200, 500), ("a tall panel", 500, 900))),
    (
        "mert_codes",
        "QA photos: five synthetic shapes",
        (
            ("a square", 600, 600),
            ("a landscape frame", 960, 540),
            ("a portrait frame", 540, 960),
            ("a panorama strip", 1600, 400),
            ("a tile below the thumb size", 200, 150),
        ),
    ),
    (
        "ayla_dev",
        "QA photos: eight synthetic gradients",
        tuple((f"gradient {i + 1}" if i % 3 else "", 360 + 80 * (i % 4), 300 + 90 * (i % 3)) for i in range(8)),
    ),
)


def photo_expiry(tier: dict[str, Any] | None) -> str:
    allowed = tier.get("expiries") if tier is not None else None
    if not isinstance(allowed, list) or "1y" in allowed:
        return "1y"
    default = tier.get("default_expiry") if tier is not None else None
    if not isinstance(default, str) or default not in EXPIRIES:
        raise SeedError("the writer's tier has no usable default expiry")
    return default


FRIENDS = (("ayla_dev", "zoe_writes"), ("ayla_dev", "mert_codes"), ("zoe_writes", "mert_codes"))
FRIEND_PENDING = ("deniz_ops", "ayla_dev")


def friend_names(core: Core, actor: Actor) -> set[str] | None:
    status, data = core.call("GET", "/friends", actor, query={"limit": "50"})
    if status == 404 and error_code(data) in {None, "not_found"}:
        return None
    if status != 200:
        raise SeedError(f"list friends: core answered {status} {error_code(data) or ''}".rstrip())
    names: set[str] = set()
    for item in data.get("items", []):
        user = item.get("user") if isinstance(item, dict) else None
        if isinstance(user, dict) and isinstance(user.get("username"), str):
            names.add(user["username"])
    return names


def friend_act(core: Core, actor: Actor, other: str, action: str) -> None:
    status, data = core.call("POST", f"/friends/{other}/{action}", actor, {})
    if status != 200 and error_code(data) not in {"friend_cannot_request", "not_found", "invalid_transition"}:
        raise SeedError(f"friend {action}: core answered {status} {error_code(data) or ''}".rstrip())


def seed_friends(core: Core, accounts: dict[str, Account]) -> int:
    made = 0
    for i, (a, b) in enumerate(FRIENDS):
        first, second = accounts[a].actor(documentation_ip(200 + i)), accounts[b].actor(documentation_ip(210 + i))
        known = friend_names(core, first)
        if known is None:
            sys.stderr.write("seed: core does not serve friends yet; friendships skipped\n")
            return 0
        if b in known:
            continue
        friend_act(core, first, b, "request")
        friend_act(core, second, a, "accept")
        if b not in (friend_names(core, first) or set()):
            raise SeedError(f"friendship {a} and {b} did not form")
        made += 1
    asker, target = FRIEND_PENDING
    friend_act(core, accounts[asker].actor(documentation_ip(220)), target, "request")
    return made


def seed_photos(core: Core, accounts: dict[str, Account], pastes: Pastes) -> int:
    uploads = Uploads(core, os.environ.get("DOXLAND_SEED_CORE_PUBLIC_URL", "http://127.0.0.1:21090"))
    created = 0
    for n, (username, title, photos) in enumerate(PHOTO_PASTES):
        if (title, username) in pastes.known:
            continue
        actor = accounts[username].actor(documentation_ip(270 + n))
        attachments: list[dict[str, Any]] = []
        for position, (alt, width, height) in enumerate(photos):
            upload = uploads.public(actor, synthetic_png(width, height, n * 10 + position))
            if upload is None:
                return created
            attachments.append({"position": position, "upload": upload, "alt": alt})
        tier = pastes.tiers.of(actor)
        body: dict[str, Any] = {
            "title": title,
            "content": "Synthetic images generated by the QA seed. Nothing here shows a person.",
            "syntax": "text",
            "display": "auto",
            "expiry": photo_expiry(tier),
            "visibility": "public",
            "burn_after_read": False,
            "password": None,
            "encrypted": False,
            "comments_enabled": True,
            "max_views": None,
            "fork_of": None,
            "e2e": None,
            "pow": None,
            "idempotency_key": None,
            "attachments": attachments,
        }
        needs_pow = tier is not None and tier.get("pow") == "required"
        data = post_paste(core, actor, body, f"create photo paste {title!r}", needs_pow)
        pastes.known[(title, username)] = str(data["paste"]["id"])
        created += 1
    return created


RANK_GRANTS = (("mert_codes", "rich"), ("zoe_writes", "elite"))
RANK_WAIT_SECONDS = 45


def seed_ranks(pay: Core, core: Core, accounts: dict[str, Account]) -> int:
    admin = accounts["qa_admin"]
    admin_actor = Actor(f"user:{admin.id}:admin", admin.username, "-")
    granted = 0
    for username, rank in RANK_GRANTS:
        user = accounts[username]
        body = {"rank": rank, "reason": f"QA seed: {username} shows the {rank} rank"}
        status, data = pay.call("POST", f"/admin/accounts/{user.id}/rank", admin_actor, body)
        if status == 200:
            granted += 1
        elif not (status == 409 and error_code(data) == "no_change"):
            raise SeedError(f"grant {rank} to {username}: pay answered {status} {error_code(data) or ''}".rstrip())
    deadline = time.monotonic() + RANK_WAIT_SECONDS
    for username, rank in RANK_GRANTS:
        actor = accounts[username].actor(documentation_ip(250))
        while True:
            status, data = core.call("GET", "/account/limits", actor)
            if status == 200 and data.get("rank") == rank:
                break
            if status in {403, 404}:
                sys.stderr.write(
                    f"seed: core has no rank replica yet ({status}); pay pushes {username}'s rank when it has\n"
                )
                break
            if time.monotonic() > deadline:
                raise SeedError(f"core has not received the {rank} rank of {username} from pay's outbox")
            time.sleep(0.5)
    return granted


def main() -> int:
    try:
        core = Core(
            os.environ.get("DOXLAND_SEED_CORE_URL", "http://127.0.0.1:21091"),
            key_from_env("DOXLAND_SEED_WEB"),
            key_from_env("DOXLAND_SEED_SCANNER"),
        )
        accounts = load_accounts()
        catalogue = load_catalogue()
        ranks = 0
        pay_url = os.environ.get("DOXLAND_SEED_PAY_URL", "")
        if pay_url:
            pay_key = key_from_env("DOXLAND_SEED_PAY")
            ranks = seed_ranks(Core(pay_url, pay_key, pay_key, "DOXLAND-PAY-HMAC-SHA256"), core, accounts)
        counts = seed(core, accounts, catalogue) | {"ranks": ranks}
    except SeedError as exc:
        sys.stderr.write(f"seed: {exc}\n")
        return 1
    sys.stdout.write("seed: " + ", ".join(f"{v} {k}" for k, v in counts.items()) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
