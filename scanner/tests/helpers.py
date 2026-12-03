import datetime
import hashlib
import hmac
import json
import re
import time
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path

import httpx

from doxland_scanner.config import CoreEndpoint, Secret
from doxland_scanner.core import CoreClient
from doxland_scanner.detectors import identity
from doxland_scanner.signing import SignedRequest, Signer, canonical_query

REPO = Path(__file__).resolve().parents[2]
VECTORS = json.loads((REPO / "docs" / "vectors" / "hmac.json").read_text(encoding="utf-8"))
SCANNER_VECTOR = next(v for v in VECTORS["requests"] if v["key_id"] == "scanner-1")
TEST_KEY = Secret(bytes(range(0x80, 0xA0)))
ENDPOINT = CoreEndpoint(host="127.0.0.1", port=21091)
BLOB = "ab" * 32
TAG_KEY = b"core.ids test key for scanner tests"
VERDICT_KEYS = frozenset(
    {
        "paste_id",
        "revision",
        "blob_hash",
        "title_tag",
        "ruleset",
        "outcome",
        "findings",
        "families",
    }
)
VERDICT_FAMILIES = ("secret", "link", "spam", "pii", "title")
TODAY = datetime.date(2026, 10, 31)

_HEADER_PATTERNS = {
    "x-doxland-key-id": re.compile(r"(web|scanner)-[0-9]{1,4}"),
    "x-doxland-timestamp": re.compile(r"[1-9][0-9]{9}"),
    "x-doxland-nonce": re.compile(r"[A-Za-z0-9_-]{22}"),
    "x-doxland-actor": re.compile(
        r"anon|user:[0-9a-f-]{36}:(user|moderator|admin)|service:scanner"
    ),
    "x-doxland-actor-name": re.compile(r"-|[a-z0-9_]{3,24}"),
    "x-doxland-client-ip": re.compile(r"-|[0-9a-f.:]{2,45}"),
    "x-doxland-signature": re.compile(r"[0-9a-f]{64}"),
}


def joined(*parts: str) -> str:
    return "".join(parts)


def verify(
    request: httpx.Request, key: Secret[bytes], seen: set[str], skew: int = 60
) -> str | None:
    headers = {name: request.headers.get(name) for name in _HEADER_PATTERNS}
    for name, pattern in _HEADER_PATTERNS.items():
        value = headers[name]
        if value is None or pattern.fullmatch(value) is None:
            return f"header:{name}"
    if headers["x-doxland-key-id"] != "scanner-1":
        return "key_id"
    if abs(int(time.time()) - int(str(headers["x-doxland-timestamp"]))) > skew:
        return "skew"
    body = request.content
    signed = SignedRequest(
        method=request.method,
        path=request.url.raw_path.decode("ascii").partition("?")[0],
        canonical_query=canonical_query(request.url.query.decode("ascii")),
        timestamp=str(headers["x-doxland-timestamp"]),
        nonce=str(headers["x-doxland-nonce"]),
        key_id=str(headers["x-doxland-key-id"]),
        actor=str(headers["x-doxland-actor"]),
        actor_name=str(headers["x-doxland-actor-name"]),
        client_ip=str(headers["x-doxland-client-ip"]),
        body_sha256=hashlib.sha256(body).hexdigest(),
    )
    expected = hmac.new(key.reveal(), signed.canonical().encode(), hashlib.sha256).digest()
    if not hmac.compare_digest(expected, bytes.fromhex(str(headers["x-doxland-signature"]))):
        return "signature"
    if signed.actor != "service:scanner" or signed.actor_name != "-" or signed.client_ip != "-":
        return "actor"
    if signed.nonce in seen:
        return "replay"
    seen.add(signed.nonce)
    return None


