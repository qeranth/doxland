import math
from dataclasses import dataclass, field

SCAN_BUCKETS = (0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0)
MAX_SERIES = 512
MAX_LABEL_VALUE = 128


def _escape(value: str) -> str:
    return value.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")


def _number(value: float) -> str:
    if math.isnan(value):
        return "NaN"
    if math.isinf(value):
        return "+Inf" if value > 0 else "-Inf"
    if value == int(value) and abs(value) < 2**53:
        return str(int(value))
    return repr(value)


def _labels(names: tuple[str, ...], values: tuple[str, ...], extra: str = "") -> str:
    pairs = [f'{name}="{_escape(value)}"' for name, value in zip(names, values, strict=True)]
    if extra:
        pairs.append(extra)
    return "{" + ",".join(pairs) + "}" if pairs else ""


@dataclass(slots=True)
class Counter:
    name: str
    help: str
    labels: tuple[str, ...] = ()
    values: dict[tuple[str, ...], float] = field(default_factory=dict)

    def inc(self, *labels: str, amount: float = 1.0) -> None:
        if len(labels) != len(self.labels) or not math.isfinite(amount) or amount < 0:
            raise ValueError(self.name)
        key = tuple(label[:MAX_LABEL_VALUE] for label in labels)
        if key not in self.values and len(self.values) >= MAX_SERIES:
            return
        self.values[key] = self.values.get(key, 0.0) + amount

    def value(self, *labels: str) -> float:
        return self.values.get(labels, 0.0)

    def render(self) -> list[str]:
        lines = [f"# HELP {self.name} {self.help}", f"# TYPE {self.name} counter"]
        if not self.labels:
            lines.append(f"{self.name} {_number(self.values.get((), 0.0))}")
        for key in sorted(self.values) if self.labels else ():
            lines.append(f"{self.name}{_labels(self.labels, key)} {_number(self.values[key])}")
        return lines


@dataclass(slots=True)
class Gauge:
    name: str
    help: str
    current: float = 0.0

    def set(self, value: float) -> None:
        if not math.isfinite(value):
            raise ValueError(self.name)
        self.current = value

    def render(self) -> list[str]:
        return [
            f"# HELP {self.name} {self.help}",
            f"# TYPE {self.name} gauge",
            f"{self.name} {_number(self.current)}",
        ]


@dataclass(slots=True)
class Histogram:
    name: str
    help: str
    buckets: tuple[float, ...] = SCAN_BUCKETS
    counts: list[int] = field(default_factory=list)
    total: float = 0.0
    observations: int = 0

    def __post_init__(self) -> None:
        if list(self.buckets) != sorted(set(self.buckets)) or not all(
            math.isfinite(bound) and bound > 0 for bound in self.buckets
        ):
            raise ValueError(self.name)
        self.counts = [0] * len(self.buckets)

    def observe(self, value: float) -> None:
        if not math.isfinite(value) or value < 0:
            raise ValueError(self.name)
        for index, bound in enumerate(self.buckets):
            if value <= bound:
                self.counts[index] += 1
        self.total += value
        self.observations += 1

    def render(self) -> list[str]:
        lines = [f"# HELP {self.name} {self.help}", f"# TYPE {self.name} histogram"]
        for bound, count in zip(self.buckets, self.counts, strict=True):
            lines.append(f'{self.name}_bucket{{le="{_number(bound)}"}} {count}')
        lines.append(f'{self.name}_bucket{{le="+Inf"}} {self.observations}')
        lines.append(f"{self.name}_sum {_number(self.total)}")
        lines.append(f"{self.name}_count {self.observations}")
        return lines


