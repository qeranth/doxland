import datetime
import json
import logging
import math
import sys
from dataclasses import dataclass, field
from typing import TextIO

from doxland_scanner import tracing
from doxland_scanner.config import LogLevel
from doxland_scanner.metrics import ScannerMetrics

LOGGER_NAME = "doxland_scanner"
MAX_FIELD = 200
ALLOWED_FIELDS = frozenset(
    {
        "code",
        "consumer",
        "count",
        "deliveries",
        "detector",
        "duration_ms",
        "error",
        "family",
        "flag_type",
        "flags",
        "kind",
        "listen",
        "logger",
        "origin",
        "request_id",
        "result",
        "revision",
        "severity",
        "stage",
        "status",
        "variable",
    }
)
_LEVELS = {
    logging.DEBUG: "debug",
    logging.INFO: "info",
    logging.WARNING: "warn",
    logging.ERROR: "error",
    logging.CRITICAL: "error",
}

type FieldValue = str | int | float | bool | None


def _clean(value: object) -> FieldValue:
    if value is None or isinstance(value, bool | int):
        return value
    if isinstance(value, float):
        return value if math.isfinite(value) else None
    text = str(value)
    return "".join(ch for ch in text[:MAX_FIELD] if ch.isprintable())


class JsonFormatter(logging.Formatter):
    def format(self, record: logging.LogRecord) -> str:
        stamp = datetime.datetime.fromtimestamp(record.created, tz=datetime.UTC)
        payload: dict[str, FieldValue] = {
            "ts": stamp.strftime("%Y-%m-%dT%H:%M:%S.") + f"{stamp.microsecond // 1000:03d}Z",
            "level": _LEVELS.get(record.levelno, "error"),
            "service": "scanner",
        }
        if record.name == LOGGER_NAME or record.name.startswith(LOGGER_NAME + "."):
            payload["msg"] = _clean(record.msg)
            span = tracing.current()
            if span is not None:
                payload["trace_id"] = span.context.trace_id
                payload["span_id"] = span.context.span_id
            fields = getattr(record, "fields", None)
            if isinstance(fields, dict):
                for key, value in fields.items():
                    if key in ALLOWED_FIELDS and key not in payload:
                        payload[key] = _clean(value)
        else:
            payload["msg"] = "library event"
            payload["logger"] = _clean(record.name)
        return json.dumps(payload, ensure_ascii=True, separators=(",", ":"), allow_nan=False)


def configure(level: LogLevel, stream: TextIO | None = None) -> logging.Logger:
    handler = logging.StreamHandler(sys.stderr if stream is None else stream)
    handler.setFormatter(JsonFormatter())
    root = logging.getLogger()
    root.handlers = [handler]
    root.setLevel(logging.WARNING)
    logger = logging.getLogger(LOGGER_NAME)
    logger.handlers = []
    logger.propagate = True
    logger.setLevel(int(level))
    return logger


def emit(logger: logging.Logger, level: int, msg: str, **fields: FieldValue) -> None:
    logger.log(level, msg, extra={"fields": fields})


@dataclass(frozen=True, slots=True)
class Telemetry:
    metrics: ScannerMetrics
    logger: logging.Logger
    tracer: tracing.Tracer = field(default_factory=tracing.Tracer)

    def log(self, level: int, msg: str, **fields: FieldValue) -> None:
        emit(self.logger, level, msg, **fields)
