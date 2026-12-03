import re
import unicodedata
from collections.abc import Callable

from doxland_scanner.findings import EvidenceBuilder, Finding, FlagType, Severity
from doxland_scanner.lists import host_in, load_hosts, valid_host
from doxland_scanner.text import Document, mask_name, sanitize
from doxland_scanner.urls import Url, extract

SHORTENERS = load_hosts("shorteners.txt")
IP_LOGGERS = load_hosts("ip_loggers.txt")
BRANDS = load_hosts("brands.txt")

SCRIPT_URI = re.compile(
    r"(?i)(?<![A-Za-z0-9+.-])(?:(?P<script>java|vb)script:|(?P<data>data:text/html)[;,])", re.ASCII
)
BENIGN_SCRIPT = re.compile(
    r"[^\S\n]{0,4}(?:void[^\S\n]{0,4}\(?[^\S\n]{0,4}0[^\S\n]{0,4}\)?|;|false|null|undefined"
    r"|return[^\S\n]{1,4}false)?[^\S\n]{0,4};?[^\S\n]{0,4}(?:[\"'`)>\n]|\Z)",
    re.ASCII,
)
PATTERNS: tuple[re.Pattern[str], ...] = (SCRIPT_URI, BENIGN_SCRIPT)

MULTI_PART_SUFFIXES = load_hosts("multi_part_suffixes.txt")
EXECUTABLE_EXTENSIONS = frozenset(
    {
        "exe",
        "scr",
        "bat",
        "cmd",
        "com",
        "pif",
        "msi",
        "msp",
        "jar",
        "vbs",
        "vbe",
        "jse",
        "wsf",
        "wsh",
        "ps1",
        "psm1",
        "hta",
        "lnk",
        "apk",
        "xapk",
        "dmg",
        "pkg",
        "iso",
        "img",
        "vhd",
        "vhdx",
        "dll",
        "cpl",
        "reg",
        "appx",
        "msix",
        "gadget",
    }
)
ARCHIVE_EXTENSIONS = frozenset({"zip", "rar", "7z", "cab", "ace", "arj", "lzh"})
CONFUSABLE_SCRIPTS = frozenset({"CYRILLIC", "GREEK", "ARMENIAN", "CHEROKEE", "COPTIC"})
SKELETON_PAIRS = (("rn", "m"), ("vv", "w"))
SKELETON_CHARS = str.maketrans(
    {
        "0": "o",
        "1": "l",
        "i": "l",
        "3": "e",
        "4": "a",
        "5": "s",
        "-": None,
        "\u0430": "a",
        "\u0435": "e",
        "\u043e": "o",
        "\u0440": "p",
        "\u0441": "c",
        "\u0443": "y",
        "\u0445": "x",
        "\u0456": "l",
        "\u0458": "j",
        "\u0455": "s",
        "\u0501": "d",
        "\u04cf": "l",
        "\u0261": "g",
        "\u03bf": "o",
        "\u03b1": "a",
        "\u03c1": "p",
        "\u03bd": "v",
        "\u03b9": "l",
        "\u03ba": "k",
        "\u03c4": "t",
        "\u0578": "n",
        "\u0585": "o",
        "\u0574": "u",
    }
)
MIN_BRAND_LABEL = 5


def registrable(host: str) -> str:
    labels = host.rstrip(".").split(".")
    if len(labels) >= 3 and ".".join(labels[-2:]) in MULTI_PART_SUFFIXES:
        return ".".join(labels[-3:])
    return ".".join(labels[-2:])


def _label(domain: str) -> str:
    return domain.split(".", 1)[0]


def skeleton(text: str) -> str:
    stripped = "".join(
        ch for ch in unicodedata.normalize("NFKD", text) if not unicodedata.combining(ch)
    ).casefold()
    for pair, replacement in SKELETON_PAIRS:
        stripped = stripped.replace(pair, replacement)
    return stripped.translate(SKELETON_CHARS)


BRAND_SKELETONS = {
    skeleton(_label(brand)): brand for brand in BRANDS if len(_label(brand)) >= MIN_BRAND_LABEL
}


def _script(ch: str) -> str:
    return unicodedata.name(ch, "UNKNOWN").split(" ", 1)[0]


def _mixed_script(label: str) -> bool:
    scripts = {_script(ch) for ch in label if ch.isalpha()}
    confusable = scripts & CONFUSABLE_SCRIPTS
    return bool(confusable) and ("LATIN" in scripts or len(confusable) >= 2)


def _lookalike(url: Url) -> str | None:
    host = url.host
    if host_in(host, BRANDS) is not None:
        return None
    domain = registrable(host)
    unicode_label = _label(registrable(url.unicode_host))
    for name in BRANDS:
        embedded = host.startswith(name + ".") or f".{name}." in host
        if embedded and _label(domain) != _label(name):
            return f"carries {name} as a subdomain"
    brand = BRAND_SKELETONS.get(skeleton(unicode_label))
    if any(_mixed_script(label) for label in url.unicode_host.split(".")):
        return "mixes scripts" if brand is None else f"resembles {brand}"
    if brand is not None and unicode_label != _label(brand) and domain != brand:
        return f"resembles {brand}"
    return None


