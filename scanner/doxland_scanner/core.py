import asyncio
import json
import re
from dataclasses import dataclass, field
from enum import StrEnum
from http.cookiejar import CookieJar, DefaultCookiePolicy

import httpx

from doxland_scanner import __version__, tracing
from doxland_scanner.config import CoreEndpoint
from doxland_scanner.detectors import VERDICT_FAMILIES
from doxland_scanner.detectors.title import MAX_TITLE_CHARS
from doxland_scanner.findings import Finding
from doxland_scanner.signing import Signer, new_request_id
from doxland_scanner.text import KINDS, MAX_CONTENT_BYTES

API_PREFIX = "/internal/v1"
MAX_PASTE_RESPONSE = 13 * 1024 * 1024
MAX_RESPONSE = 256 * 1024
REQUEST_DEADLINE = 15.0

PASTE_ID = re.compile(r"[0-9A-Za-z]{12}", re.ASCII)
CREW_ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.ASCII)
REFERENCE = re.compile(r"[A-Za-z0-9._:-]{1,64}", re.ASCII)
IMAGE_TYPES = frozenset({"image/jpeg", "image/webp"})
MAX_IMAGE = 4 * 1024 * 1024
MAX_POSITION = 31
MAX_CREW_VERSION = 2**31 - 1
MAX_CREW_NAME = 40
MIN_CREW_NAME = 3
MAX_CREW_DESCRIPTION = 500
MAX_CREW_FINDINGS = 20
REVISION_QUERY = re.compile(r"revision=(?:100|[1-9][0-9]?)", re.ASCII)
PASTE_PATH = re.compile(r"/internal/v1/scanner/pastes/[0-9A-Za-z]{12}", re.ASCII)
MAX_REVISION = 100
CONTENT_LENGTH = re.compile(r"[0-9]{1,15}", re.ASCII)
BLOB_HASH = re.compile(r"[0-9a-f]{64}", re.ASCII)
STATUSES = frozenset({"active", "hidden", "removed"})
VISIBILITIES = frozenset({"public", "unlisted", "private"})


class CoreError(Exception):
    def __init__(self, stage: str, code: str, request_id: str | None = None) -> None:
        super().__init__(stage, code)
        self.stage = stage
        self.code = code
        self.request_id = request_id


class RefusedTargetError(httpx.TransportError):
    pass


class FetchOutcome(StrEnum):
    GONE = "gone"
    NOT_SCANNABLE = "not_scannable"
    ENCRYPTED = "encrypted"


class SubmitOutcome(StrEnum):
    CREATED = "created"
    EXISTING = "existing"
    STALE = "stale"
    GONE = "gone"
    REJECTED = "rejected"


class VerdictOutcome(StrEnum):
    STORED = "stored"
    STALE = "stale"
    GONE = "gone"


class PhotoOutcome(StrEnum):
    GONE = "gone"
    DECIDED = "decided"


class PhotoResult(StrEnum):
    CLEAR = "clear"
    MATCH = "match"
    ERROR = "error"


class CrewOutcome(StrEnum):
    GONE = "gone"


class Judgement(StrEnum):
    CLEAN = "clean"
    FLAGGED = "flagged"
    INCOMPLETE = "incomplete"


MAX_VERDICT_FINDINGS = 1000


@dataclass(frozen=True, slots=True)
class ScanTarget:
    paste_id: str
    blob_hash: str
    status: str
    visibility: str
    content: str = field(repr=False)
    blocklist_exact: bool
    blocklist_normalized: bool
    revision: int
    title: str = field(repr=False)
    title_tag: str
    content_tag: str
    kind: str | None = None


