import base64
import gzip
import hashlib
import hmac
import http.client
import json
import os
import re
import secrets
import socket
import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

EDGE = 21080
WEB = 21081
EDGE_METRICS = 21083
CORE_INTERNAL = 21091
CORE_METRICS = 21092
SCANNER = 21095
PAY = 21100
PAY_METRICS = 21101
TG = 21110
TG_METRICS = 21112
CARDS = 21120
CARDS_METRICS = 21121
CHAIN_CONTROL = 21106
PRICE_CONTROL = 21108
BOT_CONTROL = 21116
CHANNEL_ID = -1001000000001
SMOKE_TG_USER = 7000000001
EVM_PAYER = "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359"
CRYPTO_NETWORK = "polygon"
CRYPTO_ASSET = "USDT"
CONFIRMATION_BLOCKS = 40
FLOW_SECONDS = 150
UNRESERVED = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")
FAILED_ORDER_STATES = frozenset({"underpaid", "review", "expired", "cancelled", "refunded", "reversed"})
REQUEST_ID = re.compile(r"^[0-9a-f]{32}$")
PASTE_ID = re.compile(r"[0-9A-Za-z]{12}")
DOC = re.compile(r'<div class="doc"[^>]*\bid="doc"')
CODE_TABLE = re.compile(r'<table class="[^"]*\bpaste-code\b')
CANONICAL = re.compile(r'<link\b(?=[^>]*\brel="canonical")[^>]*\bhref="([^"]+)"')
NOINDEX = re.compile(r'<meta name="robots" content="noindex, follow"')
STATS = ("bytes", "chars", "words", "lines", "cjk_chars", "reading_seconds")
PNG = b"\x89PNG\r\n\x1a\n"
SOCIAL_SECONDS = 60
CHILD_SAFETY_CONTROL = 21123
STACK = Path(__file__).resolve().parent / "stack.sh"
DRILL_SECONDS = 60
SEAL_NOTICE_SECONDS = 5
MEDIA_CSP = "default-src 'none'; sandbox"
NAV_TYPE = "application/vnd.doxland.nav+json"
NAV_POLICY = "default-src 'none'; frame-ancestors 'none'"
NAV_MEMBERS = ["v", "status", "url", "title", "lang", "dir", "head", "shell", "page", "main"]
NAV_HEADERS = {
    "X-Doxland-Nav": "1",
    "X-Doxland-Nav-Purpose": "navigate",
    "Sec-Fetch-Dest": "empty",
    "Accept": NAV_TYPE,
    "Accept-Language": "en",
}
GROUP_ID = "AbCdEfGhIjKlMnOpQrSt_-"
CIRCUIT = "fc00:dead:beef:4dad::1:2"
ABSOLUTE_URL = re.compile(r'\b(?:href|src|content|action)="([a-z][a-z0-9+.-]*:[^"]*)"', re.IGNORECASE)


class CheckError(Exception):
    pass


class CheckSkippedError(Exception):
    pass


@dataclass
class Response:
    status: int
    headers: dict[str, str]
    body: bytes
    header_list: list[tuple[str, str]] = field(default_factory=list)

    def header(self, name: str) -> str:
        return self.headers.get(name.lower(), "")

    def joined(self, name: str) -> str:
        return ", ".join(v for k, v in self.header_list if k.lower() == name.lower())

    def text(self) -> str:
        return self.body.decode("utf-8", "replace")

    def json(self) -> object:
        return json.loads(self.body)


def request(
    port: int,
    method: str,
    path: str,
    headers: dict[str, str] | None = None,
    body: bytes | None = None,
) -> Response:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        resp = conn.getresponse()
        data = resp.read()
        pairs = resp.getheaders()
        return Response(resp.status, {k.lower(): v for k, v in pairs}, data, pairs)
    except OSError as exc:
        raise CheckError(f"{method} {port}{path}: {type(exc).__name__}") from None
    finally:
        conn.close()


def expect(cond: bool, message: str) -> None:
    if not cond:
        raise CheckError(message)


def as_dict(value: object, what: str) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise CheckError(f"{what}: expected a JSON object")
    return value


def expect_status(r: Response, status: int, what: str) -> None:
    expect(r.status == status, f"{what}: status {r.status}, want {status}")


def leading_zero_bits(digest: bytes) -> int:
    return len(digest) * 8 - int.from_bytes(digest, "big").bit_length()


def solve(challenge: str, bits: int) -> str:
    nonce = 0
    while leading_zero_bits(hashlib.sha256(f"{challenge}:{nonce}".encode()).digest()) < bits:
        nonce += 1
    return str(nonce)


@dataclass(frozen=True)
class Service:
    port: int
    prefix: str
    key_id: str
    key: bytes = field(repr=False)


@dataclass(frozen=True)
class Who:
    actor: str
    name: str
    ip: str


def encode(value: str) -> str:
    return "".join(chr(b) if b in UNRESERVED else f"%{b:02X}" for b in value.encode())


def service(port: int, prefix: str, env: str) -> Service:
    key_id, key = os.environ.get(f"{env}_KEY_ID", ""), os.environ.get(f"{env}_KEY", "")
    if not key_id or re.fullmatch(r"[0-9a-f]{64}", key) is None:
        raise CheckSkippedError(f"{env}_KEY_ID and {env}_KEY are not set (run through stack.sh smoke)")
    return Service(port, prefix, key_id, bytes.fromhex(key))


def signed(
    svc: Service,
    method: str,
    path: str,
    who: Who,
    body: dict[str, Any] | None = None,
    query: dict[str, str] | None = None,
) -> Response:
    full = "/internal/v1" + path
    raw = json.dumps(body, separators=(",", ":")).encode() if body is not None else b""
    stamp = str(int(time.time()))
    nonce = base64.urlsafe_b64encode(secrets.token_bytes(16)).rstrip(b"=").decode()
    cq = "&".join(f"{encode(k)}={encode(v)}" for k, v in sorted((query or {}).items()))
    lines = [
        svc.prefix,
        method,
        full,
        cq,
        stamp,
        nonce,
        svc.key_id,
        who.actor,
        who.name,
        who.ip,
        hashlib.sha256(raw).hexdigest(),
    ]
    headers = {
        "X-Doxland-Key-Id": svc.key_id,
        "X-Doxland-Timestamp": stamp,
        "X-Doxland-Nonce": nonce,
        "X-Doxland-Actor": who.actor,
        "X-Doxland-Actor-Name": who.name,
        "X-Doxland-Client-Ip": who.ip,
        "X-Doxland-Signature": hmac.new(svc.key, "\n".join(lines).encode(), hashlib.sha256).hexdigest(),
        "Accept": "application/json",
    }
    if body is not None:
        headers["Content-Type"] = "application/json"
    return request(svc.port, method, full + ("?" + cq if cq else ""), headers, raw if body is not None else None)


def control(port: int, method: str, path: str, body: dict[str, Any] | None = None) -> Response:
    token = os.environ.get("DOXLAND_SMOKE_CONTROL_TOKEN", "")
    if re.fullmatch(r"[0-9a-f]{64}", token) is None:
        raise CheckSkippedError("DOXLAND_SMOKE_CONTROL_TOKEN is not set (run through stack.sh smoke)")
    headers = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
    raw = None
    if body is not None:
        headers["Content-Type"] = "application/json"
        raw = json.dumps(body).encode()
    return request(port, method, path, headers, raw)


def listening(port: int) -> bool:
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=1):
            return True
    except OSError:
        return False


def need(*ports: int) -> None:
    for port in ports:
        if not listening(port):
            raise CheckSkippedError(f"nothing listens on 127.0.0.1:{port} (stack.sh start payfakes tgfake pay tgbot)")


def accounts() -> dict[str, str]:
    path = os.environ.get("DOXLAND_SMOKE_ACCOUNTS", "")
    if not path or not Path(path).is_file():
        raise CheckSkippedError("stack not seeded (stack.sh seed)")
    raw = json.loads(Path(path).read_text(encoding="utf-8"))
    return {str(a["username"]): str(a["id"]) for a in raw["accounts"]}


def user(ids: dict[str, str], name: str, role: str = "user") -> Who:
    return Who(f"user:{ids[name]}:{role}", name, "-")


def error_code(r: Response) -> str:
    try:
        error = as_dict(r.json(), "error").get("error")
    except ValueError, CheckError:
        return ""
    return str(error.get("code", "")) if isinstance(error, dict) else ""


def wait_for(what: str, probe: Callable[[], Any], seconds: int = FLOW_SECONDS) -> Any:
    deadline = time.monotonic() + seconds
    while True:
        result = probe()
        if result is not None:
            return result
        if time.monotonic() > deadline:
            raise CheckError(f"{what} did not happen within {seconds}s")
        time.sleep(1)


def served(path: str) -> Response | None:
    r = request(EDGE, "GET", path)
    return r if r.status == 200 else None


def reset_rank(pay: Service, ids: dict[str, str], name: str) -> None:
    admin = user(ids, "qa_admin", "admin")
    body = {"rank": "none", "reason": "QA smoke: start the purchase from no rank"}
    r = signed(pay, "POST", f"/admin/accounts/{ids[name]}/rank", admin, body)
    expect(r.status == 200 or (r.status == 409 and error_code(r) == "no_change"), f"reset rank of {name}: {r.status}")


