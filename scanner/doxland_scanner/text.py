import re
import unicodedata
from collections.abc import Iterator
from dataclasses import dataclass
from functools import cached_property

WINDOW = 4096
OVERLAP = 512
BLOCK = 65536
MAX_CONTENT_BYTES = 2 * 1024 * 1024
MASK_REVEAL = 4
MASK_MIN_LENGTH = 8
KINDS = ("text", "code", "mixed", "data", "log", "diff", "markdown", "art")

_DROP_CATEGORIES = frozenset({"Cc", "Cf", "Cs", "Co", "Cn", "Zl", "Zp"})
_MARKS = re.compile(
    "[\u0300-\u036f\u0483-\u0489\u064b-\u065f\u0670\u1ab0-\u1aff\u1dc0-\u1dff"
    "\u20d0-\u20ff\ufe20-\ufe2f]"
)
_NON_ASCII_DIGIT = re.compile(r"(?![0-9])\d")
_FULLWIDTH = re.compile("[\uff01-\uff5e\u3000]")
_ARABIC_SEPARATORS = ("\u066b", "\u066c")
_FULLWIDTH_TABLE = {code: code - 0xFEE0 for code in range(0xFF01, 0xFF5F)} | {0x3000: 0x20}
_NUMERIC_TABLE = _FULLWIDTH_TABLE | {0x066B: 0x2E, 0x066C: 0x2C, 0x060C: 0x2C}
_UNIFY = (
    ("\u0131", "i"),
    ("\u064a", "\u06cc"),
    ("\u0649", "\u06cc"),
    ("\u0643", "\u06a9"),
    ("\u06c1", "\u0647"),
    ("\u0629", "\u0647"),
    ("\u0640", ""),
    ("\u200c", " "),
    ("\u200d", ""),
    ("\u00a0", " "),
    ("\u202f", " "),
)


def _ascii_digit(match: re.Match[str]) -> str:
    return str(unicodedata.digit(match.group(), 0))


def fold_digits(text: str) -> str:
    if text.isascii():
        return text
    if _FULLWIDTH.search(text) is not None or any(sep in text for sep in _ARABIC_SEPARATORS):
        text = text.translate(_NUMERIC_TABLE)
    return _NON_ASCII_DIGIT.sub(_ascii_digit, text)


def fold_lexical(text: str) -> str:
    if text.isascii():
        return text.lower()
    folded = unicodedata.normalize("NFD", text).casefold()
    folded = unicodedata.normalize("NFC", _MARKS.sub("", folded))
    for source, target in _UNIFY:
        if source in folded:
            folded = folded.replace(source, target)
    if _FULLWIDTH.search(folded) is not None:
        folded = folded.translate(_FULLWIDTH_TABLE)
    return _NON_ASCII_DIGIT.sub(_ascii_digit, folded)


@dataclass(frozen=True, slots=True)
class Chunk:
    text: str
    line: int


class LineLocator:
    __slots__ = ("_base", "_line", "_pos", "_text")

    def __init__(self, chunk: Chunk) -> None:
        self._text = chunk.text
        self._base = chunk.line
        self._pos = 0
        self._line = 0

    def line_at(self, pos: int) -> int:
        if pos < self._pos:
            self._pos = 0
            self._line = 0
        self._line += self._text.count("\n", self._pos, pos)
        self._pos = pos
        return self._base + self._line


def _line_chunks(lines: list[str], first: int) -> list[Chunk]:
    chunks: list[Chunk] = []
    pending: list[str] = []
    pending_start = first
    pending_size = 0
    for index, line in enumerate(lines, start=first):
        if len(line) > WINDOW:
            if pending:
                chunks.append(Chunk("\n".join(pending), pending_start))
                pending = []
                pending_size = 0
            step = WINDOW - OVERLAP
            for start in range(0, len(line) - OVERLAP, step):
                chunks.append(Chunk(line[start : start + WINDOW], index))
            pending_start = index + 1
            continue
        if not pending:
            pending_start = index
        pending.append(line)
        pending_size += len(line) + 1
        if pending_size >= BLOCK:
            chunks.append(Chunk("\n".join(pending), pending_start))
            pending = []
            pending_size = 0
    if pending:
        chunks.append(Chunk("\n".join(pending), pending_start))
    return chunks