@dataclass(frozen=True, slots=True)
class Verdict:
    paste_id: str
    revision: int
    blob_hash: str
    title_tag: str
    ruleset: str
    outcome: Judgement
    findings: int
    families: tuple[str, ...]

    def __post_init__(self) -> None:
        if (
            PASTE_ID.fullmatch(self.paste_id) is None
            or not 1 <= self.revision <= MAX_REVISION
            or BLOB_HASH.fullmatch(self.blob_hash) is None
            or BLOB_HASH.fullmatch(self.title_tag) is None
            or not 0 <= self.findings <= MAX_VERDICT_FINDINGS
            or list(self.families) != [f for f in VERDICT_FAMILIES if f in self.families]
        ):
            raise ValueError(self.paste_id)
        complete = len(self.families) == len(VERDICT_FAMILIES)
        if not (
            (self.outcome is Judgement.CLEAN and self.findings == 0 and complete)
            or (self.outcome is Judgement.FLAGGED and self.findings > 0)
            or (self.outcome is Judgement.INCOMPLETE and self.findings == 0 and not complete)
        ):
            raise ValueError(self.outcome)

    def to_json(self) -> dict[str, object]:
        return {
            "paste_id": self.paste_id,
            "revision": self.revision,
            "blob_hash": self.blob_hash,
            "title_tag": self.title_tag,
            "ruleset": self.ruleset,
            "outcome": self.outcome.value,
            "findings": self.findings,
            "families": list(self.families),
        }


def _target_kind(body: dict[str, object]) -> str | None:
    kind = body.get("kind")
    return kind if isinstance(kind, str) and kind in KINDS else None


class PinnedTransport(httpx.AsyncBaseTransport):
    def __init__(self, endpoint: CoreEndpoint, inner: httpx.AsyncBaseTransport) -> None:
        self._endpoint = endpoint
        self._inner = inner

    def _allowed(self, method: str, url: httpx.URL) -> bool:
        port = 80 if url.port is None else url.port
        query = url.query.decode("ascii", "replace")
        return (
            url.scheme == "http"
            and url.host == self._endpoint.host
            and port == self._endpoint.port
            and url.userinfo == b""
            and url.fragment == ""
            and url.path.startswith(API_PREFIX + "/")
            and (
                query == ""
                or (
                    method == "GET"
                    and REVISION_QUERY.fullmatch(query) is not None
                    and PASTE_PATH.fullmatch(url.path) is not None
                )
            )
        )

    async def handle_async_request(self, request: httpx.Request) -> httpx.Response:
        if not self._allowed(request.method, request.url):
            raise RefusedTargetError("refused", request=request)
        return await self._inner.handle_async_request(request)

    async def aclose(self) -> None:
        await self._inner.aclose()


def _no_duplicates(pairs: list[tuple[str, object]]) -> dict[str, object]:
    result: dict[str, object] = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(key)
        result[key] = value
    return result


def _reject_constant(name: str) -> object:
    raise ValueError(name)


def parse_json(raw: bytes) -> dict[str, object] | None:
    try:
        parsed = json.loads(
            raw.decode("utf-8"),
            object_pairs_hook=_no_duplicates,
            parse_constant=_reject_constant,
        )
    except UnicodeDecodeError, ValueError, RecursionError:
        return None
    return parsed if isinstance(parsed, dict) else None


_ERROR_CODE = re.compile(r"[a-z_]{1,40}", re.ASCII)


def _error_code(body: dict[str, object] | None) -> str | None:
    if body is None:
        return None
    error = body.get("error")
    if isinstance(error, dict):
        code = error.get("code")
        if isinstance(code, str) and _ERROR_CODE.fullmatch(code):
            return code
    return None


def _target_revision(body: dict[str, object], requested: int | None) -> int:
    revision = body.get("revision")
    if (
        isinstance(revision, bool)
        or not isinstance(revision, int)
        or not 1 <= revision <= MAX_REVISION
        or (requested is not None and revision != requested)
    ):
        raise CoreError("fetch", "invalid_revision")
    return revision