def order_of(pay: Service, who: Who, ref: str) -> dict[str, Any]:
    r = signed(pay, "GET", f"/orders/{ref}", who)
    expect_status(r, 200, "order status")
    return as_dict(as_dict(r.json(), "order").get("order"), "order")


def fulfilled(pay: Service, who: Who, ref: str) -> Callable[[], bool | None]:
    def probe() -> bool | None:
        state = order_of(pay, who, ref).get("state")
        expect(state not in FAILED_ORDER_STATES, f"the order ended {state}")
        return True if state == "fulfilled" else None

    return probe


def rank_at_pay(pay: Service, who: Who) -> object:
    r = signed(pay, "GET", "/account", who)
    expect_status(r, 200, "pay account")
    return as_dict(r.json(), "account").get("rank")


def rank_at_core(core: Service, who: Who) -> object:
    r = signed(core, "GET", "/account/limits", Who(who.actor, who.name, "192.0.2.77"))
    expect_status(r, 200, "core account limits")
    return as_dict(r.json(), "limits").get("rank")


def create_order(pay: Service, who: Who, body: dict[str, Any]) -> dict[str, Any]:
    payload = {
        "product": "rich",
        "use_credit": False,
        "idempotency_key": secrets.token_urlsafe(18),
        "origin": "site",
        "locale": "en",
    }
    r = signed(pay, "POST", "/orders", who, payload | body)
    expect_status(r, 201, f"create a {body['method']} order")
    return as_dict(as_dict(r.json(), "order").get("order"), "order")


def check_payment_services() -> None:
    need(PAY_METRICS, TG_METRICS, CHAIN_CONTROL, PRICE_CONTROL, BOT_CONTROL)
    for port, name in ((PAY_METRICS, "pay"), (TG_METRICS, "tgbot")):
        expect_status(request(port, "GET", "/healthz"), 200, f"{name} /healthz")
        expect_status(request(port, "GET", "/readyz"), 200, f"{name} /readyz")
        metrics = request(port, "GET", "/metrics")
        expect_status(metrics, 200, f"{name} metrics")
        expect(f"doxland_{'pay' if name == 'pay' else 'tg'}_".encode() in metrics.body, f"{name} metrics content")
    expect_status(request(PAY, "GET", "/internal/v1/catalog"), 401, "unsigned pay request")
    expect_status(request(TG, "GET", "/internal/v1/status"), 401, "unsigned tgbot request")
    for port in (CHAIN_CONTROL, PRICE_CONTROL, BOT_CONTROL):
        expect_status(request(port, "GET", "/calls"), 404, f"fake control on {port} without its token")
        expect_status(
            request(port, "GET", "/calls", {"Authorization": "Bearer " + "0" * 64}),
            404,
            f"fake control on {port} with a wrong token",
        )
        expect_status(control(port, "GET", "/calls"), 200, f"fake control on {port}")
    expect_status(
        request(EDGE, "POST", "/tg/hook", {"Content-Type": "application/json"}, b"{}"),
        404,
        "/tg/hook without a webhook",
    )
    expect_status(request(EDGE, "GET", "/tg/hook"), 404, "GET /tg/hook")


def check_crypto_purchase() -> None:
    need(PAY, CHAIN_CONTROL, PRICE_CONTROL)
    ids = accounts()
    pay = service(PAY, "DOXLAND-PAY-HMAC-SHA256", "DOXLAND_SMOKE_PAY")
    core = service(CORE_INTERNAL, "DOXLAND-HMAC-SHA256", "DOXLAND_SMOKE_CORE")
    buyer = user(ids, "ayla_dev")
    reset_rank(pay, ids, "ayla_dev")
    order = create_order(pay, buyer, {"method": "crypto", "network": CRYPTO_NETWORK, "asset": CRYPTO_ASSET})
    ref = str(order["ref"])
    invoices = order.get("invoices")
    expect(isinstance(invoices, list) and len(invoices) == 1, "the order has no invoice")
    invoice = as_dict(invoices[0] if isinstance(invoices, list) else None, "invoice")
    amount, address, decimals = str(invoice["amount"]), str(invoice["address"]), int(invoice["decimals"])
    expect(re.fullmatch(r"[1-9][0-9]{0,77}", amount) is not None, "the invoice amount is not an atomic decimal")
    expect(int(amount) % 10 ** (decimals - 2) != 0, "the invoice asks for the plain base amount, without a suffix")
    transfer = {
        "to": address,
        "asset": CRYPTO_ASSET,
        "amount": amount,
        "from": EVM_PAYER,
        "memo": None,
        "reference": None,
        "internal": False,
        "mempool": False,
    }
    expect_status(control(CHAIN_CONTROL, "POST", f"/{CRYPTO_NETWORK}/transfers", transfer), 200, "fake chain transfer")
    state = control(CHAIN_CONTROL, "GET", f"/{CRYPTO_NETWORK}/state")
    expect_status(state, 200, "fake chain state")
    lag = int(as_dict(state.json(), "chain state").get("finality_lag", 0))
    blocks = {"blocks": lag + CONFIRMATION_BLOCKS}
    expect_status(control(CHAIN_CONTROL, "POST", f"/{CRYPTO_NETWORK}/mine", blocks), 200, "fake chain blocks")
    wait_for(f"crypto order {ref}", fulfilled(pay, buyer, ref))
    expect(rank_at_pay(pay, buyer) == "rich", "pay does not show the rich rank after payment")
    wait_for("the rank push to core", lambda: True if rank_at_core(core, buyer) == "rich" else None, 45)
    refund = {
        "network": CRYPTO_NETWORK,
        "asset": CRYPTO_ASSET,
        "amount": amount,
        "txid": "0x" + secrets.token_hex(32),
        "reason": "QA smoke: undo the test purchase",
    }
    r = signed(pay, "POST", f"/admin/orders/{ref}/refund", user(ids, "qa_admin", "admin"), refund)
    expect_status(r, 200, "record the manual crypto refund")
    expect(rank_at_pay(pay, buyer) is None, "the refund did not revoke the rank")


def check_stars_purchase() -> None:
    need(PAY, TG, BOT_CONTROL)
    ids = accounts()
    pay = service(PAY, "DOXLAND-PAY-HMAC-SHA256", "DOXLAND_SMOKE_PAY")
    buyer = user(ids, "deniz_ops")
    reset_rank(pay, ids, "deniz_ops")
    order = create_order(pay, buyer, {"method": "stars", "network": None, "asset": None})
    ref = str(order["ref"])

    def link_ready() -> str | None:
        stars = order_of(pay, buyer, ref).get("stars")
        link = as_dict(stars, "stars").get("link")
        return link if isinstance(link, str) and link.startswith("https://t.me/$") else None

    link = str(wait_for("the Stars invoice link", link_ready, 30))
    expect_status(
        control(
            BOT_CONTROL,
            "POST",
            "/users",
            {"id": SMOKE_TG_USER, "username": "smoke_payer", "first_name": "Smoke", "language_code": "en"},
        ),
        200,
        "fake Telegram user",
    )
    paid = control(BOT_CONTROL, "POST", "/pay", {"link": link, "from": SMOKE_TG_USER})
    expect_status(paid, 200, "fake Stars payment")
    expect(as_dict(paid.json(), "payment").get("ok") is True, "the pre-checkout was refused")
    wait_for(f"Stars order {ref}", fulfilled(pay, buyer, ref))
    expect(rank_at_pay(pay, buyer) == "rich", "pay does not show the rich rank after the Stars payment")
    admin = user(ids, "qa_admin", "admin")
    listing = signed(pay, "GET", "/admin/stars", admin, query={"limit": "20"})
    expect_status(listing, 200, "admin Stars payments")
    items = as_dict(listing.json(), "stars page").get("items")
    match = [i for i in items if isinstance(i, dict) and i.get("order_ref") == ref] if isinstance(items, list) else []
    expect(len(match) == 1, "the Stars payment is not listed once")
    refund = signed(
        pay, "POST", f"/admin/stars/{match[0]['id']}/refund", admin, {"reason": "QA smoke: undo the test purchase"}
    )
    expect_status(refund, 202, "Stars refund")
    wait_for("the Stars refund", lambda: True if rank_at_pay(pay, buyer) is None else None, 60)


def channel_messages() -> list[dict[str, Any]]:
    r = control(BOT_CONTROL, "GET", f"/chats/{CHANNEL_ID}/messages")
    expect_status(r, 200, "fake channel messages")
    data = r.json()
    return [m for m in data if isinstance(m, dict)] if isinstance(data, list) else []