def _unix(block: str) -> str:
    if "\r" not in block:
        return block
    return block.replace("\r\n", "\n").removesuffix("\r")


def _build_chunks(content: str) -> tuple[Chunk, ...]:
    chunks: list[Chunk] = []
    position = 0
    line = 1
    size = len(content)
    while position <= size:
        end = content.find("\n", min(position + BLOCK, size))
        end = size if end < 0 else end
        block = content[position:end]
        parts = block.split("\n")
        if max(map(len, parts)) <= WINDOW:
            chunks.append(Chunk(_unix(block), line))
        else:
            chunks.extend(_line_chunks([part.removesuffix("\r") for part in parts], line))
        line += block.count("\n") + 1
        position = end + 1
    return tuple(chunks)


class Document:
    def __init__(self, content: str, kind: str | None = None) -> None:
        if kind is not None and kind not in KINDS:
            raise ValueError(kind)
        self.content = content
        self.kind = kind
        lines = content.split("\n")
        if "\r" in content:
            lines = [line.removesuffix("\r") for line in lines]
        self.lines = lines
        self.chunks = _build_chunks(content)

    @cached_property
    def nonempty_lines(self) -> int:
        return sum(1 for line in self.lines if line.strip())

    @cached_property
    def folded(self) -> str:
        return self.content.casefold()

    @cached_property
    def numeric(self) -> Document:
        converted = fold_digits(self.content)
        return self if converted == self.content else Document(converted, self.kind)

    @cached_property
    def lexical(self) -> Document:
        converted = fold_lexical(self.content)
        return self if converted == self.content else Document(converted, self.kind)

    def contains(self, needles: tuple[str, ...]) -> bool:
        return not needles or any(needle in self.content for needle in needles)

    def matches(self, pattern: re.Pattern[str]) -> Iterator[tuple[int, re.Match[str]]]:
        for chunk in self.chunks:
            locator = LineLocator(chunk)
            for match in pattern.finditer(chunk.text):
                yield locator.line_at(match.start()), match

    def gated(
        self, gate: re.Pattern[str], pattern: re.Pattern[str]
    ) -> Iterator[tuple[int, re.Match[str]]]:
        for chunk in self.chunks:
            locator = LineLocator(chunk)
            text = chunk.text
            for span in gate.finditer(text):
                for match in pattern.finditer(text, span.start(), min(len(text), span.end() + 1)):
                    yield locator.line_at(match.start()), match


def sanitize(text: str, limit: int = 120) -> str:
    kept = "".join(
        " " if ch == "\t" or unicodedata.category(ch) == "Zs" else ch
        for ch in text[: limit * 4]
        if ch == "\t" or unicodedata.category(ch) not in _DROP_CATEGORIES
    )
    collapsed = " ".join(kept.split())
    if len(collapsed) <= limit:
        return collapsed
    return collapsed[: limit - 3].rstrip() + "..."


def mask_secret(value: str) -> str:
    size = len(value)
    if size >= 20:
        return value[:4] + "*" * min(size - 8, 40) + value[-4:]
    if size >= 12:
        return value[:4] + "*" * (size - 4)
    return "*" * max(size, 4)


def mask_email(local: str, domain: str) -> str:
    return sanitize(f"{local[:1]}***@{domain.lower()}", 120)


def mask_digits(digits: str, prefix: str = "") -> str:
    if len(digits) < MASK_MIN_LENGTH:
        return prefix + "*" * max(len(digits), MASK_REVEAL)
    return prefix + "*" * (len(digits) - MASK_REVEAL) + digits[-MASK_REVEAL:]


def mask_name(value: str) -> str:
    return f"{value[:1]}***" if value else "***"


def normalized_length(content: str) -> int:
    unified = content.replace("\r\n", "\n").replace("\r", "\n")
    composed = unicodedata.normalize("NFC", unified)
    lines = [line.rstrip(" \t") for line in composed.split("\n")]
    start = next((i for i, line in enumerate(lines) if line), None)
    if start is None:
        return 0
    end = max(i for i, line in enumerate(lines) if line)
    return len("\n".join(lines[start : end + 1]).encode("utf-8"))
