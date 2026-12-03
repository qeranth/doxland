from pathlib import Path

import pytest

from doxland_scanner import lists


@pytest.mark.parametrize(
    "raw",
    ["", "\n\n", "a\na\n", "ok\nbad\u202eentry\n", "ok\nzero\u200bwidth\n"],
)
def test_entries_fail_closed(raw: str) -> None:
    with pytest.raises(lists.DataFileError) as caught:
        lists._parse(raw, "sample.txt")
    assert caught.value.name == "sample.txt"


def test_shipped_lists_load() -> None:
    assert "bit.ly" in lists.load_hosts("shorteners.txt")
    assert "com.br" in lists.load_hosts("multi_part_suffixes.txt")
    phrases = lists.load_locale_phrases("spam")
    assert set(phrases) == lists.LOCALES
    assert all(phrases[locale] for locale in phrases)


def _package(tmp_path: Path, files: dict[str, bytes]) -> Path:
    spam = tmp_path / "data" / "spam"
    spam.mkdir(parents=True)
    for locale in lists.LOCALES:
        (spam / f"{locale}.txt").write_bytes(b"one phrase\n")
    for name, content in files.items():
        (spam / name).write_bytes(content)
    return tmp_path


@pytest.mark.parametrize(
    ("name", "content"),
    [
        ("xx.txt", b"stray locale\n"),
        ("en.md", b"wrong suffix\n"),
        ("en.txt", b"\xef\xbb\xbfbom first\n"),
        ("en.txt", b"\xff\xfe broken utf-8\n"),
        ("en.txt", b"double  space\n"),
        ("en.txt", b"x\n"),
        ("en.txt", b"y" * 65 + b"\n"),
        ("en.txt", b"a\n" * 2 + b"z" * (1 << 20)),
    ],
)
def test_locale_phrases_fail_closed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, name: str, content: bytes
) -> None:
    root = _package(tmp_path, {name: content})
    monkeypatch.setattr(lists, "files", lambda _: root)
    with pytest.raises(lists.DataFileError):
        lists.load_locale_phrases("spam")


def test_missing_locale_fails_closed(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    root = _package(tmp_path, {})
    (root / "data" / "spam" / "tr.txt").unlink()
    monkeypatch.setattr(lists, "files", lambda _: root)
    with pytest.raises(lists.DataFileError) as caught:
        lists.load_locale_phrases("spam")
    assert caught.value.name == "spam"


def test_hosts_must_be_valid(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "data").mkdir()
    (tmp_path / "data" / "hosts.txt").write_text("good.example\nBad_Host\n", encoding="utf-8")
    monkeypatch.setattr(lists, "files", lambda _: tmp_path)
    with pytest.raises(lists.DataFileError):
        lists.load_hosts("hosts.txt")
    with pytest.raises(lists.DataFileError):
        lists.load_hosts("missing.txt")