def check_channel_announcement() -> None:
    need(TG, BOT_CONTROL, CORE_INTERNAL)
    core = service(CORE_INTERNAL, "DOXLAND-HMAC-SHA256", "DOXLAND_SMOKE_CORE")
    guest = Who("anon", "-", f"198.51.100.{secrets.randbelow(200) + 20}")
    announcer = service(CORE_INTERNAL, "DOXLAND-HMAC-SHA256", "DOXLAND_SMOKE_ANNOUNCER")
    feed = signed(
        announcer, "GET", "/channel/feed", Who("service:announcer", "-", "-"), query={"after": "0", "limit": "1"}
    )
    if feed.status != 200:
        raise CheckSkippedError(
            f"core does not serve the channel feed to tgbot yet ({feed.status}; rebuild and restart core)"
        )
    expect_status(request(TG_METRICS, "GET", "/readyz"), 200, "tgbot /readyz")
    challenge = signed(core, "POST", "/pow/challenge", guest, {"scope": "paste"})
    expect_status(challenge, 200, "proof-of-work challenge")
    issued = as_dict(challenge.json(), "challenge")
    proof = {"challenge": str(issued["challenge"]), "nonce": solve(str(issued["challenge"]), int(issued["bits"]))}
    body = {
        "title": f"channel smoke {int(time.time())}",
        "content": "notes for the channel smoke check\nnothing else here\n",
        "syntax": "text",
        "display": "auto",
        "expiry": "1d",
        "visibility": "public",
        "burn_after_read": False,
        "password": None,
        "encrypted": False,
        "comments_enabled": True,
        "max_views": None,
        "fork_of": None,
        "e2e": None,
        "pow": proof,
        "idempotency_key": None,
    }
    created = signed(core, "POST", "/pastes", guest, body)
    expect_status(created, 201, "public paste for the channel")
    data = as_dict(created.json(), "created paste")
    paste_id = str(as_dict(data.get("paste"), "paste")["id"])
    token = str(data["delete_token"])
    marker = f"/p/{paste_id}"
    deleted = False
    try:
        post = as_dict(wait_for("the channel announcement", lambda: announced(marker)), "post")
        text = json.dumps(post)
        expect("notes for the channel smoke check" not in text, "the post carries an excerpt of the content")
        expect(post.get("from_bot") is True, "the post was not sent by the bot")
        deletion = request(EDGE, "DELETE", f"/api/v1/pastes/{paste_id}", {"X-Delete-Token": token})
        deleted = deletion.status == 204
        expect(deleted, f"owner deletion: status {deletion.status}")
        wait_for("the retraction of the post", lambda: retracted(post.get("message_id"), marker))
    finally:
        if not deleted:
            request(EDGE, "DELETE", f"/api/v1/pastes/{paste_id}", {"X-Delete-Token": token})


def announced(marker: str) -> dict[str, Any] | None:
    return next((m for m in channel_messages() if marker in json.dumps(m) and not m.get("deleted")), None)


def retracted(message_id: object, marker: str) -> bool | None:
    current = next((m for m in channel_messages() if m.get("message_id") == message_id), None)
    return True if current is None or current.get("deleted") or marker not in json.dumps(current) else None


def check_edge_health() -> None:
    r = request(EDGE, "GET", "/healthz")
    expect_status(r, 200, "edge /healthz")
    expect(r.json() == {"status": "ok"}, "edge /healthz body")
    expect(r.header("content-type") == "application/json", "edge /healthz content type")
    expect_status(request(EDGE, "GET", "/readyz"), 200, "edge /readyz")
    m = request(EDGE_METRICS, "GET", "/metrics")
    expect_status(m, 200, "edge metrics")
    expect(b"doxland_edge_requests_total" in m.body, "edge metrics content")


def check_core_health() -> None:
    expect_status(request(CORE_METRICS, "GET", "/healthz"), 200, "core /healthz")
    expect_status(request(CORE_METRICS, "GET", "/readyz"), 200, "core /readyz")
    m = request(CORE_METRICS, "GET", "/metrics")
    expect_status(m, 200, "core metrics")
    expect(b"doxland_core_" in m.body, "core metrics content")
    expect_status(request(CORE_INTERNAL, "GET", "/internal/v1/languages"), 401, "unsigned internal request")


def check_scanner_health() -> None:
    expect_status(request(SCANNER, "GET", "/healthz"), 200, "scanner /healthz")
    expect_status(request(SCANNER, "GET", "/readyz"), 200, "scanner /readyz")
    m = request(SCANNER, "GET", "/metrics")
    expect_status(m, 200, "scanner metrics")
    expect(b"doxland_scanner_" in m.body, "scanner metrics content")


def check_web_health() -> None:
    expect_status(request(WEB, "GET", "/up"), 200, "web /up")


def check_html_headers() -> None:
    r = request(EDGE, "GET", "/")
    expect_status(r, 200, "home")
    expect(r.header("content-type").lower().startswith("text/html"), "home content type")
    csp = r.header("content-security-policy")
    for part in (
        "default-src 'none'",
        "script-src 'nonce-",
        "'strict-dynamic'",
        "frame-ancestors 'none'",
        "base-uri 'none'",
        "object-src 'none'",
        "require-trusted-types-for 'script'",
    ):
        expect(part in csp, f"home CSP lacks {part}")
    sources = {token.strip("'") for directive in csp.split(";") for token in directive.split()[1:]}
    expect(not sources & {"unsafe-inline", "unsafe-eval", "unsafe-hashes"}, "home CSP allows unsafe sources")
    expect("no-store" in r.header("cache-control"), "home cache-control")
    expected = {
        "x-content-type-options": "nosniff",
        "referrer-policy": "no-referrer",
        "x-frame-options": "DENY",
        "cross-origin-opener-policy": "same-origin",
        "cross-origin-resource-policy": "same-origin",
    }
    for name, value in expected.items():
        expect(r.header(name) == value, f"home {name} is {r.header(name)!r}")
    expect("camera=()" in r.header("permissions-policy"), "home permissions-policy")
    expect(not r.header("server") and not r.header("x-powered-by"), "home leaks server software")
    expect(REQUEST_ID.match(r.header("x-request-id")) is not None, "home request id")
    for name, value in r.header_list:
        if name.lower() == "set-cookie":
            lower = value.lower()
            expect("httponly" in lower and "samesite=lax" in lower and "path=/" in lower, "cookie attributes")
            expect("domain=" not in lower, "cookie has a domain")


def check_pages() -> None:
    for path in (
        "/archive",
        "/search",
        "/new",
        "/login",
        "/register",
        "/tos",
        "/privacy",
        "/contact",
        "/docs/api",
        "/docs/cli",
    ):
        r = request(EDGE, "GET", path)
        expect_status(r, 200, path)
        expect(r.header("content-type").lower().startswith("text/html"), f"{path} content type")
    r = request(EDGE, "GET", "/p/000000000000")
    expect_status(r, 404, "unknown paste")


def check_clean_urls() -> None:
    r = request(EDGE, "GET", "/archive?page=2")
    expect_status(r, 301, "query string redirect")
    expect(r.header("location").endswith("/archive"), "query redirect target")
    r = request(EDGE, "GET", "/archive/")
    expect_status(r, 301, "trailing slash redirect")
    expect("?" not in r.header("location"), "redirect carries a query")


def check_edge_refusals() -> None:
    expect_status(request(EDGE, "GET", "/up"), 404, "/up via edge")
    expect_status(request(EDGE, "GET", "/_internal/metrics"), 404, "/_internal via edge")
    expect_status(request(EDGE, "GET", "/a/%2e%2e/b"), 400, "dot segment")
    expect_status(request(EDGE, "GET", "/p/a%2Fb"), 400, "encoded slash")
    expect_status(request(EDGE, "PUT", "/"), 405, "PUT")
    expect_status(request(EDGE, "DELETE", "/archive"), 405, "DELETE on a page")
    with socket.create_connection(("127.0.0.1", EDGE), timeout=10) as s:
        s.sendall(b"POST /new HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")
        head = s.recv(4096)
    expect(head.startswith(b"HTTP/1.1 400"), "content-length with transfer-encoding accepted")
    big = request(
        EDGE,
        "POST",
        "/p/000000000000/report",
        {"Content-Type": "application/x-www-form-urlencoded"},
        b"a" * (64 * 1024 + 1),
    )
    expect_status(big, 413, "oversized form body")


def check_api() -> None:
    r = request(EDGE, "GET", "/api/v1/health")
    expect_status(r, 200, "api health")
    expect(r.json() == {"status": "ok"}, "api health body")
    expect(r.header("content-type").startswith("application/json"), "api content type")
    expect("no-store" in r.header("cache-control"), "api cache-control")
    langs = request(EDGE, "GET", "/api/v1/languages")
    expect_status(langs, 200, "api languages")
    listed = as_dict(langs.json(), "api languages").get("languages", [])
    ids = [as_dict(lang, "language").get("id") for lang in listed] if isinstance(listed, list) else []
    expect("text" in ids and "python" in ids and len(ids) >= 30, "language list")
    expect_status(request(EDGE, "GET", "/api/v1/openapi.yaml"), 200, "openapi document")


