import re

import pytest

from doxland_scanner.detectors import vocabulary
from doxland_scanner.detectors.pii import LABELS, MARKERS
from doxland_scanner.text import Document


def _found(vocab: vocabulary.Vocabulary, text: str) -> list[tuple[str, str | None]]:
    return [(match.group(), vocab.category(match.group())) for match in vocab.search(text)]


def test_trie_prefers_the_longest_word() -> None:
    vocab = vocabulary.build({"a": ("tel", "tel no"), "b": ("telefon",)})
    assert _found(vocab, "telefon: tel no: tel:") == [
        ("telefon", "b"),
        ("tel no", "a"),
        ("tel", "a"),
    ]


def test_spaced_words_need_word_boundaries() -> None:
    vocab = vocabulary.build({"x": ("adres", "ul.")})
    assert _found(vocab, "adresi xadres adres ul.lenina mul.x") == [
        ("adres", "x"),
        ("ul.", "x"),
    ]


def test_unspaced_scripts_match_inside_text() -> None:
    vocab = vocabulary.build({"x": ("住所", "주소", "ที่อยู่")})
    assert [word for word, _ in _found(vocab, "現住所：東京 자택주소 ที่อยู่ปัจจุบัน")] == [
        "住所",
        "주소",
        "ที่อยู่",
    ]


def test_words_are_folded_before_matching() -> None:
    vocab = vocabulary.build({"x": ("Doğum Tarihi", "ŞİFRE")})
    assert set(vocab.categories) == {"dogum tarihi", "sifre"}
    assert vocab.category("dogum tarihi") == "x"


@pytest.mark.parametrize(
    "entries",
    [
        {"a": ("same",), "b": ("same",)},
        {"a": ("Same",), "b": ("same",)},
        {"a": ("",)},
        {"a": (" padded",)},
        {"a": ("x" * 65,)},
        {"a": ("line\nbreak",)},
        {"a": ("bidi\u202eword",)},
        {},
    ],
)
def test_invalid_vocabularies_fail_closed(entries: dict[str, tuple[str, ...]]) -> None:
    with pytest.raises(vocabulary.VocabularyError):
        vocabulary.build(entries)


def test_literal_trie_escapes_metacharacters() -> None:
    pattern = re.compile(vocabulary.literal_trie(["a.b", "a+b", "(x)"]))
    assert pattern.fullmatch("a.b")
    assert pattern.fullmatch("a+b")
    assert pattern.fullmatch("(x)")
    assert not pattern.fullmatch("axb")


def test_shipped_vocabularies_cover_every_category() -> None:
    assert set(LABELS.categories.values()) == {
        "name",
        "parent_name",
        "address",
        "birth_date",
        "phone",
        "national_id",
        "ssn",
        "ip_address",
        "location",
        "postal",
        "email",
        "ignore",
    }
    assert set(MARKERS.categories.values()) == {"street", "area", "door"}
    expected = {
        "ad soyad": "name",
        "фио": "name",
        "姓名": "name",
        "dogum tarihi": "birth_date",
        "पता": "address",
        "kod pocztowy": "postal",
        "کد ملی": "national_id",
        "nama ibu kandung": "parent_name",
        "e-posta adresi": "email",
        "wallet address": "ignore",
    }
    for word, category in expected.items():
        assert LABELS.category(word) == category, word


def test_rejected_candidates_do_not_hide_later_words() -> None:
    vocab = vocabulary.build({"x": ("home address", "address")})
    assert _found(vocab, "xhome address: here") == [("address", "x")]
    assert _found(vocab, "myaddress home address") == [("home address", "x")]


def test_vocabulary_matches_report_lines() -> None:
    vocab = vocabulary.build({"x": ("adres",)})
    doc = Document("one\nadres: a\n\nxadres adres\n")
    assert [line for line, _ in vocab.matches(doc)] == [2, 4]
