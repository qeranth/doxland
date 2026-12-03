import ipaddress
import re
from collections.abc import Mapping, MutableMapping
from dataclasses import dataclass, field
from enum import IntEnum
from typing import NoReturn


class ConfigError(Exception):
    def __init__(self, variable: str) -> None:
        super().__init__(variable)
        self.variable = variable


class Secret[T: (str, bytes)]:
    __slots__ = ("_value",)

    def __init__(self, value: T) -> None:
        self._value: T = value

    def reveal(self) -> T:
        return self._value

    def __repr__(self) -> str:
        return "Secret(***)"

    def __str__(self) -> str:
        return "Secret(***)"

    def __reduce__(self) -> NoReturn:
        raise TypeError(type(self).__name__)


class LogLevel(IntEnum):
    ERROR = 40
    WARN = 30
    INFO = 20
    DEBUG = 10


@dataclass(frozen=True, slots=True)
class ValkeySettings:
    host: str
    port: int
    db: int
    username: str
    password: Secret[str]


@dataclass(frozen=True, slots=True)
class CoreEndpoint:
    host: str
    port: int

    @property
    def base_url(self) -> str:
        return f"http://{_url_host(self.host)}:{self.port}"


@dataclass(frozen=True, slots=True)
class ListenAddress:
    host: str
    port: int


@dataclass(frozen=True, slots=True)
class OtlpEndpoint:
    scheme: str
    host: str
    port: int
    path: str

    @property
    def url(self) -> str:
        return f"{self.scheme}://{_url_host(self.host)}:{self.port}{self.path}/v1/traces"


@dataclass(frozen=True, slots=True)
class TraceSettings:
    sample_ratio: float = 0.0
    otlp: OtlpEndpoint | None = None


@dataclass(frozen=True, slots=True)
class AdapterAddress:
    path: str | None = None
    host: str | None = None
    port: int | None = None


@dataclass(frozen=True, slots=True)
class Config:
    valkey: ValkeySettings
    core: CoreEndpoint
    health: ListenAddress
    log_level: LogLevel
    key_id: str
    key: Secret[bytes]
    trace: TraceSettings = field(default_factory=TraceSettings)
    child_safety: AdapterAddress | None = None
    production: bool = False


SECRET_VARIABLES = (
    "INTERNAL_HMAC_KEY",
    "DOXLAND_SCANNER_VALKEY_URL",
    "DOXLAND_SCANNER_TEST_VALKEY_URL",
)