def check_paste_lifecycle() -> None:
    ch = request(EDGE, "GET", "/api/v1/pow/challenge?scope=paste")
    expect_status(ch, 200, "pow challenge")
    challenge = as_dict(ch.json(), "pow challenge")
    nonce = solve(str(challenge["challenge"]), int(challenge["bits"]))
    marker = f"smoke-{int(time.time())}"
    content = f"{marker}\n<script>alert(1)</script>\nline three\n"
    body = {
        "title": "smoke <b>test</b>",
        "content": content,
        "syntax": "text",
        "expiry": "10m",
        "visibility": "public",
        "burn_after_read": False,
        "password": None,
        "encrypted": False,
        "comments_enabled": True,
        "pow": {"challenge": challenge["challenge"], "nonce": nonce},
    }
    encoded = json.dumps(body).encode()
    created = request(EDGE, "POST", "/api/v1/pastes", {"Content-Type": "application/json"}, encoded)
    wait = created.header("retry-after")
    if created.status == 429 and wait.isdigit() and int(wait) <= 30:
        time.sleep(int(wait) + 1)
        created = request(EDGE, "POST", "/api/v1/pastes", {"Content-Type": "application/json"}, encoded)
    if created.status == 429:
        raise CheckSkippedError(
            f"anonymous create budget of 127.0.0.1 spent, retry in {created.header('retry-after')}s"
        )
    expect_status(created, 201, "create paste")
    expect(bool(created.header("ratelimit-policy")), "ratelimit-policy header")
    payload = as_dict(created.json(), "create paste")
    paste_id = str(as_dict(payload.get("paste"), "paste")["id"])
    token = str(payload["delete_token"])
    expect(re.fullmatch(r"[0-9A-Za-z]{12}", paste_id) is not None, "paste id format")
    expect(token.startswith("dlt_"), "delete token format")
    raw = request(EDGE, "GET", f"/raw/{paste_id}")
    expect_status(raw, 200, "raw")
    expect(raw.body == content.encode(), "raw body is byte-exact")
    expect(raw.header("content-type") == "text/plain; charset=utf-8", "raw content type")
    expect(raw.header("content-security-policy").startswith("sandbox"), "raw sandbox CSP")
    expect(raw.header("x-content-type-options") == "nosniff", "raw nosniff")
    expect(raw.header("content-encoding") == "", "raw compressed")
    page = request(EDGE, "GET", f"/p/{paste_id}")
    expect_status(page, 200, "paste page")
    html = page.text()
    expect(marker in html, "paste page shows the content")
    expect("<script>alert(1)</script>" not in html, "paste content rendered as HTML")
    expect("<b>test</b>" not in html, "paste title rendered as HTML")
    check_embed(paste_id)
    check_share(paste_id)
    deleted = request(EDGE, "DELETE", f"/api/v1/pastes/{paste_id}", {"X-Delete-Token": token})
    expect_status(deleted, 204, "delete paste")
    expect_status(request(EDGE, "GET", f"/raw/{paste_id}"), 410, "raw after delete")


def anonymous_create(body: dict[str, Any]) -> Response:
    ch = request(EDGE, "GET", "/api/v1/pow/challenge?scope=paste")
    expect_status(ch, 200, "pow challenge")
    challenge = as_dict(ch.json(), "pow challenge")
    pow_solution = {
        "challenge": challenge["challenge"],
        "nonce": solve(str(challenge["challenge"]), int(challenge["bits"])),
    }
    raw = json.dumps({**body, "pow": pow_solution}).encode()
    created = request(EDGE, "POST", "/api/v1/pastes", {"Content-Type": "application/json"}, raw)
    if created.status == 429:
        raise CheckSkippedError(
            f"anonymous create budget of 127.0.0.1 spent, retry in {created.header('retry-after')}s"
        )
    return created


def field_codes(r: Response) -> dict[str, list[str]]:
    try:
        error = as_dict(r.json(), "error").get("error")
    except ValueError, CheckError:
        return {}
    fields = error.get("fields") if isinstance(error, dict) else None
    if not isinstance(fields, dict):
        return {}
    return {str(k): [str(c) for c in v] for k, v in fields.items() if isinstance(v, list)}


def check_protected_refuse_plaintext() -> None:
    base: dict[str, Any] = {
        "title": "",
        "content": f"smoke plaintext {secrets.token_hex(8)}\n",
        "syntax": "text",
        "expiry": "10m",
        "visibility": "unlisted",
        "burn_after_read": False,
        "encrypted": False,
        "comments_enabled": False,
    }
    for what, body, field_name in (
        ("an unlisted plaintext paste", base, "content"),
        ("a burn-after-read plaintext paste", {**base, "visibility": "public", "burn_after_read": True}, "content"),
        ("a server-side password", {**base, "visibility": "public", "password": "smoke-password-1"}, "password"),
    ):
        created = anonymous_create(body)
        if created.status == 201:
            token = str(as_dict(created.json(), "create").get("delete_token") or "")
            paste = as_dict(as_dict(created.json(), "create").get("paste"), "paste")
            request(EDGE, "DELETE", f"/api/v1/pastes/{paste['id']}", {"X-Delete-Token": token})
            raise CheckError(f"the server stored {what} it can read (STORAGE §2.3 requires e2e_required)")
        expect_status(created, 422, what)
        expect("e2e_required" in field_codes(created).get(field_name, []), f"{what}: no e2e_required on {field_name}")


def tier_expiry(core: Service, who: Who) -> str:
    limits = signed(core, "GET", "/account/limits", who)
    expect_status(limits, 200, "account limits")
    tier = as_dict(as_dict(limits.json(), "account limits").get("tier"), "tier")
    allowed = tier.get("expiries")
    if isinstance(allowed, list) and "10m" in allowed:
        return "10m"
    return str(tier.get("default_expiry") or "1d")


def user_pow(core: Service, who: Who) -> dict[str, str] | None:
    limits = as_dict(signed(core, "GET", "/account/limits", who).json(), "account limits")
    tier = limits.get("tier")
    if not isinstance(tier, dict) or tier.get("pow") != "required":
        return None
    ch = signed(core, "POST", "/pow/challenge", who, {"scope": "paste"})
    expect_status(ch, 200, "pow challenge")
    data = as_dict(ch.json(), "pow challenge")
    return {"challenge": str(data["challenge"]), "nonce": solve(str(data["challenge"]), int(data["bits"]))}


def unread(core: Service, who: Who) -> int:
    r = signed(core, "GET", "/notifications/count", who)
    expect_status(r, 200, "notification count")
    count = as_dict(r.json(), "notification count").get("unread")
    expect(isinstance(count, int), "notification count is not a number")
    return int(count) if isinstance(count, int) else 0


def check_round6_social() -> None:
    ids = accounts()
    core = service(CORE_INTERNAL, "DOXLAND-HMAC-SHA256", "DOXLAND_SMOKE_CORE")
    author = Who(user(ids, "mert_codes").actor, "mert_codes", "192.0.2.61")
    zoe = Who(user(ids, "zoe_writes").actor, "zoe_writes", "192.0.2.62")
    probe = signed(core, "GET", "/notifications/count", author)
    if probe.status == 404:
        raise CheckSkippedError("core does not serve the round 6 social routes yet")
    before = unread(core, author)
    marker = f"smoke-social-{secrets.token_hex(6)}"
    body = {
        "title": marker,
        "content": f"{marker}\nreactions, replies and follows\n",
        "syntax": "text",
        "display": "auto",
        "expiry": tier_expiry(core, author),
        "visibility": "public",
        "burn_after_read": False,
        "password": None,
        "encrypted": False,
        "comments_enabled": True,
        "max_views": None,
        "fork_of": None,
        "e2e": None,
        "pow": user_pow(core, author),
        "idempotency_key": None,
    }
    created = signed(core, "POST", "/pastes", author, body)
    wait = created.header("retry-after")
    if created.status == 429 and wait.isdigit() and int(wait) <= 30:
        time.sleep(int(wait) + 1)
        created = signed(core, "POST", "/pastes", author, {**body, "pow": user_pow(core, author)})
    if created.status == 429:
        raise CheckSkippedError(f"paste budget of mert_codes spent, retry in {created.header('retry-after')}s")
    expect_status(created, 201, "public paste by mert_codes")
    paste_id = str(as_dict(as_dict(created.json(), "create").get("paste"), "paste")["id"])
    try:
        own = signed(core, "POST", f"/pastes/{paste_id}/reactions", author, {"reaction": "plus", "on": True})
        expect(own.status == 403 and error_code(own) == "own_content", f"reacting to one's own paste: {own.status}")
        react = signed(core, "POST", f"/pastes/{paste_id}/reactions", zoe, {"reaction": "plus", "on": True})
        expect_status(react, 200, "reaction")
        state = as_dict(react.json(), "reaction")
        expect(
            as_dict(state.get("counts"), "counts").get("plus") == 1 and state.get("mine") == ["plus"], "reaction counts"
        )
        again = signed(core, "POST", f"/pastes/{paste_id}/reactions", zoe, {"reaction": "plus", "on": True})
        expect_status(again, 200, "repeated reaction")
        expect(
            as_dict(as_dict(again.json(), "reaction").get("counts"), "counts").get("plus") == 1,
            "a reaction counted twice",
        )
        top = signed(core, "POST", f"/pastes/{paste_id}/comments", zoe, {"body": f"{marker} nice"})
        expect_status(top, 201, "top-level comment")
        top_id = str(as_dict(as_dict(top.json(), "comment").get("comment"), "comment")["id"])
        reply = signed(
            core, "POST", f"/pastes/{paste_id}/comments", author, {"body": "thanks @zoe_writes", "parent_id": top_id}
        )
        expect_status(reply, 201, "reply")
        replied = as_dict(as_dict(reply.json(), "reply").get("comment"), "reply")
        expect(
            replied.get("parent_id") == top_id and replied.get("depth") == 1,
            "the reply is not threaded under its parent",
        )
        expect("zoe_writes" in (replied.get("mentions") or []), "the mention did not resolve")
        follow = signed(core, "POST", f"/users/{ids['mert_codes']}/follow", zoe, {"on": True})
        expect_status(follow, 200, "follow")
        expect(as_dict(follow.json(), "follow").get("following") is True, "follow state")
        wait_for(
            "mert_codes's comment and reaction notifications",
            lambda: True if unread(core, author) >= before + 2 else None,
            SOCIAL_SECONDS,
        )
        public = request(EDGE, "GET", f"/api/v1/pastes/{paste_id}")
        expect_status(public, 200, "public paste read")
        reactions = as_dict(as_dict(public.json(), "public paste").get("paste"), "paste").get("reactions")
        expect(reactions == {"plus": 1}, "the public API does not show the reaction count")
        if listening(CARDS):
            card = wait_for(
                "the preview card once the scanner has cleared the paste",
                lambda: served(f"/og/p/{paste_id}.png"),
                FLOW_SECONDS,
            )
            expect(card.body.startswith(PNG) and card.header("content-type") == "image/png", "the card is not a PNG")
            expect_status(request(EDGE, "GET", "/og/p/AAAAAAAAAAAA.png"), 404, "card of an unknown paste")
    finally:
        signed(core, "POST", f"/users/{ids['mert_codes']}/follow", zoe, {"on": False})
        signed(core, "POST", f"/pastes/{paste_id}/delete", author, {"delete_token": None})


