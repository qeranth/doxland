import base64
import hashlib
import hmac
import http.client
import json
import os
import re
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import Any
from urllib.parse import urlencode, urlsplit

FRONT_PORT = 21443
WEB_PROD = 21086
DEV_EDGE = 21080
EDGE_PROD = 21087
EDGE_PROD_METRICS = 21088
CIRCUIT = "fc00:dead:beef:4dad::1:2"
ABSOLUTE_URL = re.compile(r'\b(?:href|src|content|action)="([a-z][a-z0-9+.-]*:[^"]*)"', re.IGNORECASE)
SESSION_COOKIE = "__Host-doxland_session"
NAV_HEADERS = {
    "X-Doxland-Nav": "1",
    "X-Doxland-Nav-Purpose": "navigate",
    "Sec-Fetch-Dest": "empty",
    "Accept": "application/vnd.doxland.nav+json",
}
BAD_STATUSES = {400, 419}
TRACE = re.compile(rb"Stack trace|vendor/laravel|Whoops|#0 /|\.php:\d+|Illuminate\\")
PUBLIC_TYPES = {
    ".png": "image/png",
    ".svg": "image/svg+xml",
    ".ico": "image/x-icon",
    ".webmanifest": "application/manifest+json",
    ".txt": "text/plain",
    ".js": "text/javascript",
    ".css": "text/css",
    ".wasm": "application/wasm",
    ".woff2": "font/woff2",
    ".json": "application/json",
}
SKIPPED_ROUTES = re.compile(r"^(_internal|up$|logout$|login/passkey|j/dm/live|dm/live|feed/|prefs/)")
IMMUTABLE = "public, max-age=31536000, immutable"
MAX_ROUTES = 600
MAX_BUDGET_WAIT = 180


class CheckError(Exception):
    pass


class CheckSkippedError(Exception):
    pass


def expect(cond: bool, message: str) -> None:
    if not cond:
        raise CheckError(message)


def env(name: str) -> str:
    value = os.environ.get(name, "")
    if not value:
        raise CheckError(f"{name} is not set (run through stack.sh smoke --prod)")
    return value


HOST = os.environ.get("DOXLAND_SMOKE_PROD_HOST", "localhost:21443")
DOMAIN = HOST.split(":", 1)[0]


@dataclass
class Response:
    status: int
    headers: list[tuple[str, str]]
    body: bytes

    def header(self, name: str) -> str:
        return ", ".join(v for k, v in self.headers if k.lower() == name.lower())

    def text(self) -> str:
        return self.body.decode("utf-8", "replace")

    def json(self) -> Any:
        return json.loads(self.body)


def tls_context() -> ssl.SSLContext:
    ctx = ssl.create_default_context(cafile=env("DOXLAND_SMOKE_PROD_CERT"))
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.set_alpn_protocols(["http/1.1"])
    return ctx


class FrontConnection(http.client.HTTPSConnection):
    def connect(self) -> None:
        sock = socket.create_connection(("127.0.0.1", FRONT_PORT), self.timeout)
        self.sock = tls_context().wrap_socket(sock, server_hostname=DOMAIN)


def send(
    conn: http.client.HTTPConnection, method: str, path: str, headers: dict[str, str], body: bytes | None
) -> Response:
    try:
        conn.request(method, path, body=body, headers=headers)
        resp = conn.getresponse()
        return Response(resp.status, resp.getheaders(), resp.read())
    except (OSError, http.client.HTTPException) as exc:
        raise CheckError(f"{method} {path}: {type(exc).__name__}") from None
    finally:
        conn.close()


def front(method: str, path: str, headers: dict[str, str] | None = None, body: bytes | None = None) -> Response:
    conn = FrontConnection(HOST, FRONT_PORT, timeout=30)
    return send(conn, method, path, {"Host": HOST, "Accept-Encoding": "identity", **(headers or {})}, body)


def plain(port: int, method: str, path: str, headers: dict[str, str]) -> Response:
    return send(http.client.HTTPConnection("127.0.0.1", port, timeout=30), method, path, headers, None)


def onion_host() -> str:
    host = os.environ.get("DOXLAND_SMOKE_ONION_HOST", "")
    if re.fullmatch(r"[a-z2-7]{55}d\.onion", host) is None:
        raise CheckSkippedError("no onion host in edge.env (stack.sh start adds the QA one)")
    return host


