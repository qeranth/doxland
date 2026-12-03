import contextvars
import math
import re
import secrets
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass, field
from enum import IntEnum, StrEnum

TRACEPARENT = re.compile(
    r"00-(?P<trace>[0-9a-f]{32})-(?P<span>[0-9a-f]{16})-(?P<flags>[0-9a-f]{2})", re.ASCII
)
TRACEPARENT_LENGTH = 55
SAMPLED_FLAG = 0x01
RATIO_SCALE = 1_000_000
MAX_ATTRIBUTE = 128
MAX_NAME = 96
ATTRIBUTES = frozenset(
    {
        "http.request.method",
        "http.route",
        "http.response.status_code",
        "doxland.listener",
        "doxland.actor",
        "doxland.job",
        "error.type",
    }
)
_CODE = re.compile(r"[a-z][a-z0-9_]{0,63}", re.ASCII)
_ZERO_TRACE = "0" * 32
_ZERO_SPAN = "0" * 16


class SpanKind(IntEnum):
    INTERNAL = 1
    SERVER = 2
    CLIENT = 3
    PRODUCER = 4
    CONSUMER = 5


class TraceOrigin(StrEnum):
    STREAM = "stream"
    INVALID = "invalid"
    ROOT = "root"


@dataclass(frozen=True, slots=True)
class SpanContext:
    trace_id: str
    span_id: str
    sampled: bool

    @property
    def traceparent(self) -> str:
        flags = "01" if self.sampled else "00"
        return f"00-{self.trace_id}-{self.span_id}-{flags}"


def parse_traceparent(raw: object) -> SpanContext | None:
    if not isinstance(raw, str) or len(raw) != TRACEPARENT_LENGTH:
        return None
    match = TRACEPARENT.fullmatch(raw)
    if match is None:
        return None
    trace_id, span_id = match.group("trace"), match.group("span")
    if trace_id == _ZERO_TRACE or span_id == _ZERO_SPAN:
        return None
    return SpanContext(trace_id, span_id, bool(int(match.group("flags"), 16) & SAMPLED_FLAG))


def _nonzero_hex(size: int) -> str:
    while True:
        value = secrets.token_hex(size)
        if value.strip("0"):
            return value


def new_trace_id() -> str:
    return _nonzero_hex(16)


def new_span_id() -> str:
    return _nonzero_hex(8)


def error_code(value: object) -> str:
    return value if isinstance(value, str) and _CODE.fullmatch(value) else "error"


type SpanSink = Callable[[Span], None]


@dataclass(slots=True)
class Span:
    context: SpanContext
    parent_span_id: str | None
    name: str
    kind: SpanKind
    start_ns: int
    sink: SpanSink | None = field(default=None, repr=False)
    end_ns: int = 0
    attributes: dict[str, str | int] = field(default_factory=dict)
    error: str | None = None

    def set(self, key: str, value: str | int) -> None:
        if key not in ATTRIBUTES or self.end_ns:
            return
        if isinstance(value, bool) or not isinstance(value, str | int):
            return
        self.attributes[key] = value[:MAX_ATTRIBUTE] if isinstance(value, str) else value

    def child(self, name: str, kind: SpanKind) -> Span:
        context = SpanContext(self.context.trace_id, new_span_id(), self.context.sampled)
        return Span(context, self.context.span_id, name[:MAX_NAME], kind, time.time_ns(), self.sink)

    def finish(self, error: str | None = None) -> None:
        if self.end_ns:
            return
        if error is not None:
            self.error = error_code(error)
            self.attributes["error.type"] = self.error
        self.end_ns = max(time.time_ns(), self.start_ns)
        if self.context.sampled and self.sink is not None:
            self.sink(self)


CURRENT: contextvars.ContextVar[Span | None] = contextvars.ContextVar(
    "doxland_scanner_span", default=None
)


def current() -> Span | None:
    return CURRENT.get()


@contextmanager
def activate(span: Span) -> Iterator[Span]:
    token = CURRENT.set(span)
    try:
        yield span
    finally:
        CURRENT.reset(token)


class Tracer:
    def __init__(self, sample_ratio: float = 0.0, sink: SpanSink | None = None) -> None:
        if not math.isfinite(sample_ratio) or not 0.0 <= sample_ratio <= 1.0:
            raise ValueError(sample_ratio)
        self._threshold = round(sample_ratio * RATIO_SCALE)
        self._sink = sink

    def sample(self) -> bool:
        if self._threshold >= RATIO_SCALE:
            return True
        return self._threshold > 0 and secrets.randbelow(RATIO_SCALE) < self._threshold

    def start(self, name: str, kind: SpanKind, parent: SpanContext | None = None) -> Span:
        if parent is None:
            context = SpanContext(new_trace_id(), new_span_id(), self.sample())
            parent_id = None
        else:
            context = SpanContext(parent.trace_id, new_span_id(), parent.sampled)
            parent_id = parent.span_id
        return Span(context, parent_id, name[:MAX_NAME], kind, time.time_ns(), self._sink)