def check_embed(paste_id: str) -> None:
    r = request(EDGE, "GET", f"/p/{paste_id}/embed", {"Accept-Language": "en"})
    expect_status(r, 200, "embed")
    csp = r.header("content-security-policy")
    for part in ("frame-ancestors *", "script-src 'none'", "form-action 'none'", "default-src 'none'"):
        expect(part in csp, f"embed CSP lacks {part}")
    expect(r.header("x-frame-options") == "", "the edge added X-Frame-Options to the embed")
    expect(r.header("cross-origin-resource-policy") == "cross-origin", "embed resource policy")
    expect(r.header("x-content-type-options") == "nosniff", "embed nosniff")
    expect(not any(name.lower() == "set-cookie" for name, _ in r.header_list), "embed sets a cookie")
    expect(b"<script" not in r.body.lower(), "embed markup carries a script")
    expect("cookie" not in r.header("vary").lower(), "embed varies on cookies")
    page = request(EDGE, "GET", f"/p/{paste_id}")
    expect(page.header("x-frame-options") == "DENY", "the paste page lost X-Frame-Options")


def check_share(paste_id: str) -> None:
    svg = request(EDGE, "GET", f"/p/{paste_id}/qr.svg")
    expect_status(svg, 200, "qr svg")
    expect(svg.header("content-type").startswith("image/svg+xml"), "qr svg content type")
    expect(svg.header("content-disposition").startswith("attachment"), "qr svg disposition")
    expect("no-store" in svg.header("cache-control"), "qr svg cache-control")
    expect(b"<script" not in svg.body.lower() and b"<style" not in svg.body.lower(), "qr svg is not inert")
    expect_status(request(EDGE, "GET", f"/raw/{paste_id}/rev/1"), 200, "raw revision 1")


def check_round3_routes() -> None:
    for path in ("/feed/recent.atom", "/stats", "/verify", "/trending", "/p/000000000000/embed"):
        r = request(EDGE, "POST", path, {"Content-Type": "application/x-www-form-urlencoded"}, b"x=1")
        expect_status(r, 405, f"POST {path}")
        expect(r.header("allow") == "GET, HEAD", f"POST {path} Allow header")
    feed = request(EDGE, "GET", "/feed/recent.atom", {"Accept-Encoding": "gzip", "Accept-Language": "en"})
    expect_status(feed, 200, "recent feed")
    expect(feed.header("content-type").startswith("application/atom+xml"), "feed content type")
    expect(not any(name.lower() == "set-cookie" for name, _ in feed.header_list), "feed sets a cookie")
    vary = ", ".join(value for name, value in feed.header_list if name.lower() == "vary").lower()
    expect("accept-language" in vary and "cookie" not in vary, f"feed vary is {vary!r}")
    expect(feed.header("content-encoding") == "gzip", "anonymous feed not compressed")
    expect(b"<feed" in gzip.decompress(feed.body), "feed body")
    expect("sandbox" in feed.header("content-security-policy"), "feed CSP")
    for path in ("/stats", "/verify", "/trending"):
        r = request(EDGE, "GET", path)
        expect_status(r, 200, path)
        expect(r.header("x-frame-options") == "DENY", f"{path} X-Frame-Options")
    expect_status(request(EDGE, "GET", "/api/v1/stats"), 200, "public statistics API")
    expect_status(request(EDGE, "GET", "/api/v1/trending?limit=5"), 200, "trending API")


ASSET_TYPES = {".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm"}


def check_assets() -> None:
    r = request(EDGE, "GET", "/build/integrity.json")
    expect_status(r, 200, "integrity manifest")
    expect(r.header("cache-control") == "no-cache", "integrity manifest cache-control")
    manifest = as_dict(r.json(), "integrity manifest")
    assets = manifest.get("assets")
    expect(isinstance(assets, list) and len(assets) > 0, "integrity manifest lists no assets")
    lines: list[str] = []
    for item in assets if isinstance(assets, list) else []:
        asset = as_dict(item, "integrity asset")
        path, digest = str(asset.get("path", "")), str(asset.get("sha256", ""))
        expect(re.fullmatch(r"/build/assets/[A-Za-z0-9._-]+", path) is not None, f"asset path {path!r}")
        got = request(EDGE, "GET", path)
        expect_status(got, 200, path)
        expect(hashlib.sha256(got.body).hexdigest() == digest, f"{path} differs from integrity.json")
        expect(got.header("cache-control") == "public, max-age=31536000, immutable", f"{path} caching")
        expect(got.header("x-content-type-options") == "nosniff", f"{path} nosniff")
        expect(got.header("cross-origin-resource-policy") == "same-origin", f"{path} resource policy")
        want = ASSET_TYPES.get(path[path.rfind(".") :])
        expect(want is None or got.header("content-type").startswith(want), f"{path} content type")
        lines.append(f"{digest} {path}\n")
    total = hashlib.sha256("".join(lines).encode("ascii")).hexdigest()
    expect(manifest.get("digest") == total, "integrity.json digest does not match its assets")


def check_compression() -> None:
    r = request(EDGE, "GET", "/archive", {"Accept-Encoding": "gzip"})
    expect_status(r, 200, "compressed archive")
    expect(r.header("content-encoding") == "gzip", "anonymous HTML not compressed")
    expect(b"<html" in gzip.decompress(r.body).lower(), "gzip body")
    r = request(EDGE, "GET", "/archive", {"Accept-Encoding": "br, gzip", "Cookie": "doxland_session=smoke"})
    expect(r.header("content-encoding") in {"br", "gzip"}, "HTML with a cookie not compressed")
    expect("accept-encoding" in r.joined("vary").lower(), "compressed HTML without Vary: Accept-Encoding")
    expect(r.header("x-doxland-compress") == "", "the internal compression marker reached the client")


def check_seeded() -> None:
    if os.environ.get("DOXLAND_SMOKE_SEEDED") != "1":
        raise CheckSkippedError("stack not seeded (stack.sh seed)")
    r = request(EDGE, "GET", "/")
    expect_status(r, 200, "home")
    expect("welcome to doxland" in r.text(), "seeded pinned paste missing from the home page")


def kind_items(kind: str) -> list[dict[str, Any]]:
    r = request(EDGE, "GET", f"/api/v1/pastes?kind={kind}&limit=50")
    expect_status(r, 200, f"public archive of kind {kind}")
    items = as_dict(r.json(), "archive page").get("items")
    expect(isinstance(items, list), "archive page items")
    listed = [as_dict(item, "archive item") for item in items] if isinstance(items, list) else []
    expect(all(item.get("kind") == kind for item in listed), f"the {kind} filter returned another kind")
    return listed