def parse_target(
    body: dict[str, object] | None, paste_id: str, requested: int | None = None
) -> ScanTarget:
    if body is None:
        raise CoreError("fetch", "invalid_body")
    if body.get("encrypted", False) is not False or body.get("e2e") is not None:
        raise CoreError("fetch", "encrypted")
    revision = _target_revision(body, requested)
    blocklist = body.get("blocklist")
    content = body.get("content")
    blob_hash, content_tag, status, visibility = (
        body.get("blob_hash"),
        body.get("content_tag"),
        body.get("status"),
        body.get("visibility"),
    )
    if (
        body.get("paste_id") != paste_id
        or not isinstance(blob_hash, str)
        or BLOB_HASH.fullmatch(blob_hash) is None
        or not isinstance(content_tag, str)
        or BLOB_HASH.fullmatch(content_tag) is None
        or status not in STATUSES
        or visibility not in VISIBILITIES
        or not isinstance(status, str)
        or not isinstance(visibility, str)
        or not isinstance(content, str)
        or not isinstance(blocklist, dict)
        or set(blocklist) != {"exact", "normalized"}
        or not all(isinstance(value, bool) for value in blocklist.values())
    ):
        raise CoreError("fetch", "invalid_body")
    try:
        size = len(content.encode("utf-8"))
    except UnicodeEncodeError as exc:
        raise CoreError("fetch", "invalid_content") from exc
    if size == 0 or size > MAX_CONTENT_BYTES:
        raise CoreError("fetch", "invalid_content")
    title, title_tag = _target_title(body)
    return ScanTarget(
        paste_id=paste_id,
        blob_hash=blob_hash,
        status=status,
        visibility=visibility,
        content=content,
        blocklist_exact=blocklist["exact"] is True,
        blocklist_normalized=blocklist["normalized"] is True,
        revision=revision,
        title=title,
        title_tag=title_tag,
        content_tag=content_tag,
        kind=_target_kind(body),
    )


def _target_title(body: dict[str, object]) -> tuple[str, str]:
    title, tag = body.get("title"), body.get("title_tag")
    if (
        not isinstance(title, str)
        or not isinstance(tag, str)
        or len(title) > MAX_TITLE_CHARS
        or "\n" in title
        or "\r" in title
        or BLOB_HASH.fullmatch(tag) is None
    ):
        raise CoreError("fetch", "invalid_title")
    try:
        title.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise CoreError("fetch", "invalid_title") from exc
    return title, tag


PHOTO_STATES = frozenset({"pending", "review", "public", "blocked"})


def _check_photo(paste_id: str, position: int) -> None:
    if PASTE_ID.fullmatch(paste_id) is None:
        raise ValueError(paste_id)
    if isinstance(position, bool) or not 0 <= position <= MAX_POSITION:
        raise ValueError(position)


async def _read_limited(response: httpx.Response, limit: int, request_id: str) -> bytearray:
    declared = response.headers.get("content-length")
    if declared is not None and (
        CONTENT_LENGTH.fullmatch(declared) is None or int(declared) > limit
    ):
        raise CoreError("transport", "response_too_large", request_id)
    data = bytearray()
    async for part in response.aiter_bytes():
        data += part
        if len(data) > limit:
            data[:] = bytes(len(data))
            raise CoreError("transport", "response_too_large", request_id)
    return data


@dataclass(frozen=True, slots=True)
class Expect:
    limit: int = MAX_RESPONSE
    image: bool = False


PLAIN = Expect()
IMAGE = Expect(limit=MAX_IMAGE, image=True)
PASTE = Expect(limit=MAX_PASTE_RESPONSE)


@dataclass(frozen=True, slots=True)
class CoreReply:
    status: int
    body: dict[str, object] | None
    request_id: str
    image: bytearray | None = field(default=None, repr=False)
    content_type: str = ""


@dataclass(slots=True)
class PhotoImage:
    content_type: str
    data: bytearray = field(repr=False)

    def wipe(self) -> None:
        self.data[:] = bytes(len(self.data))