@dataclass
class StoredPaste:
    content: str
    blob_hash: str = BLOB
    status: str = "active"
    visibility: str = "public"
    encrypted: bool = False
    exact: bool = False
    normalized: bool = False
    revision: int = 1
    history: dict[int, tuple[str, str] | None] = field(default_factory=dict)
    kind: object = None
    title: str = ""
    titles: dict[int, str] = field(default_factory=dict)

    def live_blobs(self) -> set[str]:
        return {self.blob_hash} | {entry[1] for entry in self.history.values() if entry}

    def revision_state(self, revision: int) -> tuple[str, str] | None:
        if revision == self.revision:
            return self.blob_hash, title_tag(self.title)
        entry = self.history.get(revision)
        if entry is None:
            return None
        return entry[1], title_tag(self.titles.get(revision, ""))


def title_tag(title: str) -> str:
    return hmac.new(TAG_KEY, b"title\x00" + title.encode("utf-8"), hashlib.sha256).hexdigest()


def content_tag(content: str) -> str:
    unified = content.replace("\r\n", "\n").replace("\r", "\n")
    lines = [line.rstrip(" \t") for line in unicodedata.normalize("NFC", unified).split("\n")]
    kept = [i for i, line in enumerate(lines) if line]
    text = "\n".join(lines[kept[0] : kept[-1] + 1]) if kept else ""
    return hmac.new(TAG_KEY, b"content\x00" + text.encode("utf-8"), hashlib.sha256).hexdigest()


EMPTY_TITLE = title_tag("")


def verdict_problem(body: dict[str, object]) -> str | None:
    families = body.get("families")
    findings = body.get("findings")
    if set(body) != VERDICT_KEYS or not isinstance(families, list) or not isinstance(findings, int):
        return "shape"
    if families != [family for family in VERDICT_FAMILIES if family in families]:
        return "families"
    complete = len(families) == len(VERDICT_FAMILIES)
    outcome = body.get("outcome")
    if not (
        (outcome == "clean" and findings == 0 and complete)
        or (outcome == "flagged" and 0 < findings <= 1000)
        or (outcome == "incomplete" and findings == 0 and not complete)
    ):
        return "outcome"
    return None


@dataclass
class StoredPhoto:
    image: bytes
    content_type: str = "image/jpeg"
    state: str = "pending"
    reference: str | None = None


@dataclass
class StoredCrew:
    name: str
    description: str = ""
    version: int = 1
    deleted: bool = False


PHOTO_PATH = re.compile(r"/internal/v1/scanner/photos/([0-9A-Za-z]{12})/([0-9]{1,2})(/verdict)?")
CREW_PATH = re.compile(r"/internal/v1/scanner/crews/([0-9a-f-]{36})(/verdict)?")
CREW_VERDICT_KEYS = frozenset({"version", "ruleset", "outcome", "findings"})