def check_round4() -> None:
    if os.environ.get("DOXLAND_SMOKE_SEEDED") != "1":
        raise CheckSkippedError("stack not seeded (stack.sh seed)")
    texts, codes = kind_items("text"), kind_items("code")
    expect(bool(texts) and bool(codes), "no seeded text or code paste in the public archive")
    paste_id, code_id = str(texts[0]["id"]), str(codes[0]["id"])
    expect(PASTE_ID.fullmatch(paste_id) is not None and PASTE_ID.fullmatch(code_id) is not None, "paste id format")
    page = request(EDGE, "GET", f"/p/{paste_id}", {"Accept-Language": "en"})
    expect_status(page, 200, "text paste page")
    expect(DOC.search(page.text()) is not None, "a text paste does not render div.doc")
    expect(CODE_TABLE.search(page.text()) is None, "a text paste renders the code table")
    as_code = request(EDGE, "GET", f"/p/{paste_id}/as/code", {"Accept-Language": "en"})
    expect_status(as_code, 200, "code view of a text paste")
    expect(CODE_TABLE.search(as_code.text()) is not None, "the code view lacks the code table")
    canonical = CANONICAL.search(as_code.text())
    expect(
        canonical is not None and canonical.group(1).endswith(f"/p/{paste_id}"),
        "the code view lacks its canonical link",
    )
    expect(NOINDEX.search(as_code.text()) is not None, "the code view is indexable")
    as_text = request(EDGE, "GET", f"/p/{paste_id}/as/text")
    expect(as_text.status in {200, 301}, f"text view: status {as_text.status}")
    expect(as_text.status == 200 or as_text.header("location").endswith(f"/p/{paste_id}"), "text view redirect")
    expect_status(request(EDGE, "GET", f"/p/{paste_id}/as/auto"), 404, "unknown view")
    refused = request(
        EDGE, "POST", f"/p/{paste_id}/as/code", {"Content-Type": "application/x-www-form-urlencoded"}, b"x=1"
    )
    expect(refused.status == 405 and refused.header("allow") == "GET, HEAD", "the edge let a write reach a view route")
    archive = request(EDGE, "GET", "/archive/kind/text", {"Accept-Language": "en"})
    expect_status(archive, 200, "/archive/kind/text")
    expect(f"/p/{code_id}" not in archive.text(), "the text archive lists a code paste")
    expect_status(request(EDGE, "GET", "/archive/kind/person"), 404, "unknown kind")
    api = request(EDGE, "GET", f"/api/v1/pastes/{paste_id}")
    expect_status(api, 200, "public paste read")
    body = as_dict(api.json(), "public paste read")
    paste = as_dict(body.get("paste"), "public paste")
    expect(paste.get("kind") == "text" and isinstance(paste.get("lang"), str), "the public paste lacks kind or lang")
    stats = as_dict(body.get("stats"), "public paste stats")
    expect(all(isinstance(stats.get(k), int) for k in STATS), "the public paste stats are incomplete")


def random_token(chars: int) -> str:
    return base64.urlsafe_b64encode(secrets.token_bytes(chars)).rstrip(b"=").decode()[:chars]


def check_round7_routes() -> None:
    upload = "00000000-0000-4000-8000-000000000001"
    r = request(EDGE, "PUT", f"/up/{upload}", {"Content-Range": "bytes 0-0/1"}, b"x")
    expect_status(r, 401, "a chunk without an upload token")
    expect(r.header("content-type").startswith("application/json"), "upload refusals answer JSON")
    expect(error_code(r) == "unauthorized", "upload refusal code")
    bearer = {"Authorization": f"Bearer {random_token(43)}"}
    r = request(EDGE, "PUT", f"/up/{upload}", bearer | {"Content-Range": "bytes 5-1/1"}, b"x")
    expect_status(r, 400, "a chunk with a malformed range")
    expect_status(request(EDGE, "GET", "/up"), 404, "/up without an id")
    r = request(EDGE, "GET", f"/e/{random_token(72)}", {"Authorization": "Bearer x"})
    expect_status(r, 404, "an unknown capability")
    r = request(EDGE, "GET", f"/i/{random_token(22)}/display")
    expect_status(r, 404, "an unknown serve tag")
    expect_status(request(EDGE, "GET", f"/i/{random_token(22)}/poster"), 404, "an unknown variant")
    expect_status(request(EDGE, "POST", f"/e/{random_token(72)}", {}, b"x"), 405, "a write to a capability")
    r = request(EDGE, "GET", "/dm/live")
    expect_status(r, 401, "the message stream without a token")
    r = request(EDGE, "GET", "/og/default.png")
    expect_status(r, 200, "the default preview image")
    expect(r.body.startswith(PNG) and r.header("content-type") == "image/png", "the default preview is a PNG")
    expect(r.header("content-encoding") == "", "the default preview was compressed")
    for path in ("/live", "/today", "/days", "/messages", "/crews/new"):
        got = request(EDGE, "GET", path)
        expect(got.status in {200, 302, 303, 404}, f"{path}: {got.status}")
    feed = request(EDGE, "GET", "/j/live/after/0", {"Accept": "application/json"})
    expect(feed.status in {200, 404}, f"live feed JSON: {feed.status}")
    if feed.status == 200:
        expect(feed.header("content-type").startswith("application/json"), "live feed content type")
    r = request(
        EDGE, "PUT", f"/up/{upload}", bearer | {"Content-Range": "bytes 0-0/1", "Cookie": "doxland_session=x"}, b"x"
    )
    if r.status == 401:
        raise CheckSkippedError("core does not serve /up/{id} yet (its API key check answered first)")
    expect(r.status in {404, 410}, f"an unknown upload answered {r.status}")


def check_child_safety_fake() -> None:
    token = os.environ.get("DOXLAND_SMOKE_CHILD_SAFETY_TOKEN", "")
    if len(token) < 32:
        raise CheckSkippedError("DOXLAND_SMOKE_CHILD_SAFETY_TOKEN is not set (run through stack.sh smoke)")
    if not listening(CHILD_SAFETY_CONTROL):
        raise CheckSkippedError("the child-safety fake is not running (stack.sh start childsafety)")
    expect_status(request(CHILD_SAFETY_CONTROL, "GET", "/state"), 404, "the fake's control API without its token")
    r = request(CHILD_SAFETY_CONTROL, "GET", "/state", {"Authorization": f"Bearer {token}"})
    expect_status(r, 200, "the fake's state")
    state = as_dict(r.json(), "fake state")
    expect(state.get("mode") == "ok", f"the fake is in mode {state.get('mode')!r}; reset it with POST /reset")
    metrics = request(SCANNER, "GET", "/metrics").text()
    expect("doxland_scanner_child_safety_up" in metrics, "the scanner exports no child-safety gauge")


def photo_paste_ids() -> list[str]:
    found: list[str] = []
    r = request(EDGE, "GET", "/api/v1/pastes?limit=100")
    if r.status != 200:
        return found
    items = as_dict(r.json(), "archive page").get("items")
    for item in items if isinstance(items, list) else []:
        paste = as_dict(item, "archive item")
        if isinstance(paste.get("photo_count"), int) and int(paste["photo_count"]) > 0:
            found.append(str(paste["id"]))
    return found


def check_public_photos() -> None:
    if os.environ.get("DOXLAND_SMOKE_SEEDED") != "1":
        raise CheckSkippedError("stack not seeded (stack.sh seed)")
    ids = photo_paste_ids()
    if not ids:
        raise CheckSkippedError("no public paste with photos yet (photos need core's media routes; stack.sh seed)")
    page = request(EDGE, "GET", f"/p/{ids[0]}", {"Accept-Language": "en"})
    expect_status(page, 200, "a paste with photos")
    serve = re.search(r"/i/([A-Za-z0-9_-]{22})/(thumb|medium|display|full)", page.text())
    expect(serve is not None, "the page of a public photo paste names no served photo")
    if serve is None:
        return
    r = request(EDGE, "GET", serve.group(0), {"Accept-Encoding": "gzip, br", "Cookie": "doxland_session=smoke"})
    expect_status(r, 200, "a public photo")
    expect(r.header("content-type") in {"image/jpeg", "image/webp"}, "photo content type")
    expect(r.header("x-content-type-options") == "nosniff", "photo nosniff")
    expect(r.header("content-security-policy") == MEDIA_CSP, "photo CSP")
    expect(r.header("cross-origin-resource-policy") == "same-origin", "photo resource policy")
    expect(r.header("referrer-policy") == "no-referrer", "photo referrer policy")
    expect(r.header("content-encoding") == "" and r.header("set-cookie") == "", "photo coding or cookie")


def nav_metric(result: str) -> int:
    body = request(EDGE_METRICS, "GET", "/metrics").text()
    found = re.search(rf'^doxland_edge_nav_cache_total{{result="{result}"}} (\d+)$', body, re.MULTILINE)
    return int(found.group(1)) if found else 0


def envelope(r: Response, path: str) -> dict[str, Any]:
    expect(r.header("x-doxland-nav") == "1", f"{path}: envelope without X-Doxland-Nav")
    expect(r.header("x-content-type-options") == "nosniff", f"{path}: envelope without nosniff")
    expect(
        r.header("content-security-policy") == NAV_POLICY,
        f"{path}: envelope policy {r.header('content-security-policy')!r}",
    )
    expect("X-Doxland-Nav" in r.joined("vary"), f"{path}: envelope without Vary: X-Doxland-Nav")
    expect(
        r.header("cache-control") in {"private, no-cache", "no-store, private"},
        f"{path}: cache {r.header('cache-control')}",
    )
    body = as_dict(json.loads(r.body), f"{path} envelope")
    expect(list(body) == NAV_MEMBERS, f"{path}: envelope members {list(body)}")
    expect(body["v"] == 1 and body["url"] == path and isinstance(body["main"], str), f"{path}: envelope values")
    return body


