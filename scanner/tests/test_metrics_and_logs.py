import io
import json
import logging
import re

import pytest

from doxland_scanner.config import LogLevel
from doxland_scanner.logs import Telemetry, configure, emit
from doxland_scanner.metrics import MAX_SERIES, Counter, Histogram, ScannerMetrics
from doxland_scanner.tracing import SpanKind, Tracer, activate

LINE = re.compile(r"[a-z_]+(\{[a-z_]+=\"[^\"\n]*\"(,[a-z_]+=\"[^\"\n]*\")*\})? [0-9.e+Inf-]+")


def test_metrics_render_in_prometheus_text_format() -> None:
    metrics = ScannerMetrics()
    metrics.events.inc("paste.created")
    metrics.events.inc("paste.created")
    metrics.flags.inc("secret_leak", "high")
    metrics.detector_timeouts.inc("pii")
    metrics.scan_seconds.observe(0.03)
    metrics.scan_seconds.observe(7.0)
    metrics.pending.set(4)
    text = metrics.render()
    assert text.endswith("\n")
    for line in text.splitlines():
        assert line.startswith("# HELP ") or line.startswith("# TYPE ") or LINE.fullmatch(line)
    assert 'doxland_scanner_events_total{type="paste.created"} 2' in text
    assert 'doxland_scanner_flags_total{flag_type="secret_leak",severity="high"} 1' in text
    assert "doxland_scanner_dead_letters_total 0" in text
    assert 'doxland_scanner_scan_seconds_bucket{le="0.05"} 1' in text
    assert 'doxland_scanner_scan_seconds_bucket{le="10"} 2' in text
    assert 'doxland_scanner_scan_seconds_bucket{le="+Inf"} 2' in text
    assert "doxland_scanner_scan_seconds_count 2" in text
    assert "doxland_scanner_pending 4" in text
    for name in (
        "doxland_scanner_scans_total",
        "doxland_scanner_errors_total",
        "doxland_scanner_detector_timeouts_total",
    ):
        assert f"# TYPE {name} counter" in text


def test_label_values_are_escaped_and_series_are_capped() -> None:
    counter = Counter("doxland_test_total", "Test.", ("type",))
    counter.inc('a"b\\c\nd')
    assert 'doxland_test_total{type="a\\"b\\\\c\\nd"} 1' in counter.render()
    for index in range(MAX_SERIES + 50):
        counter.inc(str(index))
    assert len(counter.values) == MAX_SERIES
    with pytest.raises(ValueError, match="doxland_test_total"):
        counter.inc("a", "b")
    with pytest.raises(ValueError, match="doxland_test_total"):
        counter.inc("a", amount=-1)


def _capture(level: LogLevel = LogLevel.DEBUG) -> tuple[logging.Logger, io.StringIO]:
    stream = io.StringIO()
    return configure(level, stream), stream


def test_logs_are_json_lines_with_allowed_fields_only() -> None:
    logger, stream = _capture()
    emit(
        logger,
        logging.WARNING,
        "entry processing failed",
        paste_id="Ab3dE5gH9jK1",
        event_id="1793426600000-0",
        stage="fetch",
        content="SECRET CONTENT",
        password="hunter2",
        title="private title",
    )
    record = json.loads(stream.getvalue().strip())
    assert record["level"] == "warn"
    assert record["service"] == "scanner"
    assert record["msg"] == "entry processing failed"
    assert record["stage"] == "fetch"
    assert "paste_id" not in record
    assert "Ab3dE5gH9jK1" not in stream.getvalue()
    assert re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z", record["ts"])
    assert "content" not in record
    assert "SECRET" not in stream.getvalue()
    assert "hunter2" not in stream.getvalue()
    assert "1793426600000-0" not in stream.getvalue()


def test_log_values_are_sanitized_and_levels_filtered() -> None:
    logger, stream = _capture(LogLevel.WARN)
    emit(logger, logging.INFO, "hidden")
    emit(logger, logging.ERROR, "shown", code="a\nb\x1b[31m" + "x" * 500)
    lines = stream.getvalue().strip().splitlines()
    assert len(lines) == 1
    record = json.loads(lines[0])
    assert "\n" not in record["code"]
    assert "\x1b" not in record["code"]
    assert len(record["code"]) <= 200


def test_library_messages_are_not_copied() -> None:
    _, stream = _capture()
    logging.getLogger("httpx").warning("GET http://127.0.0.1/internal/v1/x?token=abc")
    record = json.loads(stream.getvalue().strip())
    assert record == {
        "ts": record["ts"],
        "level": "warn",
        "service": "scanner",
        "msg": "library event",
        "logger": "httpx",
    }


def test_telemetry_logs_through_the_scanner_logger() -> None:
    logger, stream = _capture()
    Telemetry(ScannerMetrics(), logger).log(logging.INFO, "scanner started", consumer="h-1")
    assert json.loads(stream.getvalue())["consumer"] == "h-1"


def test_log_lines_inside_a_span_carry_trace_ids() -> None:
    logger, stream = _capture()
    span = Tracer().start("scanner.entry", SpanKind.CONSUMER)
    with activate(span):
        emit(logger, logging.INFO, "inside", paste_id="Ab3dE5gH9jK1")
    emit(logger, logging.INFO, "outside", trace_id="forged")
    inside, outside = (json.loads(line) for line in stream.getvalue().splitlines())
    assert inside["trace_id"] == span.context.trace_id
    assert inside["span_id"] == span.context.span_id
    assert "trace_id" not in outside


def test_non_finite_values_never_break_json() -> None:
    logger, stream = _capture()
    emit(logger, logging.INFO, "odd", duration_ms=float("nan"), count=float("inf"))
    record = json.loads(stream.getvalue())
    assert record["duration_ms"] is None
    assert record["count"] is None


def test_metric_inputs_are_validated() -> None:
    metrics = ScannerMetrics()
    for bad in (float("nan"), float("inf"), -1.0):
        with pytest.raises(ValueError, match="doxland_scanner_scan_seconds"):
            metrics.scan_seconds.observe(bad)
    with pytest.raises(ValueError, match="doxland_scanner_pending"):
        metrics.pending.set(float("nan"))
    with pytest.raises(ValueError, match="doxland_scanner_errors_total"):
        metrics.errors.inc("x", amount=float("inf"))
    metrics.errors.inc("y" * 500)
    assert ("y" * 128,) in metrics.errors.values
    with pytest.raises(ValueError, match="bad"):
        Histogram("bad", "Bad.", (1.0, 0.5))
    text = metrics.render()
    for name in (
        "doxland_scanner_trace_contexts_total",
        "doxland_scanner_trace_spans_exported_total",
        "doxland_scanner_trace_spans_dropped_total",
        "doxland_scanner_trace_export_failures_total",
        "doxland_scanner_valkey_up 1",
    ):
        assert name in text
