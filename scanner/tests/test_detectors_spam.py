import pytest

from doxland_scanner.detectors import spam
from doxland_scanner.findings import Finding, Severity
from doxland_scanner.lists import DataFileError
from doxland_scanner.text import Document, fold_lexical


def _scan(text: str) -> dict[str, Finding]:
    return {finding.detector: finding for finding in spam.scan(Document(text))}


def test_repetition_is_flagged() -> None:
    text = "BUY NOW cheap pills\n" * 55 + "\n".join(f"line {i}" for i in range(5))
    finding = _scan(text)["spam.repetition"]
    assert finding.severity is Severity.MEDIUM
    assert finding.evidence[0].to_json() == {
        "count": 55,
        "sample": "55 of 60 non-empty lines are identical",
    }
    assert finding.evidence[1].to_json()["line"] == 1
    assert "pills" not in str(finding.to_json())


@pytest.mark.parametrize(
    "text",
    [
        "same line\n" * 49,
        "same line\n" * 70 + "\n".join(f"other {i}" for i in range(30)),
        "\n" * 500,
        "\n".join(f"distinct line {i}" for i in range(200)),
    ],
)
def test_repetition_thresholds(text: str) -> None:
    assert "spam.repetition" not in _scan(text)


def test_link_farm_is_flagged() -> None:
    text = "\n".join(f"best deal https://shop{i % 3}.example.net/item/{i}" for i in range(25))
    finding = _scan(text)["spam.link_farm"]
    assert finding.evidence[0].to_json()["sample"] == "25 URLs on 25 of 25 non-empty lines"
    assert finding.evidence[1].to_json() == {"count": 3, "sample": "3 distinct hosts"}


def test_sparse_links_are_not_a_farm() -> None:
    lines = [f"prose line {i}" for i in range(200)]
    for i in range(0, 200, 8):
        lines[i] += f" https://docs.example.org/page/{i}"
    assert "spam.link_farm" not in _scan("\n".join(lines))
    few = "\n".join(f"https://example.org/{i}" for i in range(19))
    assert "spam.link_farm" not in _scan(few)


def test_keywords_are_counted() -> None:
    text = (
        "Free Spins today! casino bonus and NO DEPOSIT BONUS.\n"
        "DENEME BONUSU veren siteler, ka\u00e7ak bahis.\n"
        "CANLI BAH\u0130S\n"
    )
    finding = _scan(text)["spam.keywords"]
    assert finding.severity is Severity.LOW
    phrases = {item.to_json()["sample"] for item in finding.evidence}
    assert {"free spins", "casino bonus", "no deposit bonus", "deneme bonusu"} <= phrases
    assert "canl\u0131 bahis" in phrases
    assert "ka\u00e7ak bahis" in phrases


def test_keywords_need_five_hits_and_word_boundaries() -> None:
    assert "spam.keywords" not in _scan("free spins casino bonus click here act now")
    assert "spam.keywords" not in _scan("freespinsx " * 10 + "xviagra " * 10)


@pytest.mark.parametrize(
    ("text", "locale"),
    [
        ("Situs judi online, slot gacor maxwin! judi bola dan togel online", "id"),
        ("オンラインカジノ 入金不要ボーナス フリースピン オンラインカジノ 出会い系", "ja"),
        ("网上赌场 百家乐 时时彩 六合彩 体育投注", "zh-CN"),
        ("เว็บพนัน สล็อตออนไลน์ บาคาร่า แทงบอล เครดิตฟรี", "th"),
        ("온라인카지노 바카라사이트 토토사이트 먹튀검증 카지노사이트", "ko"),
        (
            "Казино онлайн! Бонус без депозита, бесплатные спины, ставки на спорт, накрутка лайков",
            "ru",
        ),
        ("كازينو اون لاين، مراهنات رياضية، شراء متابعين، زيادة متابعين، فياجرا", "ar"),
        ("کازینو آنلاین — سایت شرط\u200cبندی، خرید فالوور، فالوور رایگان، بازی انفجار", "fa"),
        ("ऑनलाइन कैसीनो, सट्टा मटका, ऑनलाइन सट्टा, फॉलोअर्स खरीदें, सट्टा किंग", "hi"),
        (
            "cassino online, bônus sem depósito, rodadas grátis, jogo do tigrinho, fortune tiger",
            "pt-BR",
        ),
        ("nhà cái uy tín, cá cược bóng đá, nổ hũ, tài xỉu, lô đề", "vi"),
        ("Freispiele und Sportwetten, Bonus ohne Einzahlung, Follower kaufen, Likes kaufen", "de"),
    ],
)
def test_keywords_in_many_languages(text: str, locale: str) -> None:
    finding = _scan(text)["spam.keywords"]
    locales = str(finding.evidence[0].to_json()["sample"])
    assert locale in locales.removeprefix("locales: ").split(", ")


def test_keyword_matching_folds_case_marks_and_spelling() -> None:
    hits = spam.keyword_hits(fold_lexical("NHA CAI UY TIN nhà cái uy tín Nhà Cái Uy Tín"))
    assert sum(hits.values()) == 3
    assert {phrase.display for phrase in hits} == {"nhà cái uy tín"}


def test_tokens_must_match_whole_words() -> None:
    hits = spam.keyword_hits(fold_lexical("slotgacor situsjudi casinobonus xviagra viagrax"))
    assert sum(hits.values()) == 0
    split = spam.keyword_hits(fold_lexical("judi\nonline"))
    assert sum(split.values()) == 1


def test_every_locale_has_phrases() -> None:
    assert len(spam.INDEX.locales) == 27
    phrases = [*spam.INDEX.unspaced, *(p for group in spam.INDEX.by_last.values() for p in group)]
    assert {locale for phrase in phrases for locale in phrase.locales} == spam.INDEX.locales


def test_index_refuses_duplicates_after_folding() -> None:
    with pytest.raises(DataFileError):
        spam.build_index({"tr": ("canlı bahis", "CANLI BAHIS")})
    with pytest.raises(DataFileError):
        spam.build_index({"en": ("a b c d e f g h i",)})
    index = spam.build_index({"en": ("online casino",), "de": ("Online Casino",)})
    phrase = index.by_last["casino"][0]
    assert phrase.locales == frozenset({"en", "de"})


def test_repetition_ignores_case_and_spacing() -> None:
    text = "".join(("BUY  now cheap\n" if i % 2 else "buy now   CHEAP\n") for i in range(60))
    assert "spam.repetition" in _scan(text)