def check_nav_protocol() -> None:
    first = request(EDGE, "GET", "/browse", NAV_HEADERS)
    expect_status(first, 200, "a fragment request")
    if not first.header("content-type").startswith(NAV_TYPE):
        raise CheckSkippedError("web does not answer envelopes yet")
    envelope(first, "/browse")
    for name, headers in (
        ("a top-level navigation", NAV_HEADERS | {"Sec-Fetch-Dest": "document"}),
        ("another protocol version", NAV_HEADERS | {"X-Doxland-Nav": "2"}),
        ("a plain request", {}),
    ):
        r = request(EDGE, "GET", "/browse", headers)
        expect(r.header("content-type").startswith("text/html"), f"{name} got {r.header('content-type')}")
        expect("X-Doxland-Nav" in r.joined("vary"), f"{name}: page without Vary: X-Doxland-Nav")
    paste = seeded_public_id()
    refused = request(EDGE, "GET", f"/p/{paste}", NAV_HEADERS | {"X-Doxland-Nav-Purpose": "prefetch"})
    expect_status(refused, 204, "the prefetch of a paste page")
    expect(refused.header("x-doxland-nav-prefetch") == "refused", "a refused prefetch must say so")
    raw = request(WEB, "GET", "/browse", NAV_HEADERS | {"Host": "127.0.0.1:21080"})
    if "s-maxage" in raw.header("cache-control"):
        hits = nav_metric("hit")
        again = request(EDGE, "GET", "/browse", NAV_HEADERS)
        expect(again.header("x-request-id") != first.header("x-request-id"), "a cached envelope reused a request id")
        expect(nav_metric("hit") > hits, "a second public envelope was not answered from the edge cache")
        expect(again.header("cache-control") == "private, no-cache", "a cached envelope must stay private for browsers")


def precompressed_served() -> int:
    body = request(EDGE_METRICS, "GET", "/metrics").text()
    found = re.search(r'^doxland_edge_precompressed_total{result="served"} (\d+)$', body, re.MULTILINE)
    return int(found.group(1)) if found else 0


def check_precompressed_assets() -> None:
    manifest = as_dict(request(EDGE, "GET", "/build/integrity.json").json(), "integrity manifest")
    assets = manifest.get("assets")
    expect(isinstance(assets, list), "integrity manifest without assets")
    scripts = [str(a["path"]) for a in assets or [] if isinstance(a, dict) and str(a.get("path", "")).endswith(".js")]
    expect(len(scripts) > 0, "no script in the integrity manifest")
    path = scripts[0]
    expect_status(request(EDGE, "GET", path + ".br"), 404, "a direct request for a Brotli sibling")
    plain = request(EDGE, "GET", path, {"Accept-Encoding": "identity"})
    expect_status(plain, 200, f"{path} without compression")
    before = precompressed_served()
    br = request(EDGE, "GET", path, {"Accept-Encoding": "br"})
    expect_status(br, 200, f"{path} with Brotli")
    expect(br.header("content-encoding") == "br", f"{path}: Brotli not served")
    expect("Accept-Encoding" in br.joined("vary"), f"{path}: Brotli answer without Vary")
    expect(br.header("cache-control") == "public, max-age=31536000, immutable", f"{path}: Brotli answer cache policy")
    expect(len(br.body) < len(plain.body), f"{path}: the Brotli answer is not smaller")
    if precompressed_served() <= before:
        raise CheckSkippedError("the client build has no .br sibling for this asset (stack.sh build client)")


def check_round8_routes() -> None:
    for path in ("/friends/zoe_writes/request", f"/groups/{GROUP_ID}/mute", "/admin/groups/" + GROUP_ID + "/close"):
        expect_status(request(EDGE, "GET", path), 405, f"a read of the write route {path}")
    for path in ("/account/keyring/wrap", f"/groups/{GROUP_ID}", "/crew/ndl/chat", "/rules"):
        expect_status(request(EDGE, "POST", path, {}, b""), 405, f"a write to the read route {path}")
    for path in ("/friends", "/groups", "/groups/invites", "/account/friends"):
        r = request(EDGE, "GET", path)
        expect(r.status in {302, 303, 404}, f"{path} for a guest answered {r.status}")
    wrap = request(EDGE, "GET", "/account/keyring/wrap", {"Sec-Fetch-Site": "same-origin"})
    expect(wrap.status != 200, "the keyring wrap answered a guest")
    rules = request(EDGE, "GET", "/rules")
    if rules.status == 404:
        raise CheckSkippedError("web does not serve /rules yet")
    expect_status(rules, 200, "/rules")
    expect("<main" in rules.text(), "/rules is not a page")


def check_tgbot_round8() -> None:
    if not listening(TG_METRICS):
        raise CheckSkippedError("tgbot is not running")
    body = request(TG_METRICS, "GET", "/metrics").text()
    for name in ("doxland_tg_notify_total", "doxland_tg_notify_dropped_total"):
        expect(f"# TYPE {name} counter" in body, f"tgbot does not export {name} (stack.sh build tgbot, restart tgbot)")


def onion_host() -> str:
    host = os.environ.get("DOXLAND_SMOKE_ONION_HOST", "")
    if re.fullmatch(r"[a-z2-7]{55}d\.onion", host) is None:
        raise CheckSkippedError("no onion host in edge.env (stack.sh start adds the QA one)")
    return host


def via_onion(host: str, method: str, path: str, circuit: str = CIRCUIT) -> Response:
    return request(EDGE, method, path, {"Host": host, "X-Forwarded-For": circuit})


def expect_onion_only(r: Response, host: str, what: str, clear_text: bool = False) -> None:
    text = r.text()
    expect(clear_text or f"127.0.0.1:{EDGE}" not in text, f"{what} names the clearnet origin")
    for url in ABSOLUTE_URL.findall(text):
        expect(url == f"http://{host}" or url.startswith((f"http://{host}/", "https://t.me/")), f"{what} links {url}")
    expect(not r.header("strict-transport-security"), f"{what} sends HSTS")
    expect(not r.header("onion-location"), f"{what} sends Onion-Location")


def onion_paste(host: str) -> str:
    listed = via_onion(host, "GET", "/api/v1/pastes?limit=1")
    if listed.status == 400:
        raise CheckSkippedError("the edge does not serve the onion yet (stack.sh build edge, restart edge)")
    expect_status(listed, 200, "onion archive")
    items = as_dict(listed.json(), "onion archive").get("items")
    if not isinstance(items, list) or not items:
        raise CheckSkippedError("no public paste to read (stack.sh seed)")
    paste = as_dict(items[0], "onion archive item")
    paste_id = str(paste["id"])
    expect(paste.get("url") == f"http://{host}/p/{paste_id}", f"onion API url {paste.get('url')}")
    expect(paste.get("raw_url") == f"http://{host}/raw/{paste_id}", f"onion API raw_url {paste.get('raw_url')}")
    single = as_dict(via_onion(host, "GET", f"/api/v1/pastes/{paste_id}").json(), "onion API paste")
    expect(as_dict(single.get("paste"), "paste").get("url") == f"http://{host}/p/{paste_id}", "onion API paste url")
    return paste_id


def check_onion() -> None:
    host = onion_host()
    paste_id = onion_paste(host)
    for path in ("/", f"/p/{paste_id}", "/onion", "/verify", "/rules"):
        r = via_onion(host, "GET", path)
        expect_status(r, 200, f"onion {path}")
        expect_onion_only(r, host, f"onion {path}", clear_text=path == "/onion")
    expect(f'content="http://{host}/og/' in via_onion(host, "GET", "/").text(), "onion og:image")
    for view in ("text", "code"):
        r = via_onion(host, "GET", f"/p/{paste_id}/as/{view}")
        if r.status == 301:
            expect(r.header("location") == f"http://{host}/p/{paste_id}", f"onion /as/{view} leaves the onion")
            continue
        expect_status(r, 200, f"onion /as/{view}")
        found = CANONICAL.search(r.text())
        expect(found is not None and found.group(1) == f"http://{host}/p/{paste_id}", f"onion /as/{view} canonical")
    health = via_onion(host, "GET", "/api/v1/health")
    expect_status(health, 200, "onion API health")
    expect(not health.header("strict-transport-security") and not health.header("onion-location"), "onion API headers")
    expect_status(request(EDGE, "GET", "/", {"Host": host}), 400, "the onion host without a circuit address")
    expect_status(via_onion(host, "GET", "/", "203.0.113.9"), 400, "the onion host with a clearnet client")
    expect_status(request(EDGE, "GET", "/", {"X-Forwarded-For": CIRCUIT}), 400, "a circuit address on the clearnet")
    rules = request(EDGE, "GET", "/rules")
    expect(
        rules.header("onion-location") == f"http://{host}/rules",
        f"clearnet Onion-Location {rules.header('onion-location')!r}",
    )
    expect(not request(EDGE, "GET", "/api/v1/health").header("onion-location"), "an API answer carries Onion-Location")