@dataclass(frozen=True, slots=True)
class CrewText:
    crew_id: str
    version: int
    name: str = field(repr=False)
    description: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class CrewVerdict:
    crew_id: str
    version: int
    ruleset: str
    outcome: Judgement
    findings: tuple[Finding, ...]

    def __post_init__(self) -> None:
        if (
            CREW_ID.fullmatch(self.crew_id) is None
            or not 1 <= self.version <= MAX_CREW_VERSION
            or len(self.findings) > MAX_CREW_FINDINGS
            or (self.outcome is Judgement.FLAGGED) != bool(self.findings)
        ):
            raise ValueError(self.outcome)

    def to_json(self) -> dict[str, object]:
        return {
            "version": self.version,
            "ruleset": self.ruleset,
            "outcome": self.outcome.value,
            "findings": [finding.to_json() for finding in self.findings],
        }


def _plain_text(value: object, low: int, high: int) -> str | None:
    if not isinstance(value, str) or not low <= len(value) <= high:
        return None
    try:
        value.encode("utf-8")
    except UnicodeEncodeError:
        return None
    return value


def parse_crew_text(body: dict[str, object] | None, crew_id: str) -> CrewText:
    if body is None or set(body) != {"crew_id", "version", "name", "description"}:
        raise CoreError("crew", "invalid_body")
    version = body["version"]
    name = _plain_text(body["name"], MIN_CREW_NAME, MAX_CREW_NAME)
    description = _plain_text(body["description"], 0, MAX_CREW_DESCRIPTION)
    if (
        body["crew_id"] != crew_id
        or isinstance(version, bool)
        or not isinstance(version, int)
        or not 1 <= version <= MAX_CREW_VERSION
        or name is None
        or description is None
        or any(ch in name for ch in "\r\n")
    ):
        raise CoreError("crew", "invalid_body")
    return CrewText(crew_id, version, name, description)


