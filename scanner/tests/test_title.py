import pytest

from doxland_scanner.detectors import FAMILIES, PASSES, TITLE, VERDICT_FAMILIES, family_of, title
from doxland_scanner.detectors import secrets as secret_rules
from doxland_scanner.findings import MAX_DETECTOR, CountEvidence, FlagType, Severity
from doxland_scanner.text import Document
from tests.helpers import TODAY, complete_identity, joined, luhn_complete, make_iban, tc_identity

TOKEN = joined("gh", "p_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A")
CARD = luhn_complete("453201511283036")
IBAN = make_iban("DE", "370400440532013000")
TCKN = tc_identity("348129567")
NIK = "3171074503900001"


def _scan(text: str) -> dict[str, CountEvidence]:
    found = title.scan(Document(text), TODAY)
    out: dict[str, CountEvidence] = {}
    for finding in found:
        assert finding.severity is Severity.MEDIUM
        assert len(finding.evidence) == 1
        evidence = finding.evidence[0]
        assert isinstance(evidence, CountEvidence)
        assert evidence.count == 1
        assert finding.detector.endswith(".title")
        assert family_of(finding.detector) == TITLE
        out[finding.detector] = evidence
    return out


def _types(text: str) -> dict[str, FlagType]:
    return {f.detector: f.flag_type for f in title.scan(Document(text), TODAY)}


def test_a_single_secret_in_the_title_is_a_finding_and_is_masked() -> None:
    found = _scan(f"deploy {TOKEN}")
    assert set(found) == {"secret.github_token.title"}
    assert TOKEN not in found["secret.github_token.title"].sample
    assert _types(f"deploy {TOKEN}") == {"secret.github_token.title": FlagType.SECRET_LEAK}


def test_link_rules_run_on_the_title() -> None:
    assert "link.ip_logger.title" in _scan("see https://grabify.link/AB12CD for the photo")
    assert "link.script_uri.title" in _types("click javascript:alert(document.cookie)")
    assert _types("see https://grabify.link/AB12CD")["link.ip_logger.title"] is (
        FlagType.MALICIOUS_LINK
    )


def test_confusable_hosts_in_titles_are_lookalikes() -> None:
    found = _types(f"login at https://g{chr(0x043E) * 2}gle.com/account")
    assert any(name.startswith("link.") for name in found)


def test_spam_keywords_need_two_hits_in_a_title() -> None:
    assert _scan("free robux") == {}
    found = _scan("free robux and free vbucks")
    assert set(found) == {"spam.keywords.title"}
    assert _types("free robux and free vbucks") == {"spam.keywords.title": FlagType.SPAM}


@pytest.mark.parametrize(
    ("text", "detector"),
    [
        ("mail person@mail.example-mail.org today", "pii.email.title"),
        ("call +90 532 123 45 67", "pii.phone.title"),
        (f"card {CARD[:4]} {CARD[4:8]} {CARD[8:12]} {CARD[12:]}", "pii.card.title"),
        (f"iban {IBAN}", "pii.iban.title"),
        (f"tc {TCKN}", "pii.tr_identity.title"),
        (f"NIK: {NIK}", "pii.national_id.title"),
    ],
)
def test_a_single_validated_personal_item_is_a_finding(text: str, detector: str) -> None:
    found = _scan(text)
    assert detector in found
    assert _types(text)[detector] is FlagType.PERSONAL_DATA
    sample = found[detector].sample
    for raw in ("person@", "123 45 67", CARD[4:12], IBAN[4:16], TCKN[:7], NIK[:10]):
        assert raw not in sample


@pytest.mark.parametrize(
    "text",
    [
        "card 4111 1111 1111 1111",
        f"card {CARD[:-1]}{(int(CARD[-1]) + 1) % 10}",
        f"iban {IBAN[:-1]}{(int(IBAN[-1]) + 1) % 10}",
        f"tc {TCKN[:-1]}{(int(TCKN[-1]) + 1) % 10}",
        f"plain number {NIK}",
        "mail someone@example.com",
        "release 2026.11.3 notes",
        "",
    ],
)
def test_invalid_or_unlabelled_items_are_not_findings(text: str) -> None:
    found = _scan(text)
    assert not {"pii.card.title", "pii.iban.title", "pii.national_id.title"} & set(found)
    assert "pii.email.title" not in found or "example.com" not in text
    if "tc " in text:
        assert "pii.tr_identity.title" not in found


def test_strong_identity_kinds_need_no_label() -> None:
    cpf = complete_identity("br_cpf", "390533447")
    assert "pii.national_id.title" in _scan(f"cpf {cpf}")
    assert "pii.national_id.title" in _scan(f"{cpf[:3]}.{cpf[3:6]}.{cpf[6:9]}-{cpf[9:]}")


def test_fullwidth_and_arabic_digits_are_folded() -> None:
    fullwidth = "".join(chr(ord(ch) + 0xFEE0) if ch.isdigit() else ch for ch in f"tc {TCKN}")
    assert "pii.tr_identity.title" in _scan(fullwidth)
    arabic = "".join(chr(0x0660 + int(ch)) if ch.isdigit() else ch for ch in f"tc {TCKN}")
    assert "pii.tr_identity.title" in _scan(arabic)


def test_right_to_left_titles_with_an_email() -> None:
    arabic = "".join(map(chr, (0x0631, 0x0627, 0x0633, 0x0644, 0x0646, 0x064A)))
    assert "pii.email.title" in _scan(f"{arabic} person@mail.example-mail.org {arabic}")


def test_the_120_character_limit() -> None:
    padded = f"deploy {TOKEN} ".ljust(120, "x")
    assert len(padded) == 120
    assert "secret.github_token.title" in _scan(padded)
    with pytest.raises(title.InvalidTitleError):
        title.scan(Document(padded + "x"), TODAY)
    with pytest.raises(title.InvalidTitleError):
        title.scan(Document("two\nlines"), TODAY)


def test_bidi_controls_do_not_hide_a_token() -> None:
    hostile = f"{chr(0x202E)}readme{chr(0x202C)} {TOKEN}"
    assert "secret.github_token.title" in _scan(hostile)


def test_no_kind_changes_a_title_finding() -> None:
    for kind in (None, "text", "code", "mixed", "data", "log", "diff", "markdown", "art"):
        doc = Document(f"deploy {TOKEN}", kind)
        assert {f.detector for f in title.scan(doc, TODAY)} == {"secret.github_token.title"}


def test_title_detector_names_stay_valid() -> None:
    names = [rule.detector for rule in secret_rules.RULES]
    assert names
    assert max(len(name) for name in names) + len(title.SUFFIX) <= MAX_DETECTOR
    assert family_of("secret.github_token") == "secret"
    assert family_of("blocklist.normalized") is None
    assert family_of("pii.email.title") == TITLE


def test_the_title_pass_is_separate_from_the_content_families() -> None:
    assert TITLE not in FAMILIES
    assert PASSES[TITLE] is title.scan
    assert VERDICT_FAMILIES == ("secret", "link", "spam", "pii", "title")
