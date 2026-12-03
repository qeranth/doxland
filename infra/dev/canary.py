import base64
import hashlib
import hmac
import http.client
import ipaddress
import json
import mmap
import os
import secrets
import string
import sys
import time
import zlib
from collections.abc import Callable, Iterator
from compression import zstd
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

EDGE = 21080
CORE_PUBLIC = 21090
CORE_INTERNAL = 21091
PAY_INTERNAL = 21100
UPLOAD_CHUNK = 1_048_576
UPLOAD_WAIT_SECONDS = 60
PREFIX = "dxcanary"
RANDOM_CHARS = 16
NOISE = string.ascii_letters + string.digits + string.punctuation
SETTLE_SECONDS = 30
INPUT_CAP = 16 * 1024 * 1024
OUTPUT_CAP = 64 * 1024 * 1024
OVERLAP = 256
MAX_LINES = 200
ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
GZIP_MAGIC = b"\x1f\x8b\x08"
UNRESERVED = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
SWEPT = (("pg", "database files and WAL"), ("blobs", "blob"), ("valkey", "valkey"), ("logs", "log"), ("run", "run"))


class CanaryError(Exception):
    pass


@dataclass(frozen=True)
class Who:
    actor: str
    name: str
    ip: str


@dataclass
class Plan:
    canaries: list[dict[str, str]] = field(default_factory=list)
    addresses: list[dict[str, str]] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)

    def text(self, where: str) -> str:
        value = PREFIX + "".join(secrets.choice(string.ascii_lowercase + string.digits) for _ in range(RANDOM_CHARS))
        self.canaries.append({"canary": value, "field": where})
        return value

    def address(self, where: str) -> str:
        value = str(ipaddress.IPv6Address((0x20010DB8 << 96) | secrets.randbits(96)))
        self.addresses.append({"address": value, "field": where})
        return value


def noise(n: int) -> str:
    return "".join(secrets.choice(NOISE) for _ in range(n))


def wrapped(value: str, n: int = 400) -> str:
    return f"{noise(n)} {value} {noise(n)}"


def encode(value: str) -> str:
    return "".join(chr(b) if b in UNRESERVED else f"%{b:02X}" for b in value.encode())


def png_chunk(kind: bytes, data: bytes) -> bytes:
    return len(data).to_bytes(4, "big") + kind + data + zlib.crc32(kind + data).to_bytes(4, "big")


