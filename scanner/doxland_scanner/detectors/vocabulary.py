import heapq
import re
from collections.abc import Callable, Iterable, Iterator, Mapping
from dataclasses import dataclass

from doxland_scanner.text import Document, LineLocator, fold_lexical

MAX_WORD = 64
MAX_WORDS = 4096

_UNSPACED_RANGES = (
    (0x0E00, 0x0EFF),
    (0x1000, 0x109F),
    (0x1100, 0x11FF),
    (0x1780, 0x17FF),
    (0x2E80, 0x2FDF),
    (0x3040, 0x30FF),
    (0x3130, 0x318F),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xAC00, 0xD7AF),
    (0xF900, 0xFAFF),
)


class VocabularyError(ValueError):
    pass


def unspaced(ch: str) -> bool:
    code = ord(ch)
    return any(low <= code <= high for low, high in _UNSPACED_RANGES)


def _wordlike(ch: str) -> bool:
    return ch.isalnum() or ch == "_"


def needs_leading(word: str) -> bool:
    return _wordlike(word[0]) and not unspaced(word[0])


def needs_trailing(word: str) -> bool:
    return not unspaced(word[0]) and _wordlike(word[-1]) and not unspaced(word[-1])


type Trie = dict[str, Trie]
type Trailing = Callable[[str], bool]


def _never(word: str) -> bool:
    return False


def literal_trie(words: Iterable[str], trailing: Trailing = _never) -> str:
    root: Trie = {}
    for word in words:
        node = root
        for ch in word:
            node = node.setdefault(ch, {})
        node[""] = {}
    return _emit(root, "", trailing)


def _emit(node: Trie, path: str, trailing: Trailing) -> str:
    branches = [
        re.escape(ch) + _emit(child, path + ch, trailing)
        for ch, child in sorted(node.items())
        if ch
    ]
    if "" in node:
        branches.append(r"(?!\w)" if trailing(path) else "")
    if not branches:
        return ""
    if len(branches) == 1:
        return branches[0]
    return "(?:" + "|".join(branches) + ")"


def _check(word: str) -> str:
    folded = fold_lexical(word)
    if (
        not 1 <= len(folded) <= MAX_WORD
        or folded != folded.strip()
        or "\n" in folded
        or not folded.isprintable()
        or fold_lexical(folded) != folded
    ):
        raise VocabularyError(word)
    return folded


def _order(match: re.Match[str]) -> tuple[int, int]:
    return match.start(), -match.end()


@dataclass(frozen=True, slots=True)
class Vocabulary:
    categories: Mapping[str, str]
    patterns: tuple[re.Pattern[str], ...]

    def category(self, word: str) -> str | None:
        return self.categories.get(word)

    def search(self, text: str) -> Iterator[re.Match[str]]:
        streams = [pattern.finditer(text) for pattern in self.patterns]
        last = 0
        for match in heapq.merge(*streams, key=_order):
            if match.start() >= last:
                last = match.end()
                yield match

    def matches(self, doc: Document) -> Iterator[tuple[int, re.Match[str]]]:
        for chunk in doc.chunks:
            locator = LineLocator(chunk)
            for match in self.search(chunk.text):
                yield locator.line_at(match.start()), match


def build(entries: Mapping[str, Iterable[str]]) -> Vocabulary:
    categories: dict[str, str] = {}
    for category, words in entries.items():
        for word in words:
            folded = _check(word)
            known = categories.get(folded)
            if known is not None and known != category:
                raise VocabularyError(word)
            categories[folded] = category
    if not categories or len(categories) > MAX_WORDS:
        raise VocabularyError("size")
    spaced = [word for word in categories if needs_leading(word)]
    other = [word for word in categories if not needs_leading(word)]
    patterns = tuple(
        re.compile(prefix + literal_trie(words, needs_trailing))
        for prefix, words in ((r"\b", spaced), ("", other))
        if words
    )
    return Vocabulary(categories, patterns)