class ScannerMetrics:
    def __init__(self) -> None:
        self.events = Counter("doxland_scanner_events_total", "Stream events handled.", ("type",))
        self.scans = Counter(
            "doxland_scanner_scans_total",
            "Paste scans by result and document kind.",
            ("result", "kind"),
        )
        self.history = Counter(
            "doxland_scanner_history_scans_total",
            "Superseded revisions scanned after a restore, by result.",
            ("result",),
        )
        self.flags = Counter(
            "doxland_scanner_flags_total", "Flags submitted to core.", ("flag_type", "severity")
        )
        self.verdicts = Counter(
            "doxland_scanner_verdicts_total", "Verdicts stored by core, by outcome.", ("outcome",)
        )
        self.title_findings = Counter(
            "doxland_scanner_title_findings_total",
            "Title findings stored by core, by flag type.",
            ("flag_type",),
        )
        self.detector_timeouts = Counter(
            "doxland_scanner_detector_timeouts_total", "Detector passes over budget.", ("detector",)
        )
        self.errors = Counter("doxland_scanner_errors_total", "Errors by stage.", ("stage",))
        self.dead_letters = Counter(
            "doxland_scanner_dead_letters_total", "Entries acknowledged after repeated failures."
        )
        self.trace_contexts = Counter(
            "doxland_scanner_trace_contexts_total",
            "Scans by origin of their trace context.",
            ("origin",),
        )
        self.spans_exported = Counter(
            "doxland_scanner_trace_spans_exported_total", "Spans accepted by the OTLP endpoint."
        )
        self.spans_dropped = Counter(
            "doxland_scanner_trace_spans_dropped_total", "Sampled spans dropped before export."
        )
        self.export_failures = Counter(
            "doxland_scanner_trace_export_failures_total", "Failed OTLP exports.", ("reason",)
        )
        self.scan_seconds = Histogram("doxland_scanner_scan_seconds", "Time to scan one paste.")
        self.scanned_bytes = Counter(
            "doxland_scanner_scanned_bytes_total",
            "UTF-8 bytes of content run through the detectors.",
        )
        self.child_safety = Counter(
            "doxland_scanner_child_safety_total",
            "Child-safety verdicts stored by core, by result.",
            ("result",),
        )
        self.child_safety_attempts = Counter(
            "doxland_scanner_child_safety_attempts_total",
            "Calls to the child-safety adapter, by outcome.",
            ("outcome",),
        )
        self.child_safety_seconds = Histogram(
            "doxland_scanner_child_safety_seconds", "Time of one child-safety adapter call."
        )
        self.child_safety_up = Gauge(
            "doxland_scanner_child_safety_up",
            "1 while the child-safety adapter answers, 0 after a check found it unavailable.",
            1.0,
        )
        self.photo_events = Counter(
            "doxland_scanner_photo_events_total",
            "Photo events handled, by outcome.",
            ("outcome",),
        )
        self.crew_scans = Counter(
            "doxland_scanner_crew_scans_total",
            "Crew name and description scans, by result.",
            ("result",),
        )
        self.stream_acks = Counter(
            "doxland_scanner_stream_acks_total", "Stream acknowledgements, by result.", ("result",)
        )
        self.stream_recoveries = Counter(
            "doxland_scanner_stream_recoveries_total",
            "Consumer group recoveries after a read was refused, by result.",
            ("result",),
        )
        self.pending = Gauge("doxland_scanner_pending", "Entries pending in the consumer group.")
        self.valkey_up = Gauge("doxland_scanner_valkey_up", "1 while Valkey answers, else 0.", 1.0)

    def render(self) -> str:
        lines: list[str] = []
        for metric in (
            self.events,
            self.scans,
            self.history,
            self.flags,
            self.verdicts,
            self.title_findings,
            self.detector_timeouts,
            self.errors,
            self.dead_letters,
            self.trace_contexts,
            self.spans_exported,
            self.spans_dropped,
            self.export_failures,
            self.scan_seconds,
            self.scanned_bytes,
            self.child_safety,
            self.child_safety_attempts,
            self.child_safety_seconds,
            self.child_safety_up,
            self.photo_events,
            self.crew_scans,
            self.stream_acks,
            self.stream_recoveries,
            self.pending,
            self.valkey_up,
        ):
            lines.extend(metric.render())
        return "\n".join(lines) + "\n"