class CoreClient:
    def __init__(
        self,
        endpoint: CoreEndpoint,
        signer: Signer,
        transport: httpx.AsyncBaseTransport | None = None,
        deadline: float = REQUEST_DEADLINE,
    ) -> None:
        inner = transport or httpx.AsyncHTTPTransport(
            retries=0, limits=httpx.Limits(max_connections=8, max_keepalive_connections=4)
        )
        self._signer = signer
        self._deadline = deadline
        self._http = httpx.AsyncClient(
            base_url=endpoint.base_url,
            transport=PinnedTransport(endpoint, inner),
            follow_redirects=False,
            trust_env=False,
            timeout=httpx.Timeout(10.0, connect=2.0),
            cookies=CookieJar(policy=DefaultCookiePolicy(allowed_domains=[])),
            headers={
                "User-Agent": f"doxland-scanner/{__version__}",
                "Accept": "application/json",
                "Accept-Encoding": "identity",
            },
        )

    @property
    def http(self) -> httpx.AsyncClient:
        return self._http

    async def request(
        self,
        method: str,
        path: str,
        *,
        body: bytes | None = None,
        route: str | None = None,
        expect: Expect = PLAIN,
    ) -> CoreReply:
        path, _, query = path.partition("?")
        full = API_PREFIX + path
        template = API_PREFIX + (route or path)
        request_id = new_request_id()
        headers = self._signer.headers(method, full, query, body or b"")
        headers["X-Request-Id"] = request_id
        if body is not None:
            headers["Content-Type"] = "application/json"
        parent = tracing.current()
        span = (
            None
            if parent is None
            else parent.child(f"{method} {template}", tracing.SpanKind.CLIENT)
        )
        if span is not None:
            headers["traceparent"] = span.context.traceparent
            span.set("http.request.method", method)
            span.set("http.route", template)
        target = f"{full}?{query}" if query else full
        request = self._http.build_request(method, target, content=body, headers=headers)
        try:
            reply = await self._exchange(request, expect, request_id)
        except CoreError as exc:
            if span is not None:
                span.finish(exc.stage)
            raise
        if span is not None:
            span.set("http.response.status_code", reply.status)
            span.finish(None if reply.status < 500 else "server_error")
        return reply

    async def _exchange(self, request: httpx.Request, expect: Expect, request_id: str) -> CoreReply:
        try:
            async with asyncio.timeout(self._deadline):
                response = await self._http.send(request, stream=True)
                try:
                    raw = await _read_limited(response, expect.limit, request_id)
                finally:
                    await response.aclose()
        except (httpx.HTTPError, TimeoutError, OSError) as exc:
            raise CoreError("transport", type(exc).__name__, request_id) from exc
        status = response.status_code
        content_type = response.headers.get("content-type", "")
        if expect.image and status == 200:
            if content_type not in IMAGE_TYPES or not raw:
                raw[:] = bytes(len(raw))
                raise CoreError("transport", "unexpected_content_type", request_id)
            return CoreReply(status, None, request_id, raw, content_type)
        if expect.image and len(raw) > MAX_RESPONSE:
            raise CoreError("transport", "response_too_large", request_id)
        parsed = parse_json(bytes(raw)) if raw else None
        if 200 <= status < 300 and not content_type.startswith("application/json"):
            raise CoreError("transport", "unexpected_content_type", request_id)
        return CoreReply(status, parsed, request_id)

    async def fetch(self, paste_id: str, revision: int | None = None) -> ScanTarget | FetchOutcome:
        if PASTE_ID.fullmatch(paste_id) is None:
            raise ValueError(paste_id)
        if revision is not None and not 1 <= revision <= MAX_REVISION:
            raise ValueError(revision)
        query = "" if revision is None else f"?revision={revision}"
        reply = await self.request(
            "GET",
            f"/scanner/pastes/{paste_id}{query}",
            expect=PASTE,
            route="/scanner/pastes/{id}",
        )
        if reply.status == 200:
            try:
                return parse_target(reply.body, paste_id, revision)
            except CoreError as exc:
                if exc.code == "encrypted":
                    return FetchOutcome.ENCRYPTED
                raise CoreError(exc.stage, exc.code, reply.request_id) from exc
        if reply.status in {404, 410}:
            return FetchOutcome.GONE
        if reply.status == 409:
            return FetchOutcome.NOT_SCANNABLE
        raise CoreError("fetch", f"status_{reply.status}", reply.request_id)

    async def submit(self, finding: Finding, paste_id: str, blob_hash: str) -> SubmitOutcome:
        body = json.dumps(
            finding.to_flag(paste_id, blob_hash), ensure_ascii=False, separators=(",", ":")
        ).encode("utf-8")
        reply = await self.request("POST", "/scanner/flags", body=body)
        if reply.status in {200, 201}:
            if reply.body is None or not isinstance(reply.body.get("flag"), dict):
                raise CoreError("submit", "invalid_body", reply.request_id)
            return SubmitOutcome.CREATED if reply.status == 201 else SubmitOutcome.EXISTING
        if reply.status == 409:
            return SubmitOutcome.STALE
        if reply.status == 404:
            return SubmitOutcome.GONE
        if reply.status in {400, 413, 422}:
            return SubmitOutcome.REJECTED
        code = _error_code(reply.body) or f"status_{reply.status}"
        raise CoreError("submit", code, reply.request_id)

    async def verdict(self, verdict: Verdict) -> VerdictOutcome:
        body = json.dumps(verdict.to_json(), separators=(",", ":")).encode("ascii")
        reply = await self.request("POST", "/scanner/verdicts", body=body)
        if reply.status == 200:
            if reply.body is None or reply.body.get("stored") is not True:
                raise CoreError("verdict", "invalid_body", reply.request_id)
            return VerdictOutcome.STORED
        if reply.status == 409:
            return VerdictOutcome.STALE
        if reply.status in {404, 410}:
            return VerdictOutcome.GONE
        code = _error_code(reply.body) or f"status_{reply.status}"
        raise CoreError("verdict", code, reply.request_id)

    async def photo(self, paste_id: str, position: int) -> PhotoImage | PhotoOutcome:
        _check_photo(paste_id, position)
        reply = await self.request(
            "GET",
            f"/scanner/photos/{paste_id}/{position}",
            route="/scanner/photos/{id}/{position}",
            expect=IMAGE,
        )
        if reply.status == 200 and reply.image is not None:
            return PhotoImage(reply.content_type, reply.image)
        if reply.status in {404, 410}:
            return PhotoOutcome.GONE
        if reply.status == 409:
            return PhotoOutcome.DECIDED
        raise CoreError(
            "photo", _error_code(reply.body) or f"status_{reply.status}", reply.request_id
        )

    async def photo_verdict(
        self, paste_id: str, position: int, result: PhotoResult, reference: str | None
    ) -> VerdictOutcome:
        _check_photo(paste_id, position)
        if (result is PhotoResult.MATCH) != (reference is not None) or (
            reference is not None and REFERENCE.fullmatch(reference) is None
        ):
            raise ValueError(result)
        body = json.dumps(
            {"result": result.value, "reference": reference}, separators=(",", ":")
        ).encode("ascii")
        reply = await self.request(
            "POST",
            f"/scanner/photos/{paste_id}/{position}/verdict",
            body=body,
            route="/scanner/photos/{id}/{position}/verdict",
        )
        if reply.status == 200:
            state = None if reply.body is None else reply.body.get("state")
            if state not in PHOTO_STATES:
                raise CoreError("photo_verdict", "invalid_body", reply.request_id)
            return VerdictOutcome.STORED
        if reply.status == 409:
            return VerdictOutcome.STALE
        if reply.status in {404, 410}:
            return VerdictOutcome.GONE
        code = _error_code(reply.body) or f"status_{reply.status}"
        raise CoreError("photo_verdict", code, reply.request_id)

    async def crew(self, crew_id: str) -> CrewText | CrewOutcome:
        if CREW_ID.fullmatch(crew_id) is None:
            raise ValueError(crew_id)
        reply = await self.request("GET", f"/scanner/crews/{crew_id}", route="/scanner/crews/{id}")
        if reply.status == 200:
            try:
                return parse_crew_text(reply.body, crew_id)
            except CoreError as exc:
                raise CoreError(exc.stage, exc.code, reply.request_id) from exc
        if reply.status in {404, 410}:
            return CrewOutcome.GONE
        raise CoreError(
            "crew", _error_code(reply.body) or f"status_{reply.status}", reply.request_id
        )

    async def crew_verdict(self, verdict: CrewVerdict) -> VerdictOutcome:
        body = json.dumps(verdict.to_json(), ensure_ascii=False, separators=(",", ":")).encode(
            "utf-8"
        )
        reply = await self.request(
            "POST",
            f"/scanner/crews/{verdict.crew_id}/verdict",
            body=body,
            route="/scanner/crews/{id}/verdict",
        )
        if reply.status == 200:
            if reply.body is None or reply.body.get("stored") is not True:
                raise CoreError("crew_verdict", "invalid_body", reply.request_id)
            return VerdictOutcome.STORED
        if reply.status == 409:
            return VerdictOutcome.STALE
        if reply.status in {404, 410}:
            return VerdictOutcome.GONE
        code = _error_code(reply.body) or f"status_{reply.status}"
        raise CoreError("crew_verdict", code, reply.request_id)

    async def ready(self) -> bool:
        try:
            reply = await self.request("GET", "/languages")
        except CoreError:
            return False
        return reply.status == 200 and reply.body is not None

    async def aclose(self) -> None:
        await self._http.aclose()
