import argparse
import asyncio
import hashlib
import json
import statistics
import sys
import time
from collections.abc import Callable, Sequence

from doxland_scanner import RULESET
from doxland_scanner.detectors import FAMILIES
from doxland_scanner.pool import DEFAULT_SIZE, DetectorPool, Outcome
from doxland_scanner.text import MAX_CONTENT_BYTES, Document

MIN_SIZE = 1024
MAX_ROUNDS = 50
MAX_SCANS = 1000
PROSE = (
    "The quick brown fox jumps over the lazy dog while the build runs.",
    "Bugün hava çok güzel, sahile gidip biraz yürüyüş yapacağız.",
    "Привет! Сегодня мы обсуждаем новый релиз и планы на неделю.",
    "مرحبا بكم في المنتدى، يرجى قراءة القواعد قبل النشر.",
    "سلام، امروز درباره‌ی نسخه‌ی جدید صحبت می‌کنیم.",
    "今日は新しいリリースについて話しましょう。",
    "我们今天讨论新的版本和下周的计划。",
    "오늘은 새로운 릴리스에 대해 이야기합니다.",
    "आज हम नई रिलीज़ के बारे में बात करेंगे।",
    "Hôm nay chúng ta sẽ thảo luận về bản phát hành mới.",
    "Hoje vamos conversar sobre a nova versão do sistema.",
    "วันนี้เราจะพูดถึงเวอร์ชันใหม่ของระบบ",
)
CODE = (
    "def handler(request):\n    token = os.environ['API_TOKEN']\n    return Response(status=200)",
    "for (let i = 0; i < items.length; i++) { console.log(items[i].id, items[i].name); }",
    "SELECT id, name, created_at FROM users WHERE id = $1 LIMIT 50;",
)
LOG = "2026-10-31T09:00:{s:02d}Z INFO request_id=4f2a{n:04x} route=/p/{{id}} status=200 ms={n}"
RECORDS = (
    "Ad Soyad: Ahmet Yılmaz | Tel: +90 532 {a:03d} {b:02d} {c:02d} | Adres: Gül Sk. No: {a}",
    "Jane Roe,1985-04-12,+44 20 7{a:03d} {n:04d},{b} Oak Street",
    '{{"full_name": "User {n}", "email": "user{n}@mail.example-mail.org", '
    '"phone": "+49 151 {n:08d}"}}',
    "ФИО: Иванов И.И., тел. +7 912 {a:03d}-{b:02d}-{c:02d}, г. Москва, ул. Ленина, д. {a}",
    "https://docs.example.org/guide/{n} and https://bit.ly/{n:x}",
)


def _draws(seed: int, index: int) -> tuple[int, ...]:
    digest = hashlib.blake2b(f"{seed}:{index}".encode(), digest_size=16).digest()
    return tuple(int.from_bytes(digest[offset : offset + 4]) for offset in range(0, 16, 4))


def synthetic_corpus(size: int, seed: int = 7) -> str:
    parts: list[str] = []
    total = 0
    index = 0
    while total < size:
        roll, pick, first, second = _draws(seed, index)
        a, b, c = 100 + first % 900, 10 + second % 90, 10 + (first >> 8) % 90
        share = roll % 100
        if share < 35:
            text = PROSE[pick % len(PROSE)]
        elif share < 60:
            text = CODE[pick % len(CODE)]
        elif share < 85:
            text = LOG.format(s=index % 60, n=index)
        else:
            text = RECORDS[pick % len(RECORDS)].format(n=index, a=a, b=b, c=c)
        parts.append(text)
        total += len(text.encode("utf-8")) + 1
        index += 1
    return "\n".join(parts)


def _summary(samples: Sequence[float], size: int) -> dict[str, float]:
    ordered = sorted(samples)
    median = statistics.median(ordered)
    p95 = ordered[min(len(ordered) - 1, round(0.95 * (len(ordered) - 1)))]
    return {
        "median_seconds": round(median, 6),
        "p95_seconds": round(p95, 6),
        "bytes_per_second": round(size / median) if median > 0 else 0,
    }


def measure_families(content: str, rounds: int) -> dict[str, dict[str, float]]:
    size = len(content.encode("utf-8"))
    results: dict[str, dict[str, float]] = {}
    for name, family in sorted(FAMILIES.items()):
        samples: list[float] = []
        for _ in range(rounds):
            doc = Document(content)
            started = time.perf_counter()
            family(doc)
            samples.append(time.perf_counter() - started)
        results[name] = _summary(samples, size)
    return results


async def measure_pool(content: str, scans: int, slots: int) -> dict[str, float]:
    pool = DetectorPool(size=slots)
    await pool.start()
    try:
        started = time.perf_counter()
        outputs = await asyncio.gather(*(pool.scan(content) for _ in range(scans)))
        elapsed = time.perf_counter() - started
    finally:
        await pool.close()
    incomplete = sum(
        1
        for output in outputs
        if any(result.outcome is not Outcome.OK for result in output.results)
    )
    size = len(content.encode("utf-8"))
    return {
        "scans": scans,
        "slots": slots,
        "seconds": round(elapsed, 6),
        "scans_per_second": round(scans / elapsed, 3) if elapsed > 0 else 0.0,
        "bytes_per_second": round(scans * size / elapsed) if elapsed > 0 else 0,
        "incomplete": incomplete,
    }


class RangeError(argparse.ArgumentTypeError):
    def __init__(self, low: int, high: int) -> None:
        super().__init__(f"must be a whole number between {low} and {high}")


def _bounded(low: int, high: int) -> Callable[[str], int]:
    def parse(raw: str) -> int:
        if not raw.isascii() or not raw.isdigit() or len(raw) > 8 or not low <= int(raw) <= high:
            raise RangeError(low, high)
        return int(raw)

    return parse


def parse_args(argv: Sequence[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="python -I -m doxland_scanner.bench",
        description="Measure detector throughput on a synthetic multilingual corpus.",
    )
    parser.add_argument("--size", type=_bounded(MIN_SIZE, MAX_CONTENT_BYTES), default=1 << 20)
    parser.add_argument("--rounds", type=_bounded(1, MAX_ROUNDS), default=5)
    parser.add_argument("--scans", type=_bounded(0, MAX_SCANS), default=20)
    parser.add_argument("--slots", type=_bounded(1, 16), default=DEFAULT_SIZE)
    return parser.parse_args(argv)


def run(argv: Sequence[str]) -> dict[str, object]:
    args = parse_args(argv)
    size, rounds, scans, slots = int(args.size), int(args.rounds), int(args.scans), int(args.slots)
    content = synthetic_corpus(size)
    report: dict[str, object] = {
        "ruleset": RULESET,
        "bytes": len(content.encode("utf-8")),
        "families": measure_families(content, rounds),
    }
    if scans:
        report["pool"] = asyncio.run(measure_pool(content, scans, slots))
    return report


def main() -> int:
    sys.stdout.write(json.dumps(run(sys.argv[1:]), sort_keys=True) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