_VALKEY_URL = re.compile(
    r"redis://(?P<user>[A-Za-z0-9_-]{1,64}):(?P<password>[A-Za-z0-9._~%-]{1,256})"
    r"@(?P<host>\[[0-9a-fA-F:.]{2,45}\]|[0-9.]{7,15}):(?P<port>[0-9]{1,5})/(?P<db>[0-9]{1,2})",
    re.ASCII,
)
_CORE_URL = re.compile(
    r"http://(?P<host>\[[0-9a-fA-F:.]{2,45}\]|[0-9.]{7,15}):(?P<port>[0-9]{1,5})/?",
    re.ASCII,
)
_LISTEN = re.compile(
    r"(?P<host>\[[0-9a-fA-F:.]{2,45}\]|[0-9.]{7,15}):(?P<port>[0-9]{1,5})", re.ASCII
)
_OTLP = re.compile(
    r"(?P<scheme>https?)://(?P<host>\[[0-9a-fA-F:.]{2,45}\]|[A-Za-z0-9.-]{1,253})"
    r"(?::(?P<port>[0-9]{1,5}))?(?P<path>/[A-Za-z0-9._~/-]{0,200})?",
    re.ASCII,
)
_ADAPTER_PATH = re.compile(r"/[A-Za-z0-9._/-]{1,100}", re.ASCII)
_RATIO = re.compile(r"0(?:\.[0-9]{1,6})?|1(?:\.0{1,6})?", re.ASCII)
_DNS_LABEL = re.compile(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", re.ASCII)
_KEY_ID = re.compile(r"scanner-[0-9]{1,4}", re.ASCII)
_KEY_HEX = re.compile(r"[0-9a-f]{64}", re.ASCII)
_PERCENT = re.compile(r"%([0-9A-Fa-f]{2})", re.ASCII)
_LOG_LEVELS = {
    "error": LogLevel.ERROR,
    "warn": LogLevel.WARN,
    "info": LogLevel.INFO,
    "debug": LogLevel.DEBUG,
}


def _url_host(host: str) -> str:
    return f"[{host}]" if ":" in host else host


def _fail(variable: str) -> NoReturn:
    raise ConfigError(variable)


def _required(env: Mapping[str, str], variable: str) -> str:
    value = env.get(variable)
    if value is None or value == "" or value != value.strip():
        _fail(variable)
    return value


def _loopback_host(raw: str, variable: str) -> str:
    text = raw[1:-1] if raw.startswith("[") and raw.endswith("]") else raw
    if raw.startswith("[") != (":" in text):
        _fail(variable)
    try:
        address = ipaddress.ip_address(text)
    except ValueError:
        _fail(variable)
    if not address.is_loopback or str(address) != text:
        _fail(variable)
    return text


def _port(raw: str, variable: str) -> int:
    if raw != str(int(raw)):
        _fail(variable)
    port = int(raw)
    if not 1 <= port <= 65535:
        _fail(variable)
    return port


def _strict_unquote(raw: str, variable: str) -> str:
    if "%" in _PERCENT.sub("", raw):
        _fail(variable)
    data = _PERCENT.sub(lambda m: chr(int(m.group(1), 16)), raw).encode("latin-1")
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        _fail(variable)


def parse_valkey_url(raw: str, variable: str) -> ValkeySettings:
    match = _VALKEY_URL.fullmatch(raw)
    if match is None:
        _fail(variable)
    db_text = match.group("db")
    if db_text != str(int(db_text)) or int(db_text) > 15:
        _fail(variable)
    password = _strict_unquote(match.group("password"), variable)
    if password == "":
        _fail(variable)
    return ValkeySettings(
        host=_loopback_host(match.group("host"), variable),
        port=_port(match.group("port"), variable),
        db=int(db_text),
        username=match.group("user"),
        password=Secret(password),
    )


def parse_core_url(raw: str, variable: str) -> CoreEndpoint:
    match = _CORE_URL.fullmatch(raw)
    if match is None:
        _fail(variable)
    return CoreEndpoint(
        host=_loopback_host(match.group("host"), variable),
        port=_port(match.group("port"), variable),
    )


def parse_listen(raw: str, variable: str) -> ListenAddress:
    match = _LISTEN.fullmatch(raw)
    if match is None:
        _fail(variable)
    return ListenAddress(
        host=_loopback_host(match.group("host"), variable),
        port=_port(match.group("port"), variable),
    )


def _dns_name(host: str) -> bool:
    labels = host.split(".")
    return (
        len(labels) >= 2
        and len(host) <= 253
        and all(_DNS_LABEL.fullmatch(label) is not None for label in labels)
        and not labels[-1].isdigit()
    )


def _otlp_host(raw: str, scheme: str, variable: str) -> str:
    literal = raw[1:-1] if raw.startswith("[") and raw.endswith("]") else raw
    try:
        address = ipaddress.ip_address(literal)
    except ValueError:
        address = None
    if address is None:
        if raw.startswith("[") or scheme != "https" or not _dns_name(raw.lower()):
            _fail(variable)
        return raw.lower()
    if raw.startswith("[") != (address.version == 6) or str(address) != literal:
        _fail(variable)
    if scheme == "http" and not address.is_loopback:
        _fail(variable)
    return literal


def parse_otlp_endpoint(raw: str, variable: str) -> OtlpEndpoint:
    match = _OTLP.fullmatch(raw)
    if match is None:
        _fail(variable)
    scheme = match.group("scheme")
    host = _otlp_host(match.group("host"), scheme, variable)
    port_text = match.group("port")
    port = (443 if scheme == "https" else 80) if port_text is None else _port(port_text, variable)
    path = (match.group("path") or "").rstrip("/")
    segments = path.split("/")[1:]
    if "//" in path or any(segment in {".", ".."} for segment in segments):
        _fail(variable)
    return OtlpEndpoint(scheme, host, port, path)


def _trace(env: Mapping[str, str]) -> TraceSettings:
    ratio_text = env.get("DOXLAND_TRACE_SAMPLE_RATIO")
    ratio = 0.0
    if ratio_text is not None:
        if _RATIO.fullmatch(ratio_text) is None:
            _fail("DOXLAND_TRACE_SAMPLE_RATIO")
        ratio = float(ratio_text)
    endpoint = env.get("DOXLAND_OTLP_ENDPOINT")
    otlp = None if endpoint is None else parse_otlp_endpoint(endpoint, "DOXLAND_OTLP_ENDPOINT")
    return TraceSettings(ratio, otlp)


def _production(env: Mapping[str, str]) -> bool:
    environment = env.get("DOXLAND_ENV")
    if environment is not None and environment not in {"qa", "production"}:
        _fail("DOXLAND_ENV")
    return environment == "production"


def _log_level(env: Mapping[str, str]) -> LogLevel:
    level = _LOG_LEVELS.get(_required(env, "DOXLAND_SCANNER_LOG"))
    if level is None:
        _fail("DOXLAND_SCANNER_LOG")
    if level is LogLevel.DEBUG and _production(env):
        _fail("DOXLAND_SCANNER_LOG")
    return level


def parse_adapter(raw: str, production: bool, variable: str) -> AdapterAddress:
    if raw.startswith("unix:"):
        path = raw[5:]
        segments = path.split("/")[1:]
        if (
            _ADAPTER_PATH.fullmatch(path) is None
            or "//" in path
            or path.endswith("/")
            or any(segment in {".", ".."} for segment in segments)
        ):
            _fail(variable)
        return AdapterAddress(path=path)
    if raw.startswith("tcp:") and not production:
        listen = parse_listen(raw[4:], variable)
        return AdapterAddress(host=listen.host, port=listen.port)
    _fail(variable)


def _child_safety(env: Mapping[str, str], production: bool) -> AdapterAddress | None:
    raw = env.get("DOXLAND_CHILD_SAFETY_ADAPTER")
    if raw is None or raw == "":
        if production:
            _fail("DOXLAND_CHILD_SAFETY_ADAPTER")
        return None
    return parse_adapter(raw, production, "DOXLAND_CHILD_SAFETY_ADAPTER")


def load(env: Mapping[str, str]) -> Config:
    key_id = _required(env, "INTERNAL_HMAC_KEY_ID")
    if _KEY_ID.fullmatch(key_id) is None:
        _fail("INTERNAL_HMAC_KEY_ID")
    key_hex = _required(env, "INTERNAL_HMAC_KEY")
    if _KEY_HEX.fullmatch(key_hex) is None:
        _fail("INTERNAL_HMAC_KEY")
    return Config(
        valkey=parse_valkey_url(
            _required(env, "DOXLAND_SCANNER_VALKEY_URL"), "DOXLAND_SCANNER_VALKEY_URL"
        ),
        core=parse_core_url(
            _required(env, "DOXLAND_SCANNER_CORE_INTERNAL_URL"), "DOXLAND_SCANNER_CORE_INTERNAL_URL"
        ),
        health=parse_listen(
            _required(env, "DOXLAND_SCANNER_HEALTH_ADDR"), "DOXLAND_SCANNER_HEALTH_ADDR"
        ),
        log_level=_log_level(env),
        key_id=key_id,
        key=Secret(bytes.fromhex(key_hex)),
        trace=_trace(env),
        child_safety=_child_safety(env, _production(env)),
        production=_production(env),
    )


def scrub(env: MutableMapping[str, str]) -> None:
    for variable in SECRET_VARIABLES:
        env.pop(variable, None)