CHECKS: list[tuple[str, Callable[[], None]]] = [
    ("edge health, readiness and metrics", check_edge_health),
    ("core health, readiness, metrics and signature gate", check_core_health),
    ("scanner health, readiness and metrics", check_scanner_health),
    ("web health", check_web_health),
    ("HTML security headers via the edge", check_html_headers),
    ("public pages via the edge", check_pages),
    ("clean URLs", check_clean_urls),
    ("edge refusals", check_edge_refusals),
    ("public API", check_api),
    ("paste lifecycle, embed and share page with proof-of-work", check_paste_lifecycle),
    ("protected pastes: the server refuses plaintext and passwords", check_protected_refuse_plaintext),
    ("compression policy", check_compression),
    ("round 3 routes via the edge", check_round3_routes),
    ("client bundle integrity via the edge", check_assets),
    ("seeded content", check_seeded),
    ("plain text first: views, kind filters and statistics", check_round4),
    ("round 6: reactions, replies, mentions, follows, notifications and cards", check_round6_social),
    ("pay, tgbot and the QA fakes: health, signatures and control tokens", check_payment_services),
    ("crypto purchase over the fake chain (Polygon USDT), rank push and refund", check_crypto_purchase),
    ("Stars purchase over the fake Bot API, refund through the bot", check_stars_purchase),
    ("channel announcement of a clean public paste and its retraction", check_channel_announcement),
    (
        "round 7 routes: uploads, capabilities, served photos, the message stream and the default card",
        check_round7_routes,
    ),
    ("the QA child-safety fake and the scanner's provider gauge", check_child_safety_fake),
    ("public photos through the edge with their fixed headers", check_public_photos),
    ("round 8: the fragment protocol through the edge, refused prefetches and the micro-cache", check_nav_protocol),
    ("round 8: precompressed assets served by the edge", check_precompressed_assets),
    ("round 8: friends, groups, rules, the keyring wrap and their methods at the edge", check_round8_routes),
    ("round 8: tgbot notice metrics for groups and friends", check_tgbot_round8),
    (
        "onion origin: binding to the circuit range, its own URLs and headers, Onion-Location on the clearnet",
        check_onion,
    ),
]


def stack(*args: str) -> None:
    done = subprocess.run([str(STACK), *args], capture_output=True, timeout=600, check=False)
    if done.returncode != 0:
        raise CheckError(f"stack.sh {' '.join(args)} failed")


def restart(part: str) -> None:
    stack("start", part)
    stack("wait", "--timeout", str(DRILL_SECONDS), part)


def seeded_public_id() -> str:
    r = request(EDGE, "GET", "/api/v1/pastes?limit=1")
    expect_status(r, 200, "public archive")
    items = as_dict(r.json(), "archive page").get("items")
    expect(isinstance(items, list) and len(items) > 0, "no public paste to read (stack.sh seed)")
    return str(as_dict(items[0] if isinstance(items, list) else None, "archive item")["id"])


def sealed_read(paste_id: str) -> Response | None:
    reply = request(EDGE, "GET", f"/api/v1/pastes/{paste_id}")
    return reply if reply.status == 503 else None


def drill_keyd_sealed() -> None:
    paste_id = seeded_public_id()
    stack("keyd-ctl", "seal")
    try:
        r = wait_for("core to notice the sealed key service", lambda: sealed_read(paste_id), SEAL_NOTICE_SECONDS)
        expect_status(r, 503, "a sealed read while the key service is sealed")
        expect(error_code(r) == "keys_unavailable", f"sealed read code {error_code(r)!r}")
        expect(r.header("retry-after").isdigit(), "sealed read without Retry-After")
        expect_status(request(EDGE, "GET", "/tos"), 200, "a static page while the key service is sealed")
    finally:
        stack("keyd-ctl", "unseal")
    wait_for(
        "the read after unsealing",
        lambda: True if request(EDGE, "GET", f"/api/v1/pastes/{paste_id}").status == 200 else None,
        DRILL_SECONDS,
    )


def drill_scanner_down() -> None:
    stack("stop", "scanner")
    try:
        body = {
            "title": f"drill {secrets.token_hex(4)}",
            "content": f"drill {secrets.token_hex(8)}",
            "syntax": "text",
            "visibility": "public",
            "burn_after_read": False,
            "encrypted": False,
            "comments_enabled": False,
        }
        r = anonymous_create(body)
        expect_status(r, 201, "a public paste while the scanner is down")
        paste_id = str(as_dict(as_dict(r.json(), "created").get("paste"), "paste")["id"])
        time.sleep(3)
        for path in ("/j/recent", "/j/live/after/0"):
            listed = request(EDGE, "GET", path).text()
            expect(paste_id not in listed, f"an unchecked paste was discoverable at {path} while the scanner was down")
    finally:
        restart("scanner")
    wait_for(
        "the drill paste to be checked and become discoverable",
        lambda: True if paste_id in request(EDGE, "GET", "/j/recent").text() else None,
        DRILL_SECONDS,
    )


def drill_media_down() -> None:
    stack("stop", "media")
    try:
        expect_status(request(EDGE, "GET", "/archive"), 200, "pages while the media worker is down")
        expect_status(request(EDGE, "GET", "/api/v1/health"), 200, "the API while the media worker is down")
    finally:
        restart("media")


def drill_simple(part: str, path: str) -> Callable[[], None]:
    def run() -> None:
        stack("stop", part)
        try:
            expect_status(request(EDGE, "GET", path), 200, f"{path} while {part} is down")
            expect_status(request(EDGE, "GET", "/archive"), 200, f"the archive while {part} is down")
        finally:
            restart(part)
        expect_status(request(EDGE, "GET", path), 200, f"{path} after {part} came back")

    return run


ZERO_RUN = re.compile(r"^\s+(\w+) zero since (\d+) \(\d+ s\)$", re.MULTILINE)
RETIRING = re.compile(r"^kek (\d+): retiring since \d+$", re.MULTILINE)


def keyd_status() -> str:
    done = subprocess.run([str(STACK), "keyd-ctl", "status"], capture_output=True, timeout=60, check=False, text=True)
    if done.returncode != 0:
        raise CheckError("stack.sh keyd-ctl status failed")
    return done.stdout


def zero_runs(status: str) -> dict[tuple[str, str], int]:
    runs: dict[tuple[str, str], int] = {}
    blocks = re.split(r"^(?=kek \d+: )", status, flags=re.MULTILINE)
    for block in blocks:
        head = RETIRING.match(block)
        if head is None:
            continue
        for principal, since in ZERO_RUN.findall(block):
            runs[(head.group(1), principal)] = int(since)
    return runs


def drill_kek_restart() -> None:
    before = zero_runs(keyd_status())
    if not before:
        raise CheckSkippedError(
            "keyd reports no zero runs of a retiring generation (rotate one and let the rewrap jobs report)"
        )
    restart("keyd")
    after: dict[tuple[str, str], int] = {}

    def settled() -> bool | None:
        nonlocal after
        after = zero_runs(keyd_status())
        return True if set(before) <= set(after) else None

    wait_for("every zero run to be reported again after the restart", settled, DRILL_SECONDS * 15)
    moved = [k for k, since in before.items() if after[k] != since]
    if moved:
        generation, principal = moved[0]
        raise CheckError(f"{len(moved)} zero runs started again with keyd (first: kek {generation}, {principal})")


DRILLS: list[tuple[str, Callable[[], None]]] = [
    ("key service sealed: sealed reads answer 503 keys_unavailable, static pages render", drill_keyd_sealed),
    ("scanner down: new public pastes stay out of discovery and the live feed until checked", drill_scanner_down),
    ("media worker down: pages and the API keep answering", drill_media_down),
    ("valkey down: pages fall back", drill_simple("valkey", "/")),
    ("pay down: everything else works", drill_simple("pay", "/")),
    ("tgbot down: everything else works", drill_simple("tgbot", "/")),
]


NAMED_DRILLS: dict[str, list[tuple[str, Callable[[], None]]]] = {
    "kek-restart": [("the key retirement wait survives a key service restart", drill_kek_restart)],
}


def main() -> int:
    failures = 0
    skipped = 0
    args = sys.argv[1:]
    if len(args) == 2 and args[0] == "--drill" and args[1] in NAMED_DRILLS:
        checks = NAMED_DRILLS[args[1]]
    else:
        checks = DRILLS if args == ["--drills"] else CHECKS
    for name, fn in checks:
        try:
            fn()
        except CheckSkippedError as exc:
            skipped += 1
            sys.stdout.write(f"skip  {name}: {exc}\n")
        except CheckError as exc:
            failures += 1
            sys.stdout.write(f"FAIL  {name}: {exc}\n")
        except (ValueError, KeyError, TypeError) as exc:
            failures += 1
            sys.stdout.write(f"FAIL  {name}: unexpected response ({type(exc).__name__})\n")
        else:
            sys.stdout.write(f"ok    {name}\n")
    passed = len(checks) - failures - skipped
    sys.stdout.write(f"smoke: {passed}/{len(checks)} checks passed, {skipped} skipped\n")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
