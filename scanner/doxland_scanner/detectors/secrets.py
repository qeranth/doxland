import base64
import ipaddress
import json
import math
import re
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass

from doxland_scanner.detectors.lexicon import PLACEHOLDER_MARKERS, SECRET_KEY_WORDS
from doxland_scanner.findings import EvidenceBuilder, Finding, FlagType, Severity
from doxland_scanner.lists import load_phrases
from doxland_scanner.text import Document, fold_lexical, mask_name, mask_secret, sanitize

PLACEHOLDERS = frozenset(fold_lexical(entry) for entry in load_phrases("placeholders.txt"))
EXAMPLE_VALUES = frozenset({"AKIAIOSFODNN7EXAMPLE", "ASIAIOSFODNN7EXAMPLE"})


def _compile(pattern: str) -> re.Pattern[str]:
    return re.compile(pattern, re.ASCII)


def _always(value: str) -> bool:
    return bool(value)


def _varied(value: str) -> bool:
    return len(set(value)) >= min(10, len(value) // 3)


def _aws(value: str) -> bool:
    suffix = value[4:]
    return (
        value not in EXAMPLE_VALUES
        and not suffix.endswith("EXAMPLE")
        and any(ch.isdigit() for ch in suffix)
        and len(set(suffix)) >= 6
    )


def _mixed(value: str) -> bool:
    return (
        any(ch.isdigit() for ch in value)
        and any(ch.islower() for ch in value)
        and any(ch.isupper() for ch in value)
        and _varied(value)
    )


def _telegram(value: str) -> bool:
    return _varied(value.partition(":")[2])


def _jwt(value: str) -> bool:
    header = value.partition(".")[0]
    try:
        decoded = base64.urlsafe_b64decode(header + "=" * (-len(header) % 4))
        parsed = json.loads(decoded)
    except ValueError, RecursionError:
        return False
    return isinstance(parsed, dict) and isinstance(parsed.get("alg"), str)


@dataclass(frozen=True, slots=True)
class TokenRule:
    detector: str
    severity: Severity
    summary: str
    needles: tuple[str, ...]
    patterns: tuple[re.Pattern[str], ...]
    check: Callable[[str], bool] = _always


RULES: tuple[TokenRule, ...] = (
    TokenRule(
        "secret.stripe_live_key",
        Severity.CRITICAL,
        "Stripe live secret or restricted key",
        ("_live_",),
        (_compile(r"\b(?P<s>(?:sk|rk)_live_[0-9a-zA-Z]{24,99}+)\b"),),
        _varied,
    ),
    TokenRule(
        "secret.aws_access_key",
        Severity.HIGH,
        "AWS access key id",
        ("AKIA", "ASIA"),
        (_compile(r"\b(?P<s>(?:AKIA|ASIA)[0-9A-Z]{16})\b"),),
        _aws,
    ),
    TokenRule(
        "secret.github_token",
        Severity.HIGH,
        "GitHub access token",
        ("ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"),
        (
            _compile(r"\b(?P<s>gh[pousr]_[A-Za-z0-9]{36})\b"),
            _compile(r"\b(?P<s>github_pat_[A-Za-z0-9_]{82})\b"),
        ),
        _varied,
    ),
    TokenRule(
        "secret.gitlab_token",
        Severity.HIGH,
        "GitLab personal access token",
        ("glpat-",),
        (_compile(r"\b(?P<s>glpat-[A-Za-z0-9_-]{20})\b"),),
        _varied,
    ),
    TokenRule(
        "secret.slack_token",
        Severity.HIGH,
        "Slack API token",
        ("xox",),
        (_compile(r"\b(?P<s>xox[baprs]-[A-Za-z0-9-]{10,72})\b"),),
        _varied,
    ),
    TokenRule(
        "secret.openai_key",
        Severity.HIGH,
        "OpenAI API key",
        ("T3BlbkFJ",),
        (
            _compile(
                r"\b(?P<s>sk-(?:proj-|svcacct-|admin-)?[A-Za-z0-9_-]{16,200}T3BlbkFJ[A-Za-z0-9_-]{16,200})"
                r"(?![A-Za-z0-9_-])"
            ),
        ),
        _varied,
    ),
    TokenRule(
        "secret.anthropic_key",
        Severity.HIGH,
        "Anthropic API key",
        ("sk-ant-",),
        (
            _compile(
                r"\b(?P<s>sk-ant-(?:api|admin)[0-9]{2}-[A-Za-z0-9_-]{80,120}+)(?![A-Za-z0-9_-])"
            ),
        ),
        _varied,
    ),
    TokenRule(
        "secret.npm_token",
        Severity.HIGH,
        "npm access token",
        ("npm_",),
        (_compile(r"\b(?P<s>npm_[A-Za-z0-9]{36})\b"),),
        _mixed,
    ),
    TokenRule(
        "secret.pypi_token",
        Severity.HIGH,
        "PyPI upload token",
        ("pypi-AgEIcHlwaS5vcmc",),
        (_compile(r"(?<![A-Za-z0-9_-])(?P<s>pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,1000}+)"),),
        _varied,
    ),
    TokenRule(
        "secret.digitalocean_token",
        Severity.HIGH,
        "DigitalOcean token",
        ("_v1_",),
        (_compile(r"\b(?P<s>do[por]_v1_[a-f0-9]{64})\b"),),
        _varied,
    ),
    TokenRule(
        "secret.azure_storage_key",
        Severity.HIGH,
        "Azure storage account key",
        ("AccountKey=",),
        (_compile(r"AccountKey=(?P<s>[A-Za-z0-9+/]{86}==)"),),
        _varied,
    ),
    TokenRule(
        "secret.alibaba_access_key",
        Severity.HIGH,
        "Alibaba Cloud AccessKey ID",
        ("LTAI",),
        (_compile(r"\b(?P<s>LTAI[A-Za-z0-9]{12}(?:[A-Za-z0-9]{8})?)\b"),),
        _mixed,
    ),
    TokenRule(
        "secret.tencent_secret_id",
        Severity.HIGH,
        "Tencent Cloud SecretId",
        ("AKID",),
        (_compile(r"\b(?P<s>AKID[A-Za-z0-9]{32})\b"),),
        _mixed,
    ),
    TokenRule(
        "secret.yandex_api_key",
        Severity.HIGH,
        "Yandex Cloud API key",
        ("AQVN",),
        (_compile(r"(?<![A-Za-z0-9_-])(?P<s>AQVN[A-Za-z0-9_-]{35,38})(?![A-Za-z0-9_-])"),),
        _varied,
    ),
    TokenRule(
        "secret.google_api_key",
        Severity.MEDIUM,
        "Google API key",
        ("AIza",),
        (_compile(r"\b(?P<s>AIza[0-9A-Za-z_-]{35})\b"),),
        _varied,
    ),
    TokenRule(
        "secret.telegram_bot_token",
        Severity.MEDIUM,
        "Telegram bot token",
        (":",),
        (_compile(r"\b(?P<s>[0-9]{8,10}:[A-Za-z0-9_-]{35})\b"),),
        _telegram,
    ),
    TokenRule(
        "secret.slack_webhook",
        Severity.MEDIUM,
        "Slack incoming webhook URL",
        ("hooks.slack.com",),
        (_compile(r"https://hooks\.slack\.com/services/(?P<s>[A-Za-z0-9/]{20,80})"),),
        _varied,
    ),
    TokenRule(
        "secret.sendgrid_key",
        Severity.MEDIUM,
        "SendGrid API key",
        ("SG.",),
        (_compile(r"\b(?P<s>SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43})(?![A-Za-z0-9_-])"),),
        _varied,
    ),
    TokenRule(
        "secret.huggingface_token",
        Severity.MEDIUM,
        "Hugging Face access token",
        ("hf_",),
        (_compile(r"\b(?P<s>hf_[A-Za-z0-9]{34})\b"),),
        _mixed,
    ),
    TokenRule(
        "secret.jwt",
        Severity.LOW,
        "JSON Web Token",
        ("eyJ",),
        (
            _compile(
                r"(?<![A-Za-z0-9_-])(?P<s>eyJ[A-Za-z0-9_-]{8,4096}+\.eyJ[A-Za-z0-9_-]{8,4096}+"
                r"\.[A-Za-z0-9_-]{8,4096}+)"
            ),
        ),
        _jwt,
    ),
)

PRIVATE_KEY = _compile(
    r"-----BEGIN (?:(?:RSA|EC|DSA|OPENSSH|PGP|ENCRYPTED) )?PRIVATE KEY(?: BLOCK)?-----"
)
_KEY_BODY = _compile(r"[A-Za-z0-9+/=]{40}")
_KEY_HEADER = _compile(r"[A-Za-z][A-Za-z0-9-]{1,31}: [^\n]{1,200}")

CONNECTION = _compile(
    r"(?i)(?<![A-Za-z0-9+.-])(?P<scheme>postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|rediss?"
    r"|amqps?|mssql|sqlserver|jdbc:[a-z]{2,16})://(?P<user>[^\s:/@?#]{1,128})"
    r":(?P<s>[^\s@/?#]{1,128})@(?P<host>[A-Za-z0-9._-]{1,253})"
)
ASSIGNMENT = re.compile(
    r"(?<![\w.-])(?P<key>[^\W\d_][\w.-]{1,63})[\"']?[^\S\n]{0,8}(?::=|=>|:|=|\uff1a)"
    r"[^\S\n]{0,8}[\"'`]?(?P<s>[^\s\"'`,;\uff0c\u3001]{16,128})"
)

PATTERNS: tuple[re.Pattern[str], ...] = (
    *(pattern for rule in RULES for pattern in rule.patterns),
    PRIVATE_KEY,
    _KEY_BODY,
    _KEY_HEADER,
    CONNECTION,
    ASSIGNMENT,
)

_LOCAL_HOSTS = frozenset(
    {"localhost", "host", "hostname", "example.com", "example.org", "example.net"}
)
_RESERVED_SUFFIXES = (
    ".example",
    ".test",
    ".invalid",
    ".localhost",
    ".local",
    ".example.com",
    ".example.org",
    ".example.net",
)
_TEMPLATE_MARKERS = ("${", "$(", "{{", "}}", "%(", "%s", "<", ">", "[", "]")
_REFERENCE_MARKERS = (
    "process.env",
    "os.environ",
    "getenv",
    "config.",
    "settings.",
    "self.",
    "this.",
    "env(",
    "secrets.",
)
_FAKE_MARKERS = tuple(
    fold_lexical(marker) for words in PLACEHOLDER_MARKERS.values() for marker in words
)
_KEY_WORDS = tuple(fold_lexical(word) for words in SECRET_KEY_WORDS.values() for word in words)
_KEY_EXCLUDED_SUFFIXES = (
    "_file",
    "_path",
    "_dir",
    "_url",
    "_uri",
    "_name",
    "_type",
    "_length",
    "_len",
    "_size",
    "_ttl",
    "_expiry",
    "_expires",
    "_id",
    "_hint",
    "_policy",
    "_regex",
    "_pattern",
    "_field",
    "_header",
    "_prefix",
    "_format",
    "_count",
    "_max",
    "_min",
)
_KEY_EXCLUDED_WORDS = ("public", "csrf", "xsrf")


def _summary(base: str, count: int) -> str:
    return base if count == 1 else f"{base} ({count} occurrences)"


def _templated(value: str) -> bool:
    folded = fold_lexical(value)
    return (
        folded in PLACEHOLDERS
        or len(set(value)) <= 2
        or value.startswith(("$", "@", "!", "env:", "/", "./", "~/"))
        or any(marker in value for marker in _TEMPLATE_MARKERS)
        or any(marker in folded for marker in _REFERENCE_MARKERS)
        or any(marker in folded for marker in _FAKE_MARKERS)
    )


def _entropy(value: str) -> float:
    size = len(value)
    if size == 0:
        return 0.0
    return -sum(n / size * math.log2(n / size) for n in Counter(value).values())


def _high_entropy(value: str) -> bool:
    entropy = _entropy(value)
    if len(value) >= 32 and all(ch in "0123456789abcdefABCDEF" for ch in value):
        return entropy >= 3.0
    classes = sum(
        (
            any(ch.islower() for ch in value),
            any(ch.isupper() for ch in value),
            any(ch.isdigit() for ch in value),
            any(not ch.isalnum() for ch in value),
        )
    )
    if classes >= 3:
        return entropy >= 3.3
    return (
        classes == 2 and len(value) >= 20 and entropy >= 3.8 and any(ch.isdigit() for ch in value)
    )


def _secret_key_name(key: str) -> bool:
    folded = fold_lexical(key).replace("-", "_").replace(".", "_")
    return (
        any(word in folded for word in _KEY_WORDS)
        and not folded.endswith(_KEY_EXCLUDED_SUFFIXES)
        and not any(word in folded for word in _KEY_EXCLUDED_WORDS)
    )


def _scan_rules(doc: Document, findings: list[Finding], seen: set[str]) -> None:
    for rule in RULES:
        if not doc.contains(rule.needles):
            continue
        builder = EvidenceBuilder()
        for pattern in rule.patterns:
            for line, match in doc.matches(pattern):
                value = match.group("s")
                if rule.check(value):
                    seen.add(value)
                    builder.add(line, mask_secret(value), key=value)
        if builder:
            findings.append(
                Finding(
                    rule.detector,
                    FlagType.SECRET_LEAK,
                    rule.severity,
                    _summary(rule.summary, builder.total),
                    builder.build(),
                )
            )


def _key_body_follows(doc: Document, line: int, match: re.Match[str]) -> bool:
    text = match.string
    end = text.find("\n", match.end())
    rest = text[match.end() : end if end >= 0 else len(text)].lstrip(" \t")
    if rest.startswith("\\n"):
        rest = rest[2:]
    if _KEY_BODY.match(rest):
        return True
    for candidate in doc.lines[line : line + 8]:
        stripped = candidate.strip()
        if not stripped or _KEY_HEADER.fullmatch(stripped):
            continue
        return _KEY_BODY.match(stripped) is not None
    return False


def _scan_private_keys(doc: Document, findings: list[Finding]) -> None:
    if not doc.contains(("PRIVATE KEY",)):
        return
    builder = EvidenceBuilder()
    for line, match in doc.matches(PRIVATE_KEY):
        if _key_body_follows(doc, line, match):
            builder.add(line, match.group(0))
    if builder:
        findings.append(
            Finding(
                "secret.private_key",
                FlagType.SECRET_LEAK,
                Severity.CRITICAL,
                _summary("Private key block", builder.total),
                builder.build(),
            )
        )


def _real_host(host: str) -> bool:
    folded = host.casefold().rstrip(".")
    try:
        return ipaddress.ip_address(folded).is_global
    except ValueError:
        return folded not in _LOCAL_HOSTS and not folded.endswith(_RESERVED_SUFFIXES)


def _scan_connections(doc: Document, findings: list[Finding], seen: set[str]) -> None:
    if not doc.contains(("://",)):
        return
    builder = EvidenceBuilder()
    for line, match in doc.matches(CONNECTION):
        user, password, host = match.group("user"), match.group("s"), match.group("host")
        if len(password) < 6 or password == user or _templated(password) or not _real_host(host):
            continue
        seen.add(password)
        excerpt = sanitize(
            f"{match.group('scheme').lower()}://{mask_name(user)}:{mask_secret(password)}@{host}"
        )
        builder.add(line, excerpt, key=match.group(0))
    if builder:
        findings.append(
            Finding(
                "secret.connection_string",
                FlagType.SECRET_LEAK,
                Severity.HIGH,
                _summary("Connection string with an embedded password", builder.total),
                builder.build(),
            )
        )


def _scan_assignments(doc: Document, findings: list[Finding], seen: set[str]) -> None:
    builder = EvidenceBuilder()
    for line, match in doc.matches(ASSIGNMENT):
        key, value = match.group("key"), match.group("s")
        if value in seen or not _secret_key_name(key):
            continue
        if "://" in value or _templated(value) or not _high_entropy(value):
            continue
        builder.add(line, sanitize(f"{key}={mask_secret(value)}"), key=value)
    if builder:
        findings.append(
            Finding(
                "secret.assignment",
                FlagType.SECRET_LEAK,
                Severity.MEDIUM,
                _summary("High-entropy secret assigned to a credential name", builder.total),
                builder.build(),
            )
        )


def scan(doc: Document) -> list[Finding]:
    findings: list[Finding] = []
    seen: set[str] = set()
    _scan_private_keys(doc, findings)
    _scan_rules(doc, findings, seen)
    _scan_connections(doc, findings, seen)
    _scan_assignments(doc, findings, seen)
    return findings