def synthetic_png(text: str) -> bytes:
    width, height = 96, 64
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows += bytes(((x * 255) // width, (y * 255) // height, (x * 5 + y * 3) & 0xFF))
    header = width.to_bytes(4, "big") + height.to_bytes(4, "big") + bytes((8, 2, 0, 0, 0))
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", header)
        + png_chunk(b"tEXt", b"Comment\x00" + text.encode())
        + png_chunk(b"IDAT", zlib.compress(bytes(rows), 9))
        + png_chunk(b"IEND", b"")
    )


class Client:
    def __init__(self, key_id: str, key: bytes, pay: tuple[str, bytes] | None = None) -> None:
        self.key_id = key_id
        self.key = key
        self.pay_key = pay

    def pay(self, method: str, path: str, who: Who, body: dict[str, Any] | None = None) -> tuple[int, dict[str, Any]]:
        if self.pay_key is None:
            raise CanaryError("no pay key")
        return self.signed(PAY_INTERNAL, "DOXLAND-PAY-HMAC-SHA256", self.pay_key, method, path, who, body, None)

    def core(
        self, method: str, path: str, who: Who, body: dict[str, Any] | None = None, query: dict[str, str] | None = None
    ) -> tuple[int, dict[str, Any]]:
        return self.signed(
            CORE_INTERNAL, "DOXLAND-HMAC-SHA256", (self.key_id, self.key), method, path, who, body, query
        )

    def signed(
        self,
        port: int,
        prefix: str,
        key: tuple[str, bytes],
        method: str,
        path: str,
        who: Who,
        body: dict[str, Any] | None,
        query: dict[str, str] | None,
    ) -> tuple[int, dict[str, Any]]:
        full = "/internal/v1" + path
        raw = json.dumps(body, separators=(",", ":")).encode() if body is not None else b""
        stamp = str(int(time.time()))
        nonce = base64.urlsafe_b64encode(secrets.token_bytes(16)).rstrip(b"=").decode()
        cq = "&".join(f"{encode(k)}={encode(v)}" for k, v in sorted((query or {}).items()))
        canonical = "\n".join(
            [
                prefix,
                method,
                full,
                cq,
                stamp,
                nonce,
                key[0],
                who.actor,
                who.name,
                who.ip,
                hashlib.sha256(raw).hexdigest(),
            ]
        )
        headers = {
            "X-Doxland-Key-Id": key[0],
            "X-Doxland-Timestamp": stamp,
            "X-Doxland-Nonce": nonce,
            "X-Doxland-Actor": who.actor,
            "X-Doxland-Actor-Name": who.name,
            "X-Doxland-Client-Ip": who.ip,
            "X-Doxland-Signature": hmac.new(key[1], canonical.encode(), hashlib.sha256).hexdigest(),
            "Accept": "application/json",
        }
        if body is not None:
            headers["Content-Type"] = "application/json"
        return call(port, method, full + ("?" + cq if cq else ""), headers, raw if body is not None else None)


def call(
    port: int, method: str, path: str, headers: dict[str, str], body: bytes | None = None
) -> tuple[int, dict[str, Any]]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        conn.request(method, path, body=body, headers=headers)
        response = conn.getresponse()
        payload = response.read()
        status = response.status
    except OSError as exc:
        raise CanaryError(f"127.0.0.1:{port} unreachable ({type(exc).__name__})") from None
    finally:
        conn.close()
    try:
        data = json.loads(payload) if payload else {}
    except ValueError:
        data = {}
    return status, data if isinstance(data, dict) else {}


def solve(challenge: str, bits: int) -> str:
    counter = 0
    while True:
        digest = hashlib.sha256(f"{challenge}:{counter}".encode()).digest()
        if len(digest) * 8 - int.from_bytes(digest, "big").bit_length() >= bits:
            return str(counter)
        counter += 1


def member(data: dict[str, Any], *path: str) -> str:
    value: Any = data
    for name in path:
        value = value.get(name) if isinstance(value, dict) else None
    if not isinstance(value, str):
        raise CanaryError(f"core answered without {'.'.join(path)}")
    return value


class Planter:
    def __init__(self, client: Client, ids: dict[str, str], plan: Plan) -> None:
        self.client = client
        self.plan = plan
        self.ayla = Who(f"user:{ids['ayla_dev']}:user", "ayla_dev", plan.address("client address of a paste author"))
        self.zoe = Who(f"user:{ids['zoe_writes']}:user", "zoe_writes", plan.address("client address of a commenter"))
        self.mod = Who(f"user:{ids['qa_moderator']}:moderator", "qa_moderator", "192.0.2.201")
        self.ids = ids

    def attempt(self, what: str, step: Callable[[], bool]) -> None:
        planted, addressed = len(self.plan.canaries), len(self.plan.addresses)
        try:
            done = step()
        except CanaryError:
            done = False
        if not done:
            del self.plan.canaries[planted:], self.plan.addresses[addressed:]
            self.plan.skipped.append(what)

    def pow_for(self, who: Who) -> dict[str, str] | None:
        status, limits = self.client.core("GET", "/account/limits", who)
        tier = limits.get("tier") if status == 200 else None
        if not isinstance(tier, dict) or tier.get("pow") != "required":
            return None
        status, data = self.client.core("POST", "/pow/challenge", who, {"scope": "paste"})
        if status != 200:
            raise CanaryError(f"pow challenge: core answered {status}")
        challenge = member(data, "challenge")
        return {"challenge": challenge, "nonce": solve(challenge, int(data.get("bits", 0)))}

    def paste(self) -> str:
        body = {
            "title": f"{self.plan.text('paste title')} {noise(30)}",
            "content": wrapped(self.plan.text("paste content")),
            "syntax": "text",
            "display": "auto",
            "expiry": "10m",
            "visibility": "public",
            "burn_after_read": False,
            "password": None,
            "encrypted": False,
            "comments_enabled": True,
            "max_views": None,
            "fork_of": None,
            "e2e": None,
            "pow": self.pow_for(self.ayla),
            "idempotency_key": None,
        }
        status, data = self.client.core("POST", "/pastes", self.ayla, body)
        if status != 201:
            raise CanaryError(f"the canary paste was refused ({status})")
        return member(data, "paste", "id")

    def run(self) -> None:
        paste_id = self.paste()
        comment: dict[str, str] = {}

        def cached_pages_step() -> bool:
            return all(call(EDGE, "GET", page, {})[0] == 200 for page in ("/feed/recent.atom", "/archive", "/browse"))

        def comment_step() -> bool:
            body = {"body": wrapped(self.plan.text("comment body") + " @ayla_dev", 200)}
            status, data = self.client.core("POST", f"/pastes/{paste_id}/comments", self.zoe, body)
            if status == 201:
                comment["id"] = member(data, "comment", "id")
            return status == 201

        def reply_step() -> bool:
            if "id" not in comment:
                return False
            body = {"body": wrapped(self.plan.text("reply body"), 200), "parent_id": comment["id"]}
            return self.client.core("POST", f"/pastes/{paste_id}/comments", self.ayla, body)[0] == 201

        def report_step() -> bool:
            body = {
                "paste_id": paste_id,
                "comment_id": None,
                "reason": "other",
                "details": wrapped(self.plan.text("report details"), 100),
                "collection_id": None,
                "review_token": None,
                "pow": None,
            }
            return self.client.core("POST", "/reports", self.zoe, body)[0] == 201

        def collection_step() -> bool:
            body = {
                "title": f"{self.plan.text('collection title')} {noise(20)}",
                "description": wrapped(self.plan.text("collection description"), 200),
                "visibility": "private",
            }
            return self.client.core("POST", "/collections", self.ayla, body)[0] == 201

        def note_step() -> bool:
            body = {
                "target_type": "paste",
                "target_id": paste_id,
                "body": wrapped(self.plan.text("moderator note"), 200),
            }
            return self.client.core("POST", "/mod/notes", self.mod, body)[0] == 201

        def hide_step() -> bool:
            hidden = self.client.core(
                "POST", f"/mod/pastes/{paste_id}/hide", self.mod, {"reason": self.plan.text("moderation reason")}
            )[0]
            restored = self.client.core(
                "POST", f"/mod/pastes/{paste_id}/restore", self.mod, {"reason": self.plan.text("restore reason")}
            )[0]
            return hidden == 200 and restored == 200

        def api_key_step() -> bool:
            body = {"name": self.plan.text("API key name")}
            status, data = self.client.core("POST", "/account/api-keys", self.zoe, body)
            if status != 201:
                return False
            key_id = member(data, "api_key", "id")
            return self.client.core("POST", f"/account/api-keys/{key_id}/revoke", self.zoe)[0] == 204

        def bio_step() -> bool:
            for name in ("zoe_writes", "ayla_dev", "mert_codes", "deniz_ops"):
                who = Who(f"user:{self.ids[name]}:user", name, "192.0.2.202")
                body = {"content": wrapped(self.plan.text(f"bio of {name}"), 100)}
                if self.client.core("PUT", "/account/bio", who, body)[0] == 200:
                    return True
                self.plan.canaries.pop()
            return False

        def banner_step() -> bool:
            body = {"content": self.plan.text("profile banner")}
            return self.client.core("POST", f"/users/{self.ids['zoe_writes']}/banner", self.zoe, body)[0] == 200

        def search_step() -> bool:
            anon = Who("anon", "-", self.plan.address("client address of a search"))
            status = self.client.core("GET", "/search", anon, query={"q": self.plan.text("search query")})[0]
            page = call(EDGE, "GET", "/search?q=" + encode(self.plan.text("search query via the site")), {})[0]
            return status == 200 and page in {200, 301, 302}

        def agent_step() -> bool:
            agent = {"User-Agent": f"Mozilla/5.0 {self.plan.text('user agent')}"}
            return call(EDGE, "GET", f"/p/{paste_id}", agent)[0] == 200

        def anonymous_step() -> bool:
            agent = {"User-Agent": f"curl/8 {self.plan.text('user agent of an anonymous author')}"}
            status, ch = call(EDGE, "GET", "/api/v1/pow/challenge?scope=paste", agent)
            if status != 200:
                return False
            challenge = member(ch, "challenge")
            body = {
                "title": "",
                "content": wrapped(self.plan.text("anonymous paste content")),
                "syntax": "text",
                "expiry": "10m",
                "visibility": "public",
                "burn_after_read": False,
                "encrypted": False,
                "comments_enabled": False,
                "pow": {"challenge": challenge, "nonce": solve(challenge, int(ch.get("bits", 0)))},
            }
            headers = {**agent, "Content-Type": "application/json"}
            return call(EDGE, "POST", "/api/v1/pastes", headers, json.dumps(body).encode())[0] == 201

        def photo_step() -> bool:
            image = synthetic_png(self.plan.text("image metadata of a public photo"))
            body = {"purpose": "paste_photo", "mode": "public", "declared_bytes": len(image), "orientation": 1}
            status, data = self.client.core("POST", "/uploads", self.ayla, body)
            if status != 201:
                return False
            upload, token = member(data, "id"), member(data, "token")
            auth = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
            for start in range(0, len(image), UPLOAD_CHUNK):
                part = image[start : start + UPLOAD_CHUNK]
                headers = auth | {
                    "Content-Type": "application/octet-stream",
                    "Content-Range": f"bytes {start}-{start + len(part) - 1}/{len(image)}",
                }
                if call(CORE_PUBLIC, "PUT", f"/up/{upload}", headers, part)[0] != 200:
                    return False
            deadline = time.monotonic() + UPLOAD_WAIT_SECONDS
            while (state := call(CORE_PUBLIC, "GET", f"/up/{upload}", auth)[1].get("state")) != "complete":
                if state in {"failed", "expired"} or time.monotonic() > deadline:
                    return False
                time.sleep(0.5)
            paste = {
                "title": f"{self.plan.text('title of a photo paste')} {noise(20)}",
                "content": wrapped(self.plan.text("content of a photo paste"), 200),
                "syntax": "text",
                "display": "auto",
                "expiry": "10m",
                "visibility": "public",
                "burn_after_read": False,
                "password": None,
                "encrypted": False,
                "comments_enabled": False,
                "max_views": None,
                "fork_of": None,
                "e2e": None,
                "pow": self.pow_for(self.ayla),
                "idempotency_key": None,
                "attachments": [{"position": 0, "upload": upload, "alt": self.plan.text("public photo description")}],
            }
            return self.client.core("POST", "/pastes", self.ayla, paste)[0] == 201

        def pay_reason_step() -> bool:
            admin = Who(f"user:{self.ids['qa_admin']}:admin", "qa_admin", "-")
            target = self.ids["deniz_ops"]
            frozen = self.client.pay(
                "POST", f"/accounts/{target}/freeze", admin, {"reason": self.plan.text("freeze reason")}
            )
            thawed = self.client.pay(
                "POST", f"/accounts/{target}/unfreeze", admin, {"reason": self.plan.text("unfreeze reason")}
            )
            return frozen[0] == 200 and thawed[0] == 200

        for what, step in (
            ("feed and list pages in the caches", cached_pages_step),
            ("comment", comment_step),
            ("reply", reply_step),
            ("report", report_step),
            ("collection", collection_step),
            ("moderator note", note_step),
            ("moderation reasons", hide_step),
            ("API key name", api_key_step),
            ("bio", bio_step),
            ("banner", banner_step),
            ("search queries", search_step),
            ("user agent", agent_step),
            ("anonymous paste with a user agent", anonymous_step),
            ("public photo: image metadata and description", photo_step),
            ("payment reasons sealed by pay", pay_reason_step),
        ):
            self.attempt(what, step)


def plant(state: Path) -> int:
    key_id, key = os.environ.get("DOXLAND_CANARY_CORE_KEY_ID", ""), os.environ.get("DOXLAND_CANARY_CORE_KEY", "")
    accounts = os.environ.get("DOXLAND_CANARY_ACCOUNTS", "")
    if not key_id or len(key) != 64 or not accounts:
        raise CanaryError("run through infra/dev/stack.sh seal-canary")
    raw = json.loads(Path(accounts).read_text(encoding="utf-8"))
    ids = {str(a["username"]): str(a["id"]) for a in raw["accounts"]}
    pay_id, pay_key = os.environ.get("DOXLAND_CANARY_PAY_KEY_ID", ""), os.environ.get("DOXLAND_CANARY_PAY_KEY", "")
    pay = (pay_id, bytes.fromhex(pay_key)) if pay_id and len(pay_key) == 64 else None
    plan = Plan()
    Planter(Client(key_id, bytes.fromhex(key), pay), ids, plan).run()
    fd = os.open(state, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as fh:
        json.dump({"canaries": plan.canaries, "addresses": plan.addresses}, fh)
    sys.stdout.write(f"seal-canary: planted {len(plan.canaries)} canaries and {len(plan.addresses)} client addresses\n")
    for what in plan.skipped:
        sys.stdout.write(f"skip  {what}: core refused or does not serve the route\n")
    time.sleep(SETTLE_SECONDS)
    return 0


def b64_stable(raw: bytes, k: int, alphabet: Callable[[bytes], bytes]) -> bytes:
    encoded = alphabet(b"\0" * k + raw)
    return encoded[(0, 2, 3)[k] : 4 * ((k + len(raw)) // 3)]


def encodings(text: str) -> list[tuple[str, bytes]]:
    raw = text.encode()
    out = [
        ("UTF-8", raw),
        ("UTF-16LE", text.encode("utf-16-le")),
        ("UTF-16BE", text.encode("utf-16-be")),
        ("hex", raw.hex().encode()),
        ("HEX", raw.hex().upper().encode()),
    ]
    for k in range(3):
        out.append((f"base64/{k}", b64_stable(raw, k, base64.b64encode)))
        out.append((f"base64url/{k}", b64_stable(raw, k, base64.urlsafe_b64encode)))
    return out


@dataclass
class Hit:
    path: str
    where: str
    encoding: str
    field: str
    framed: bool


class Sweeper:
    def __init__(self, canaries: list[dict[str, str]], addresses: list[dict[str, str]]) -> None:
        self.prefixes = encodings(PREFIX)
        self.full: list[dict[bytes, str]] = [{} for _ in self.prefixes]
        for item in canaries:
            for i, (_, pattern) in enumerate(encodings(item["canary"])):
                self.full[i][pattern] = item["field"]
        self.exact: list[tuple[str, bytes, str]] = []
        for item in addresses:
            packed = ipaddress.IPv6Address(item["address"]).packed
            for name, pattern in encodings(item["address"])[:3]:
                self.exact.append((f"address {name}", pattern, item["field"]))
            self.exact.append(("address packed", packed, item["field"]))
            self.exact.append(("address hex", packed.hex().encode(), item["field"]))
        self.hits: list[Hit] = []
        self.unsealed: list[str] = []
        self.files = 0
        self.bytes = 0

    def search(self, data: bytes | mmap.mmap, path: str, where: str, framed: bool) -> None:
        for i, (name, prefix) in enumerate(self.prefixes):
            width = len(next(iter(self.full[i]), b""))
            pos = data.find(prefix)
            while pos >= 0:
                found = self.full[i].get(bytes(data[pos : pos + width]))
                if found is not None:
                    self.hits.append(Hit(path, where, name, found, framed))
                pos = data.find(prefix, pos + 1)
        for name, pattern, found in self.exact:
            if data.find(pattern) >= 0:
                self.hits.append(Hit(path, where, name, found, framed))

    def frames(self, data: mmap.mmap, path: str, where: str) -> None:
        for magic in (ZSTD_MAGIC, GZIP_MAGIC):
            pos = data.find(magic)
            while pos >= 0:
                chunk = data[pos : pos + INPUT_CAP]
                try:
                    if magic == ZSTD_MAGIC:
                        plain = zstd.ZstdDecompressor().decompress(chunk, max_length=OUTPUT_CAP)
                    else:
                        plain = zlib.decompressobj(31).decompress(chunk, OUTPUT_CAP)
                except zstd.ZstdError, zlib.error:
                    plain = b""
                if plain:
                    self.search(plain, path, where, True)
                pos = data.find(magic, pos + 1)

    def sweep_file(self, path: Path, label: str, where: str) -> None:
        try:
            with path.open("rb") as fh:
                size = os.fstat(fh.fileno()).st_size
                if size == 0:
                    return
                with mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ) as data:
                    self.files += 1
                    self.bytes += size
                    if where == "blob" and data[:4] == ZSTD_MAGIC:
                        self.unsealed.append(label)
                    self.search(data, label, where, False)
                    self.frames(data, label, where)
        except OSError, ValueError:
            return

    def sweep_tree(self, root: Path, base: Path, where: str) -> None:
        for path in walk(root):
            self.sweep_file(path, str(path.relative_to(base)), where)


def walk(root: Path) -> Iterator[Path]:
    if not root.is_dir():
        return
    for directory, _, names in os.walk(root, followlinks=False):
        for name in sorted(names):
            path = Path(directory) / name
            if path.is_file() and not path.is_symlink():
                yield path


def sweep(state: Path, qa: Path, plain: Path) -> int:
    raw = json.loads(state.read_text(encoding="utf-8"))
    canaries, addresses = list(raw["canaries"]), list(raw["addresses"])
    if not canaries:
        raise CanaryError("no canary was planted")
    sweeper = Sweeper(canaries, addresses)
    for name, where in SWEPT:
        sweeper.sweep_tree(qa / name, qa, where)
    sweeper.sweep_tree(plain, plain.parent, "decrypted backup")
    seen: set[tuple[str, str, str, bool]] = set()
    lines = 0
    for hit in sweeper.hits:
        key = (hit.path, hit.encoding, hit.field, hit.framed)
        if key in seen:
            continue
        seen.add(key)
        if lines < MAX_LINES:
            frame = " inside a compressed frame" if hit.framed else ""
            sys.stdout.write(f"FAIL  {hit.path} ({hit.where}): {hit.encoding}{frame}, planted as {hit.field}\n")
            lines += 1
    for label in sweeper.unsealed:
        if lines < MAX_LINES:
            sys.stdout.write(f"FAIL  {label} (blob): an unsealed zstd frame\n")
            lines += 1
    mib = sweeper.bytes // (1024 * 1024)
    sys.stdout.write(
        f"seal-canary: {len(canaries)} canaries and {len(addresses)} addresses, {sweeper.files} files "
        f"({mib} MiB) searched in UTF-8, UTF-16, base64 and hex, compressed frames included: "
        f"{len(seen)} findings, {len(sweeper.unsealed)} unsealed blobs\n"
    )
    return 1 if seen or sweeper.unsealed else 0


def main(argv: list[str]) -> int:
    try:
        if len(argv) == 2 and argv[0] == "plant":
            return plant(Path(argv[1]))
        if len(argv) == 4 and argv[0] == "sweep":
            return sweep(Path(argv[1]), Path(argv[2]), Path(argv[3]))
        sys.stderr.write("usage: canary.py plant STATE | sweep STATE QA_DIR DECRYPTED_BACKUP_DIR\n")
    except CanaryError as exc:
        sys.stderr.write(f"seal-canary: {exc}\n")
        return 1
    except (OSError, ValueError, KeyError) as exc:
        sys.stderr.write(f"seal-canary: unexpected input ({type(exc).__name__})\n")
        return 1
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
