from importlib.resources import files
from importlib.resources.abc import Traversable

MAX_ENTRIES = 10_000
MAX_FILE_BYTES = 1 << 20
MAX_LABEL = 63
MAX_HOST = 253
LOCALES = frozenset(
    {
        "ar",
        "bn",
        "cs",
        "de",
        "en",
        "es",
        "fa",
        "fil",
        "fr",
        "hi",
        "id",
        "it",
        "ja",
        "ko",
        "ms",
        "nl",
        "pl",
        "pt-BR",
        "ro",
        "ru",
        "sw",
        "th",
        "tr",
        "uk",
        "ur",
        "vi",
        "zh-CN",
    }
)

_HOST_CHARS = frozenset("abcdefghijklmnopqrstuvwxyz0123456789-")


class DataFileError(Exception):
    def __init__(self, name: str) -> None:
        super().__init__(name)
        self.name = name


def _read(resource: Traversable, name: str) -> str:
    try:
        raw = resource.read_bytes()
    except OSError as exc:
        raise DataFileError(name) from exc
    if len(raw) > MAX_FILE_BYTES or raw.startswith(b"\xef\xbb\xbf"):
        raise DataFileError(name)
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise DataFileError(name) from exc


def _parse(raw: str, name: str) -> tuple[str, ...]:
    entries = tuple(line.strip() for line in raw.splitlines() if line.strip())
    if not entries or len(entries) > MAX_ENTRIES or len(set(entries)) != len(entries):
        raise DataFileError(name)
    if not all(entry.isprintable() for entry in entries):
        raise DataFileError(name)
    return entries


def _entries(name: str) -> tuple[str, ...]:
    return _parse(_read(files("doxland_scanner").joinpath("data", name), name), name)


def valid_host(host: str) -> bool:
    if not 1 <= len(host) <= MAX_HOST:
        return False
    labels = host.split(".")
    return len(labels) >= 2 and all(
        1 <= len(label) <= MAX_LABEL
        and set(label) <= _HOST_CHARS
        and not label.startswith("-")
        and not label.endswith("-")
        for label in labels
    )


def load_hosts(name: str) -> frozenset[str]:
    entries = _entries(name)
    if not all(valid_host(entry) for entry in entries):
        raise DataFileError(name)
    return frozenset(entries)


def _valid_phrase(entry: str, minimum: int, maximum: int) -> bool:
    return minimum <= len(entry) <= maximum and entry == " ".join(entry.split())


def load_phrases(name: str, minimum: int = 2, maximum: int = 64) -> tuple[str, ...]:
    entries = _entries(name)
    if not all(
        _valid_phrase(entry, minimum, maximum) and entry == entry.casefold() for entry in entries
    ):
        raise DataFileError(name)
    return entries


def load_locale_phrases(
    directory: str, minimum: int = 2, maximum: int = 64
) -> dict[str, tuple[str, ...]]:
    root = files("doxland_scanner").joinpath("data", directory)
    found: dict[str, tuple[str, ...]] = {}
    for resource in sorted(root.iterdir(), key=lambda item: item.name):
        stem, dot, suffix = resource.name.rpartition(".")
        if not dot or suffix != "txt" or stem not in LOCALES or not resource.is_file():
            raise DataFileError(f"{directory}/{resource.name}")
        name = f"{directory}/{resource.name}"
        entries = _parse(_read(resource, name), name)
        if not all(_valid_phrase(entry, minimum, maximum) for entry in entries):
            raise DataFileError(name)
        found[stem] = entries
    if set(found) != LOCALES:
        raise DataFileError(directory)
    return found


def host_in(host: str, entries: frozenset[str]) -> str | None:
    labels = host.split(".")
    for index in range(len(labels) - 1):
        candidate = ".".join(labels[index:])
        if candidate in entries:
            return candidate
    return None