def via_onion(host: str, method: str, path: str, headers: dict[str, str], body: bytes | None) -> Response:
    conn = http.client.HTTPConnection("127.0.0.1", EDGE_PROD, timeout=30)
    merged = {"Host": host, "X-Forwarded-For": CIRCUIT, "Accept-Encoding": "identity", **headers}
    return send(conn, method, path, merged, body)


@dataclass
class Browser:
    cookies: dict[str, str] = field(default_factory=dict)
    attributes: dict[str, str] = field(default_factory=dict)
    onion: str = ""

    def request(
        self, method: str, path: str, headers: dict[str, str] | None = None, body: bytes | None = None
    ) -> Response:
        merged = dict(headers or {})
        if self.cookies:
            merged["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        r = via_onion(self.onion, method, path, merged, body) if self.onion else front(method, path, merged, body)
        for name, value in r.headers:
            if name.lower() != "set-cookie":
                continue
            pair, _, attrs = value.partition(";")
            key, _, val = pair.partition("=")
            key = key.strip()
            self.attributes[key] = attrs.strip()
            if val == "" or "max-age=0" in attrs.lower() or "expires=thu, 01 jan 1970" in attrs.lower():
                self.cookies.pop(key, None)
            else:
                self.cookies[key] = val
        return r

    def get(self, path: str, headers: dict[str, str] | None = None) -> Response:
        return self.request("GET", path, headers)

    def post_form(self, path: str, fields: dict[str, str], headers: dict[str, str] | None = None) -> Response:
        body = urlencode(fields).encode()
        merged = {
            "Content-Type": "application/x-www-form-urlencoded",
            "Origin": f"http://{self.onion}" if self.onion else f"https://{HOST}",
            "Sec-Fetch-Site": "same-origin",
            **(headers or {}),
        }
        return self.request("POST", path, merged, body)


class Forms(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.forms: list[dict[str, Any]] = []
        self.current: dict[str, Any] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        a = {k: v or "" for k, v in attrs}
        if tag == "form":
            self.current = {
                "action": a.get("action", ""),
                "method": a.get("method", "get").lower(),
                "fields": {},
                "attrs": a,
            }
            self.forms.append(self.current)
        elif self.current is not None and tag in {"input", "textarea", "select"} and a.get("name"):
            kind = a.get("type", "text")
            if "disabled" in a or (kind in {"checkbox", "radio"} and "checked" not in a):
                return
            self.current["fields"].setdefault(a["name"], a.get("value", ""))

    def handle_endtag(self, tag: str) -> None:
        if tag == "form":
            self.current = None


def forms(html: str) -> list[dict[str, Any]]:
    parser = Forms()
    parser.feed(html)
    return parser.forms


def form(html: str, action: str) -> dict[str, Any]:
    for f in forms(html):
        if urlsplit(f["action"]).path == action and f["method"] == "post":
            return f
    raise CheckError(f"no POST form to {action}")


def local_path(location: str) -> str:
    parts = urlsplit(location)
    if parts.netloc and parts.netloc != HOST:
        raise CheckError(f"redirect to another host: {parts.netloc}")
    return parts.path + (f"?{parts.query}" if parts.query else "")


def leading_zero_bits(digest: bytes) -> int:
    return len(digest) * 8 - int.from_bytes(digest, "big").bit_length()


def solve(challenge: str, bits: int) -> str:
    nonce = 0
    while leading_zero_bits(hashlib.sha256(f"{challenge}:{nonce}".encode()).digest()) < bits:
        nonce += 1
    return str(nonce)


def credentials() -> dict[str, str]:
    path = Path(env("DOXLAND_SMOKE_CREDENTIALS"))
    if not path.is_file():
        raise CheckSkippedError("the stack is not seeded (stack.sh seed)")
    values: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        name, sep, value = line.partition("=")
        if sep:
            values[name] = value
    return values


def account(role: str) -> tuple[str, str]:
    values = credentials()
    for prefix in ("DOXLAND_QA_USER_1", "DOXLAND_QA_ADMIN", "DOXLAND_QA_MODERATOR"):
        if values.get(f"{prefix}_ROLE") == role or (role == "user" and prefix == "DOXLAND_QA_USER_1"):
            return values[f"{prefix}_USERNAME"], values[f"{prefix}_PASSWORD"]
    raise CheckSkippedError(f"no seeded {role} account")


def totp(secret: str) -> str:
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    digest = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    code = (struct.unpack(">I", digest[offset : offset + 4])[0] & 0x7FFFFFFF) % 1_000_000
    return f"{code:06d}"


def proof(username: str, password: str) -> str:
    tool = Path(env("DOXLAND_SMOKE_PROOF_TOOL"))
    done = subprocess.run(
        [str(tool)],
        input=json.dumps({"username": username, "password": password}).encode(),
        capture_output=True,
        timeout=60,
        check=False,
    )
    if done.returncode != 0:
        raise CheckError("the account proof tool failed")
    return str(json.loads(done.stdout)["proof"])


def sign_in(role: str, nav: bool = False) -> Browser:
    username, password = account(role)
    b = Browser()
    page = b.get("/login")
    expect(page.status == 200, f"/login: {page.status}")
    f = form(page.text(), "/login")
    fields = dict(f["fields"])
    fields.update({"username": username, "password_proof": proof(username, password)})
    r = b.post_form("/login", fields, NAV_HEADERS if nav else None)
    expect(r.status not in BAD_STATUSES and r.status < 500, f"sign-in post answered {r.status}")
    location = r.header("location") or r.header("x-doxland-nav-location")
    if re.search(r"/(2fa|two[-_]factor)\b", location):
        values = credentials()
        secret = values[f"DOXLAND_QA_{role.upper()}_TOTP_SECRET"]
        step = b.get(local_path(location))
        expect(step.status == 200, f"second factor page: {step.status}")
        challenge = next((f for f in forms(step.text()) if f["method"] == "post" and "code" in f["fields"]), None)
        if challenge is None:
            raise CheckError("no second factor form")
        fields = dict(challenge["fields"])
        fields["code"] = totp(secret)
        r = b.post_form(urlsplit(challenge["action"]).path, fields)
        expect(r.status in {302, 303}, f"second factor post answered {r.status}")
    expect(SESSION_COOKIE in b.cookies, f"no {SESSION_COOKIE} cookie after signing in as {role}")
    me = b.get("/account")
    expect(me.status == 200, f"/account as {role}: {me.status}")
    return b


def check_tls_and_alpn() -> None:
    ctx = ssl.create_default_context(cafile=env("DOXLAND_SMOKE_PROD_CERT"))
    ctx.set_alpn_protocols(["h2", "http/1.1"])
    with (
        socket.create_connection(("127.0.0.1", FRONT_PORT), timeout=10) as raw,
        ctx.wrap_socket(raw, server_hostname=DOMAIN) as tls,
    ):
        expect(tls.version() in {"TLSv1.2", "TLSv1.3"}, f"TLS version {tls.version()}")
        expect(tls.selected_alpn_protocol() == "h2", "the front does not offer HTTP/2 like Apache")
    r = front("GET", "/healthz")
    expect(r.status == 200, f"/healthz through the front: {r.status}")


def check_front_rules() -> None:
    expect(front("GET", "/", {"Host": "evil.example"}).status == 403, "another Host is not refused by the front")
    r = front("GET", "/archive?x=1", {"Host": f"www.{HOST}"})
    expect(r.status == 301, f"www answered {r.status}")
    expect(r.header("location") == f"https://{HOST}/archive?x=1", f"www redirects to {r.header('location')}")
    for path in ("/readyz", "/up", "/_internal/metrics", "/a/index.php"):
        expect(front("GET", path).status == 403, f"{path} is not refused by the front")
    raw = front("GET", "/search/a|b")
    expect(raw.status == 200, f"a raw | in the path answered {raw.status} through the front (Apache re-encodes it)")


def check_web_host_guard() -> None:
    good = plain(WEB_PROD, "GET", "/up", {"Host": HOST, "X-Forwarded-Proto": "https"})
    expect(good.status == 200, f"web-prod /up with the right host: {good.status}")
    bad = plain(WEB_PROD, "GET", "/", {"Host": "evil.example", "X-Forwarded-Proto": "https"})
    expect(bad.status == 400, f"web-prod answered {bad.status} for another Host, want 400")


def check_headers_and_errors() -> None:
    r = front("GET", "/")
    expect(r.status == 200, f"home: {r.status}")
    expect("max-age=" in r.header("strict-transport-security"), "no HSTS")
    csp = r.header("content-security-policy")
    for part in ("font-src 'self'", "require-trusted-types-for 'script'", "trusted-types ", "frame-ancestors 'none'"):
        expect(part in csp, f"home CSP lacks {part}")
    expect(not r.header("x-powered-by") and not r.header("server"), "server software leaks")
    missing = front("GET", "/p/000000000000")
    expect(missing.status == 404, f"unknown paste: {missing.status}")
    expect(TRACE.search(missing.body) is None, "the 404 page shows a trace")
    expect("content-security-policy" in {k.lower() for k, _ in missing.headers}, "the 404 page has no CSP")
    bad = front("GET", "/api/v1/pastes/x/y/z/w/v")
    expect(bad.status in {400, 404}, f"unknown API path: {bad.status}")
    expect(TRACE.search(bad.body) is None, "an API error shows a trace")


def check_caches() -> None:
    cache = Path(env("DOXLAND_SMOKE_PROD_CACHE"))
    root = Path(env("DOXLAND_SMOKE_ROOT"))
    for name in ("config.php", "routes-v7.php", "events.php"):
        expect((cache / name).is_file(), f"web-prod has no {name} cache")
    routes = (cache / "routes-v7.php").stat().st_mtime
    stale = [p.name for p in (root / "web" / "routes").glob("*.php") if p.stat().st_mtime > routes]
    expect(not stale, f"routes changed after the cache was built ({', '.join(stale)}); stack.sh restart web-prod")
    expect(
        not (root / "web" / "bootstrap" / "cache" / "routes-v7.php").exists(),
        "a route cache in web/bootstrap/cache would freeze the dev web",
    )


def public_files(root: Path) -> list[str]:
    public = root / "web" / "public"
    out = []
    for p in sorted(public.rglob("*")):
        rel = p.relative_to(public).as_posix()
        if p.is_file() and not rel.startswith("build/") and rel != "index.php" and not p.name.startswith("."):
            out.append("/" + rel)
    return out


def check_public_files() -> None:
    root = Path(env("DOXLAND_SMOKE_ROOT"))
    files = public_files(root)
    expect(len(files) >= 10, "web/public holds fewer files than expected")
    for path in files:
        r = front("GET", path)
        expect(r.status == 200, f"{path}: {r.status}")
        want = PUBLIC_TYPES.get(path[path.rfind(".") :])
        expect(want is None or r.header("content-type").startswith(want), f"{path}: {r.header('content-type')}")
        expect(r.body == (root / "web" / "public" / path[1:]).read_bytes(), f"{path}: bytes differ from the release")


def check_assets() -> None:
    r = front("GET", "/build/integrity.json")
    expect(r.status == 200, f"integrity.json: {r.status}")
    assets = r.json().get("assets", [])
    expect(isinstance(assets, list) and len(assets) > 0, "integrity.json lists no assets")
    fonts = 0
    for item in assets:
        path, digest = str(item.get("path", "")), str(item.get("sha256", ""))
        got = front("GET", path)
        expect(got.status == 200, f"{path}: {got.status}")
        expect(hashlib.sha256(got.body).hexdigest() == digest, f"{path}: served bytes differ from integrity.json")
        expect(got.header("cache-control") == IMMUTABLE, f"{path}: cache-control {got.header('cache-control')!r}")
        want = PUBLIC_TYPES.get(path[path.rfind(".") :])
        expect(want is None or got.header("content-type").startswith(want), f"{path}: {got.header('content-type')}")
        if path.endswith(".woff2"):
            fonts += 1
            expect(got.header("content-encoding") == "", f"{path}: a font was compressed again")
    home = front("GET", "/").text()
    for tag in re.findall(r"<(?:link|script)\b[^>]*\bintegrity=\"[^\"]+\"[^>]*>", home):
        src = re.search(r'\b(?:href|src)="([^"]+)"', tag)
        sri = re.search(r'\bintegrity="sha(256|384|512)-([^"]+)"', tag)
        if src is None or sri is None:
            continue
        body = front("GET", local_path(src.group(1))).body
        digest = base64.b64encode(hashlib.new(f"sha{sri.group(1)}", body).digest()).decode()
        expect(digest == sri.group(2), f"{src.group(1)}: integrity attribute does not match the served bytes")
    sys.stdout.write(f"      {len(assets)} assets ({fonts} fonts) and every integrity attribute of the home page\n")


def get_routes() -> list[str]:
    path = Path(env("DOXLAND_SMOKE_PROD_ROUTES"))
    data = json.loads(path.read_text(encoding="utf-8"))
    out = []
    for route in data:
        uri = str(route.get("uri", ""))
        methods = str(route.get("method", ""))
        if "GET" not in methods or "{" in uri or SKIPPED_ROUTES.match(uri):
            continue
        out.append("/" if uri == "/" else "/" + uri.strip("/"))
    if len(out) > MAX_ROUTES:
        raise CheckError(f"{len(out)} GET routes, more than the smoke's bound of {MAX_ROUTES}")
    return sorted(set(out))


def sweep(b: Browser | None, who: str) -> None:
    routes = get_routes()
    bad: list[str] = []
    for path in routes:
        r = b.get(path) if b else front("GET", path)
        if r.status in BAD_STATUSES or r.status >= 500:
            dev = plain(DEV_EDGE, "GET", path, {}).status if b is None else None
            bad.append(f"{path} {r.status}" + (f" (dev {dev})" if dev is not None else ""))
        if r.status < 400 and r.header("content-type").startswith("text/html"):
            expect(TRACE.search(r.body) is None, f"{path} as {who} shows a trace")
    expect(not bad, f"{len(bad)} of {len(routes)} pages as {who} failed: {', '.join(bad[:12])}")
    sys.stdout.write(f"      {len(routes)} GET routes as {who}\n")


def check_guest_pages() -> None:
    sweep(None, "guest")


def check_member_pages() -> None:
    b = sign_in("user")
    attrs = b.attributes.get(SESSION_COOKIE, "").lower()
    for part in ("secure", "httponly", "samesite=lax", "path=/"):
        expect(part in attrs, f"{SESSION_COOKIE} lacks {part}")
    expect("domain=" not in attrs, f"{SESSION_COOKIE} names a domain")
    sweep(b, "member")


def check_staff_pages() -> None:
    sweep(sign_in("admin"), "admin")


def check_sign_in_in_place() -> None:
    b = sign_in("user", nav=True)
    expect(SESSION_COOKIE in b.cookies, "in-place sign-in left no session")


class BudgetSpentError(Exception):
    def __init__(self, wait: int) -> None:
        super().__init__(f"retry after {wait} s")
        self.wait = wait


def retry_after(r: Response) -> int:
    value = r.header("retry-after").strip()
    return int(value) if value.isdigit() else MAX_BUDGET_WAIT + 1


def guest_paste(nav: bool) -> str:
    try:
        return guest_paste_once(nav)
    except BudgetSpentError as spent:
        if spent.wait > MAX_BUDGET_WAIT:
            raise CheckSkippedError("the anonymous paste budget of 127.0.0.1 is spent") from None
        sys.stdout.write(f"      waiting {spent.wait} s for the anonymous paste budget of 127.0.0.1\n")
        time.sleep(spent.wait + 1)
    try:
        return guest_paste_once(nav)
    except BudgetSpentError:
        raise CheckSkippedError("the anonymous paste budget of 127.0.0.1 is spent") from None


def guest_paste_once(nav: bool) -> str:
    b = Browser()
    page = b.get("/new")
    expect(page.status == 200, f"/new: {page.status}")
    f = form(page.text(), "/new")
    challenge = f["attrs"].get("data-pow-challenge", "")
    if not challenge:
        issued = b.get("/api/v1/pow/challenge?scope=paste", {"Accept": "application/json"})
        if issued.status == 429:
            raise CheckSkippedError("the proof-of-work budget of 127.0.0.1 is spent")
        expect(issued.status == 200, f"proof-of-work challenge: {issued.status}")
        challenge = str(issued.json().get("challenge", ""))
    parts = challenge.split(".")
    expect(len(parts) >= 3 and parts[2].isdigit(), "the new paste form carries no proof-of-work challenge")
    fields = dict(f["fields"])
    marker = f"prod-smoke-{time.time_ns()}"
    fields.update(
        {
            "title": "prod smoke",
            "content": f"{marker}\nplain text from the production-like smoke\n",
            "visibility": "public",
            "expiry": "10m",
            "pow_challenge": challenge,
            "pow_nonce": solve(challenge, int(parts[2])),
        }
    )
    r = b.post_form("/new", fields, NAV_HEADERS if nav else None)
    if r.status == 429:
        raise BudgetSpentError(retry_after(r))
    expect(r.status in {200, 302, 303}, f"guest paste post answered {r.status}")
    if nav:
        expect(
            r.header("content-type").startswith(NAV_HEADERS["Accept"]), "an in-place post did not answer an envelope"
        )
        if r.json().get("status") == 429:
            raise BudgetSpentError(retry_after(r))
    target = r.header("location") or r.text().replace("\\/", "/")
    found = re.search(rf"https://{re.escape(HOST)}(/p/[0-9A-Za-z]{{12}})", target) or re.search(
        r"(/p/[0-9A-Za-z]{12})", target
    )
    expect(found is not None, "the answer names no new paste")
    created = found.group(1) if found else ""
    expect("dlt_" in r.text() or r.status in {302, 303}, "the guest answer shows no delete code")
    shown = b.get(created)
    expect(shown.status == 200 and marker in shown.text(), "the new paste does not show its content")
    return created


def check_guest_paste_form() -> None:
    guest_paste(nav=False)


def check_guest_paste_in_place() -> None:
    guest_paste(nav=True)


def check_theme_preference() -> None:
    for nav in (False, True):
        b = Browser()
        page = b.get("/archive")
        f = form(page.text(), "/prefs/theme")
        fields = dict(f["fields"])
        fields.setdefault("theme", "green")
        r = b.post_form("/prefs/theme", fields, NAV_HEADERS if nav else None)
        expect(
            r.status not in BAD_STATUSES and r.status < 500,
            f"theme preference ({'in place' if nav else 'full'}): {r.status}",
        )


def record_exchange(sink: Path, method: str, path: str, r: Response) -> None:
    body: object = None
    if r.header("content-type").startswith("application/json") and r.body:
        body = r.json()
    line = {
        "v": 1,
        "source": "edge",
        "method": method,
        "path": path,
        "status": r.status,
        "headers": {k.lower(): r.header(k) for k, _ in r.headers},
        "body": body,
        "test": "smoke_prod",
    }
    with sink.open("a", encoding="utf-8") as f:
        f.write(json.dumps(line) + "\n")


def check_v1_contract() -> None:
    folder = Path(env("DOXLAND_SMOKE_PROD_RECORD"))
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True, mode=0o700)
    sink = folder / "smoke.jsonl"
    for path in (
        "/api/v1/health",
        "/api/v1/languages",
        "/api/v1/ranks",
        "/api/v1/stats",
        "/api/v1/pastes",
        "/api/v1/trending",
    ):
        r = front("GET", path, {"Accept": "application/json"})
        expect(r.status == 200, f"{path}: {r.status}")
        expect(re.fullmatch(r"[A-Za-z0-9-]{8,64}", r.header("x-request-id")) is not None, f"{path}: no request id")
        record_exchange(sink, "GET", path, r)
    missing = front("GET", "/api/v1/pastes/000000000000", {"Accept": "application/json"})
    record_exchange(sink, "GET", "/api/v1/pastes/000000000000", missing)
    root = Path(env("DOXLAND_SMOKE_ROOT"))
    uv = shutil.which("uv") or str(Path.home() / ".local" / "bin" / "uv")
    done = subprocess.run(
        [
            uv,
            "run",
            "--frozen",
            "--project",
            "scanner",
            "python",
            "-I",
            "infra/ci/api",
            "contract",
            "docs/openapi.yaml",
            str(folder),
            "--no-coverage",
        ],
        cwd=root,
        capture_output=True,
        timeout=300,
        check=False,
    )
    if done.returncode != 0:
        raise CheckError(
            "recorded v1 answers break the document: " + done.stderr.decode("utf-8", "replace").strip()[-600:]
        )


def check_edge_prod_metrics() -> None:
    m = plain(EDGE_PROD_METRICS, "GET", "/metrics", {})
    expect(m.status == 200 and b"doxland_edge_requests_total" in m.body, "edge-prod metrics")
    errors = re.findall(rb'^doxland_edge_compression_errors_total\{coding="br"\} (\d+)', m.body, re.MULTILINE)
    expect(not errors or int(errors[0]) == 0, "brotli encoder errors at edge-prod")


def secure_cookie(attributes: str) -> bool:
    return "secure" in {part.strip().lower() for part in attributes.split(";")}


def post_theme(b: Browser, page: Response) -> Response:
    expect(page.status == 200, f"theme form page: {page.status}")
    fields = dict(form(page.text(), "/prefs/theme")["fields"])
    fields["theme"] = "green"
    return b.post_form("/prefs/theme", fields)


def check_onion_origin() -> None:
    host = onion_host()
    home = via_onion(host, "GET", "/", {}, None)
    if home.status == 400:
        raise CheckSkippedError("edge-prod does not serve the onion yet (stack.sh build edge, restart edge-prod)")
    expect(home.status == 200, f"onion home: {home.status}")
    expect(not home.header("strict-transport-security"), "HSTS on the onion")
    expect(not home.header("onion-location"), "Onion-Location on the onion")
    csp = home.header("content-security-policy")
    expect("require-trusted-types-for 'script'" in csp, "the onion CSP lost Trusted Types")
    expect("upgrade-insecure-requests" not in csp, "the onion CSP upgrades its own requests to https")
    for url in ABSOLUTE_URL.findall(home.text()):
        expect(
            url == f"http://{host}" or url.startswith((f"http://{host}/", "https://t.me/")),
            f"the onion home links {url}",
        )
    onion = Browser(onion=host)
    r = post_theme(onion, onion.get("/archive"))
    expect(r.status == 303, f"onion theme preference: {r.status}")
    expect(r.header("location").startswith(f"http://{host}/"), f"onion theme redirect {r.header('location')}")
    expect("doxland_theme" in onion.cookies, "no doxland_theme cookie on the onion")
    expect(not secure_cookie(onion.attributes["doxland_theme"]), "the onion theme cookie is Secure")
    expect(not any(name.startswith("__Host-") for name in onion.cookies), "a __Host- cookie on the onion")
    clear = Browser()
    page = clear.get("/archive")
    expect(
        page.header("onion-location") == f"http://{host}/archive",
        f"the front's Onion-Location {page.header('onion-location')!r}",
    )
    expect(post_theme(clear, page).status == 303, "clearnet theme preference")
    expect(
        secure_cookie(clear.attributes.get("__Host-doxland_theme", "")),
        "the clearnet theme cookie is not __Host- and Secure",
    )


CHECKS: list[tuple[str, Callable[[], None]]] = [
    ("TLS through the front with the QA certificate, HTTP/2 offered", check_tls_and_alpn),
    ("front: other hosts refused, www redirected, the denied locations refused", check_front_rules),
    ("web-prod refuses another Host with 400 when the front is bypassed", check_web_host_guard),
    ("HSTS, CSP with font-src and Trusted Types, error pages without traces", check_headers_and_errors),
    ("web-prod serves from the production caches", check_caches),
    ("every file under web/public answers 200 with its type and bytes", check_public_files),
    ("every asset of integrity.json: bytes, type, immutable; integrity attributes match", check_assets),
    ("every GET page as a guest (no 400, 419 or 5xx)", check_guest_pages),
    ("sign-in through the form, the __Host- session cookie, every GET page as a member", check_member_pages),
    ("sign-in with the second factor, every GET page as an admin", check_staff_pages),
    ("sign-in as an in-place post of the navigation engine", check_sign_in_in_place),
    ("guest paste through the form with proof of work", check_guest_paste_form),
    ("guest paste as an in-place post", check_guest_paste_in_place),
    ("theme preference as a full and an in-place post", check_theme_preference),
    ("onion origin at edge-prod: no HSTS or upgrade, its own cookies; Onion-Location at the front", check_onion_origin),
    ("v1 answers through the front conform to docs/openapi.yaml", check_v1_contract),
    ("edge-prod metrics without encoder errors", check_edge_prod_metrics),
]


def main() -> int:
    failures = skipped = 0
    for name, fn in CHECKS:
        try:
            fn()
        except CheckSkippedError as exc:
            skipped += 1
            sys.stdout.write(f"skip  {name}: {exc}\n")
        except CheckError as exc:
            failures += 1
            sys.stdout.write(f"FAIL  {name}: {exc}\n")
        except (ValueError, KeyError, TypeError, AttributeError) as exc:
            failures += 1
            sys.stdout.write(f"FAIL  {name}: unexpected response ({type(exc).__name__})\n")
        else:
            sys.stdout.write(f"ok    {name}\n")
    passed = len(CHECKS) - failures - skipped
    sys.stdout.write(f"smoke --prod: {passed}/{len(CHECKS)} checks passed, {skipped} skipped\n")
    return 1 if failures else 0


if __name__ == "__main__":
    raise SystemExit(main())