def _origin(url: Url) -> str:
    port = "" if url.port is None else f":{url.port}"
    host = f"[{url.host}]" if ":" in url.host else url.host
    return f"{url.scheme}://{host}{port}"


def _credentials(url: Url) -> str | None:
    if url.userinfo is None or url.userinfo == "":
        return None
    user, sep, password = url.userinfo.partition(":")
    if sep and password:
        return sanitize(f"{url.scheme}://{mask_name(user)}:****@{url.host}")
    decoy = user.casefold()
    if valid_host(decoy) and (decoy.startswith("www.") or host_in(decoy, BRANDS) is not None):
        return sanitize(f"{url.scheme}://{decoy}@{url.host}")
    return None


def _risky_extension(url: Url) -> str | None:
    segment = url.path.rsplit("/", 1)[-1].casefold()
    if "." not in segment:
        return None
    extension = segment.rsplit(".", 1)[1]
    if extension in EXECUTABLE_EXTENSIONS or extension in ARCHIVE_EXTENSIONS:
        return extension
    return None


class _Collector:
    def __init__(self, detector: str, summary: str) -> None:
        self.detector = detector
        self.summary = summary
        self.builder = EvidenceBuilder()
        self.severity = Severity.LOW

    def add(self, line: int, excerpt: str, severity: Severity) -> None:
        self.builder.add(line, excerpt)
        if _RANK[severity] > _RANK[self.severity]:
            self.severity = severity

    def finding(self) -> Finding | None:
        if not self.builder:
            return None
        total = self.builder.total
        summary = self.summary if total == 1 else f"{self.summary} ({total} occurrences)"
        return Finding(
            self.detector, FlagType.MALICIOUS_LINK, self.severity, summary, self.builder.build()
        )


_RANK = {Severity.LOW: 0, Severity.MEDIUM: 1, Severity.HIGH: 2, Severity.CRITICAL: 3}


def _scan_script_uris(doc: Document) -> Finding | None:
    lowered = doc.folded
    if "script:" not in lowered and "text/html" not in lowered:
        return None
    collector = _Collector("link.script_uri", "Script-bearing URI")
    for line, match in doc.matches(SCRIPT_URI):
        script = match.group("script")
        if script is not None:
            if BENIGN_SCRIPT.match(match.string, match.end()):
                continue
            collector.add(line, f"{script.lower()}script: URI", Severity.HIGH)
        else:
            collector.add(line, "data:text/html URI", Severity.HIGH)
    return collector.finding()


def _url_checks() -> tuple[tuple[_Collector, Callable[[Url], tuple[str, Severity] | None]], ...]:
    def ip_literal(url: Url) -> tuple[str, Severity] | None:
        if url.ip is None or url.scheme not in {"http", "https"} or not url.ip.is_global:
            return None
        return _origin(url), Severity.MEDIUM if url.obfuscated_ip else Severity.LOW

    def credentials(url: Url) -> tuple[str, Severity] | None:
        excerpt = _credentials(url)
        return None if excerpt is None else (excerpt, Severity.MEDIUM)

    def punycode(url: Url) -> tuple[str, Severity] | None:
        if not url.explicit_punycode:
            return None
        return _origin(url), Severity.MEDIUM

    def lookalike(url: Url) -> tuple[str, Severity] | None:
        if url.ip is not None:
            return None
        target = _lookalike(url)
        if target is None:
            return None
        return sanitize(f"{_origin(url)} {target}"), Severity.MEDIUM

    def shortener(url: Url) -> tuple[str, Severity] | None:
        return None if host_in(url.host, SHORTENERS) is None else (_origin(url), Severity.LOW)

    def ip_logger(url: Url) -> tuple[str, Severity] | None:
        return None if host_in(url.host, IP_LOGGERS) is None else (_origin(url), Severity.HIGH)

    def risky_file(url: Url) -> tuple[str, Severity] | None:
        extension = _risky_extension(url)
        if extension is None:
            return None
        severity = Severity.MEDIUM if extension in EXECUTABLE_EXTENSIONS else Severity.LOW
        return sanitize(f"{_origin(url)} serves a .{extension} file"), severity

    return (
        (_Collector("link.credentials_in_url", "URL with embedded credentials"), credentials),
        (_Collector("link.punycode_host", "URL with a punycode host name"), punycode),
        (_Collector("link.lookalike_host", "URL with a lookalike host name"), lookalike),
        (_Collector("link.ip_literal", "URL with an IP address as host"), ip_literal),
        (_Collector("link.shortener", "Shortened URL hiding its destination"), shortener),
        (_Collector("link.ip_logger", "Link to a known IP-logging service"), ip_logger),
        (_Collector("link.risky_file", "Link to an executable or archive file"), risky_file),
    )


def scan(doc: Document) -> list[Finding]:
    findings: list[Finding] = []
    script = _scan_script_uris(doc)
    if script is not None:
        findings.append(script)
    urls = extract(doc)
    if not urls:
        return findings
    checks = _url_checks()
    for url in urls:
        for collector, check in checks:
            result = check(url)
            if result is not None:
                collector.add(url.line, result[0], result[1])
    findings.extend(f for f in (collector.finding() for collector, _ in checks) if f is not None)
    return findings