@dataclass
class FakeCore:
    key: Secret[bytes] = TEST_KEY
    pastes: dict[str, StoredPaste] = field(default_factory=dict)
    flags: dict[tuple[str, str, str], dict[str, object]] = field(default_factory=dict)
    created: list[dict[str, object]] = field(default_factory=list)
    requests: list[httpx.Request] = field(default_factory=list)
    failures: list[str] = field(default_factory=list)
    nonces: set[str] = field(default_factory=set)
    stale: set[str] = field(default_factory=set)
    unavailable: bool = False
    verdicts: list[dict[str, object]] = field(default_factory=list)
    verdict_status: int | None = None
    refused: set[str] = field(default_factory=set)
    photos: dict[tuple[str, int], StoredPhoto] = field(default_factory=dict)
    photo_verdicts: list[dict[str, object]] = field(default_factory=list)
    crews: dict[str, StoredCrew] = field(default_factory=dict)
    crew_verdicts: list[dict[str, object]] = field(default_factory=list)

    def _json(self, status: int, body: dict[str, object]) -> httpx.Response:
        return httpx.Response(status, json=body)

    def _error(self, status: int, code: str) -> httpx.Response:
        return self._json(status, {"error": {"code": code, "message": "Request failed."}})

    def handler(self, request: httpx.Request) -> httpx.Response:
        self.requests.append(request)
        failure = verify(request, self.key, self.nonces)
        if failure is not None:
            self.failures.append(failure)
            return self._error(401, "unauthorized")
        if self.unavailable:
            return self._error(503, "service_unavailable")
        path = request.url.path
        if request.method == "GET" and path == "/internal/v1/languages":
            return self._json(200, {"languages": [{"id": "text", "name": "Plain text"}]})
        if request.method == "GET" and path.startswith("/internal/v1/scanner/pastes/"):
            query = request.url.query.decode("ascii")
            if query not in {"", *(f"revision={n}" for n in range(1, 101))}:
                return self._error(400, "bad_request")
            revision = int(query.partition("=")[2]) if query else None
            return self._paste(path.rsplit("/", 1)[1], revision)
        if request.method == "POST" and path == "/internal/v1/scanner/flags":
            return self._flag(json.loads(request.content))
        if request.method == "POST" and path == "/internal/v1/scanner/verdicts":
            return self._verdict(json.loads(request.content))
        photo = PHOTO_PATH.fullmatch(path)
        if photo is not None:
            return self._photo(request, photo.group(1), int(photo.group(2)), photo.group(3))
        crew = CREW_PATH.fullmatch(path)
        if crew is not None:
            return self._crew(request, crew.group(1), crew.group(2))
        return self._error(404, "not_found")

    def _photo(
        self, request: httpx.Request, paste_id: str, position: int, verdict: str | None
    ) -> httpx.Response:
        photo = self.photos.get((paste_id, position))
        if photo is None:
            return self._error(404, "not_found")
        if photo.state != "pending":
            return self._error(409, "photo_decided")
        if verdict is None and request.method == "GET":
            return httpx.Response(
                200, content=photo.image, headers={"content-type": photo.content_type}
            )
        if verdict is None or request.method != "POST":
            return self._error(405, "method_not_allowed")
        body = json.loads(request.content)
        result, reference = body.get("result"), body.get("reference")
        if (
            set(body) != {"result", "reference"}
            or result not in {"clear", "match", "error"}
            or (result == "match") != isinstance(reference, str)
        ):
            return self._error(422, "validation_failed")
        self.photo_verdicts.append({"paste_id": paste_id, "position": position, **body})
        photo.state = {"clear": "public", "match": "blocked", "error": "pending"}[str(result)]
        photo.reference = reference if isinstance(reference, str) else None
        return self._json(200, {"state": photo.state})

    def _crew(self, request: httpx.Request, crew_id: str, verdict: str | None) -> httpx.Response:
        crew = self.crews.get(crew_id)
        if crew is None:
            return self._error(404, "not_found")
        if crew.deleted:
            return self._error(410, "gone")
        if verdict is None and request.method == "GET":
            return self._json(
                200,
                {
                    "crew_id": crew_id,
                    "version": crew.version,
                    "name": crew.name,
                    "description": crew.description,
                },
            )
        body = json.loads(request.content)
        if set(body) != CREW_VERDICT_KEYS or body["outcome"] not in {
            "clean",
            "flagged",
            "incomplete",
        }:
            return self._error(422, "validation_failed")
        if body["version"] != crew.version:
            return self._error(409, "stale_version")
        self.crew_verdicts.append({"crew_id": crew_id, **body})
        return self._json(200, {"stored": True})

    def _verdict(self, body: dict[str, object]) -> httpx.Response:
        if self.verdict_status is not None:
            return self._error(self.verdict_status, "scripted")
        if verdict_problem(body) is not None:
            return self._error(422, "validation_failed")
        paste = self.pastes.get(str(body["paste_id"]))
        if paste is None or paste.status == "deleted":
            return self._error(404, "not_found")
        revision = body["revision"]
        state = paste.revision_state(revision) if isinstance(revision, int) else None
        if state != (body["blob_hash"], body["title_tag"]) or body["paste_id"] in self.stale:
            return self._error(409, "stale_blob")
        self.verdicts.append(body)
        return self._json(200, {"stored": True})

    def outcomes(self, paste_id: str) -> list[str]:
        return [str(v["outcome"]) for v in self.verdicts if v["paste_id"] == paste_id]

    def _paste(self, paste_id: str, revision: int | None) -> httpx.Response:
        paste = self.pastes.get(paste_id)
        if paste is None:
            return self._error(404, "not_found")
        if paste.status == "deleted":
            return self._error(410, "gone")
        if paste.encrypted:
            return self._error(409, "not_scannable")
        content, blob, kind, title = paste.content, paste.blob_hash, paste.kind, paste.title
        if revision is not None and revision != paste.revision:
            if revision not in paste.history:
                return self._error(404, "not_found")
            entry = paste.history[revision]
            if entry is None:
                return self._error(410, "revision_removed")
            content, blob = entry
            kind = None
            title = paste.titles.get(revision, "")
        return self._json(
            200,
            {
                "paste_id": paste_id,
                "blob_hash": blob,
                "status": paste.status,
                "visibility": paste.visibility,
                "content": content,
                "blocklist": {"exact": paste.exact, "normalized": paste.normalized},
                "revision": paste.revision if revision is None else revision,
                "kind": kind,
                "title": title,
                "title_tag": title_tag(title),
                "content_tag": content_tag(content),
            },
        )

    def _flag(self, body: dict[str, object]) -> httpx.Response:
        if set(body) != {
            "paste_id",
            "blob_hash",
            "flag_type",
            "severity",
            "detector",
            "summary",
            "evidence",
        }:
            return self._error(422, "validation_failed")
        if body["detector"] in self.refused:
            return self._error(422, "validation_failed")
        paste = self.pastes.get(str(body["paste_id"]))
        if paste is None:
            return self._error(404, "not_found")
        if body["blob_hash"] not in paste.live_blobs() or body["paste_id"] in self.stale:
            return self._error(409, "stale_blob")
        key = (str(body["paste_id"]), str(body["blob_hash"]), str(body["detector"]))
        flag = {"id": "0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b", "status": "open", **body}
        if key in self.flags:
            return self._json(200, {"flag": self.flags[key], "created": False})
        self.flags[key] = flag
        self.created.append(body)
        return self._json(201, {"flag": flag, "created": True})

    def client(self) -> CoreClient:
        return CoreClient(
            ENDPOINT, Signer("scanner-1", self.key), transport=httpx.MockTransport(self.handler)
        )

    def detectors(self, paste_id: str) -> set[str]:
        return {detector for pid, _, detector in self.flags if pid == paste_id}


def tc_identity(base: str) -> str:
    d = [int(ch) for ch in base]
    tenth = ((d[0] + d[2] + d[4] + d[6] + d[8]) * 7 - (d[1] + d[3] + d[5] + d[7])) % 10
    eleventh = (sum(d) + tenth) % 10
    return f"{base}{tenth}{eleventh}"


def luhn_complete(partial: str) -> str:
    for check in "0123456789":
        candidate = partial + check
        total = 0
        for index, ch in enumerate(reversed(candidate)):
            value = int(ch)
            if index % 2 == 1:
                value = value * 2 - 9 if value > 4 else value * 2
            total += value
        if total % 10 == 0:
            return candidate
    raise AssertionError(partial)


def make_iban(country: str, bban: str) -> str:
    rearranged = bban + country + "00"
    numeric = "".join(str(int(ch, 36)) for ch in rearranged)
    check = 98 - int(numeric) % 97
    return f"{country}{check:02d}{bban}"


IDENTITY_CHECK_CHARS = "0123456789XK" + "ABCDEFGHIJLMNOPQRSTUVWYZ"


def complete_identity(code: str, partial: str) -> str:
    kind = identity.BY_CODE[code]
    for check in IDENTITY_CHECK_CHARS:
        candidate = partial + check
        if kind.validate(candidate, TODAY):
            return candidate
    for first in "0123456789":
        for second in "0123456789":
            candidate = partial + first + second
            if kind.validate(candidate, TODAY):
                return candidate
    raise AssertionError((code, partial))
