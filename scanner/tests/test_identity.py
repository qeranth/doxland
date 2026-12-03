import datetime

import pytest

from doxland_scanner.detectors import identity
from doxland_scanner.text import Document
from tests.helpers import TODAY, complete_identity, tc_identity

PUBLISHED = [
    ("tr_tckn", "10000000146"),
    ("br_cpf", "52998224725"),
    ("br_cpf", "11144477735"),
    ("cn_ric", "11010519491231002X"),
    ("pl_pesel", "44051401359"),
    ("ru_inn", "500100732259"),
    ("ru_snils", "11223344595"),
    ("es_dni", "12345678Z"),
    ("es_dni", "X1234567L"),
    ("it_cf", "RSSMRA85T10A562S"),
    ("mx_curp", "HEGG560427MVZRRL04"),
    ("ar_cuil", "20123456786"),
    ("cl_rut", "123456785"),
    ("nl_bsn", "111222333"),
    ("nl_bsn", "123456782"),
    ("gb_nino", "AB123456C"),
    ("ro_cnp", "1900312401239"),
    ("cz_rc", "9003120005"),
]


@pytest.mark.parametrize(("code", "value"), PUBLISHED)
def test_published_values_validate(code: str, value: str) -> None:
    assert identity.BY_CODE[code].validate(value, TODAY)


@pytest.mark.parametrize(("code", "value"), PUBLISHED)
def test_a_changed_check_character_fails(code: str, value: str) -> None:
    kind = identity.BY_CODE[code]
    last = value[-1]
    replacement = "0" if last != "0" else "1"
    if code == "gb_nino":
        replacement = "E"
    if code in {"es_dni", "it_cf"}:
        replacement = "A" if last != "A" else "B"
    assert not kind.validate(value[:-1] + replacement, TODAY)


def test_checksum_primitives() -> None:
    assert identity.luhn("4532015112830366")
    assert not identity.luhn("4532015112830367")
    assert not identity.luhn("45320151128303a6")
    assert not identity.luhn("")
    assert identity.verhoeff("2363")
    assert not identity.verhoeff("2364")
    assert not identity.verhoeff("23x3")


@pytest.mark.parametrize(
    ("code", "value"),
    [
        ("tr_tckn", "01234567890"),
        ("tr_tckn", "11111111111"),
        ("tr_tckn", "1000000014"),
        ("tr_tckn", "1000000014a"),
        ("tr_tckn", "١" * 11),
        ("br_cpf", "00000000000"),
        ("pl_pesel", "44051401359"[:6] + "99999"),
        ("cn_ric", "99010519491231002X"),
        ("cn_ric", "11010521491231002X"),
        ("cn_ric", "11010519491331002X"),
        ("ru_snils", "00100199800"),
        ("ae_eid", "78519686570305"),
        ("ae_eid", "784189965703050"),
        ("in_aadhaar", "123456789012"),
        ("in_aadhaar", "222222222222"),
        ("sa_nid", "3000000000"),
        ("es_dni", "00000000T"),
        ("es_dni", "1234567Z"),
        ("gb_nino", "QQ123456C"),
        ("gb_nino", "GB123456A"),
        ("gb_nino", "AB123456E"),
        ("fr_nir", "355081416802538"),
        ("cz_rc", "9013320005"),
        ("mx_curp", "HEGG560427MXXRRL04"),
        ("cl_rut", "12345K"),
        ("vn_cccd", "999190123456"),
    ],
)
def test_structurally_invalid_values(code: str, value: str) -> None:
    assert not identity.BY_CODE[code].validate(value, TODAY)


CN_WEIGHTS = (7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2)


def _cn_check(base: str) -> str:
    total = sum(int(ch) * weight for ch, weight in zip(base, CN_WEIGHTS, strict=True))
    return base + "10X98765432"[total % 11]


def test_birth_dates_must_be_plausible() -> None:
    assert identity.valid_cn_ric(_cn_check("11010519900312123"), TODAY)
    assert not identity.valid_cn_ric(_cn_check("11010520301231002"), TODAY)
    assert not identity.valid_cn_ric(_cn_check("11010518800312123"), TODAY)
    assert not identity.valid_cz_rc("3003120005", datetime.date(2026, 10, 31))
    young = complete_identity("kr_rrn", "200101300000")
    assert identity.valid_kr_rrn(young, TODAY)
    assert not identity.valid_kr_rrn(young, datetime.date(2019, 1, 1))


@pytest.mark.parametrize(
    ("code", "partial"),
    [
        ("br_cpf", "123456780"),
        ("pl_pesel", "9003120123"),
        ("ru_snils", "123456789"),
        ("be_nn", "900312123"),
        ("de_steuerid", "8609574271"),
        ("ar_cuil", "2734567890"),
        ("in_aadhaar", "23412341234"),
        ("jp_mynumber", "12345678901"),
        ("ru_inn", "7707083893"),
        ("ro_cnp", "290031240123"),
        ("th_nid", "110170020345"),
        ("kr_rrn", "900312158204"),
        ("ae_eid", "78419901234567"),
        ("fr_nir", "1900375123456"),
        ("cn_ric", "44030619900312123"),
        ("cz_rc", "905312012"),
        ("nl_bsn", "23456789"),
        ("ir_melli", "001234567"),
        ("sa_nid", "101234567"),
        ("ua_rnokpp", "324567890"),
        ("es_dni", "87654321"),
        ("it_cf", "BNCLRA80A41F205"),
        ("mx_curp", "GOMA900312HDFRRN0"),
        ("cl_rut", "9876543"),
    ],
)
def test_generated_values_round_trip(code: str, partial: str) -> None:
    value = complete_identity(code, partial)
    kind = identity.BY_CODE[code]
    assert kind.validate(value, TODAY)
    assert identity.identify(value, TODAY) is not None


def test_structure_only_kinds() -> None:
    assert identity.valid_pk_cnic("3520212345671")
    assert not identity.valid_pk_cnic("9520212345671")
    assert identity.valid_my_nric("900312145678", TODAY)
    assert not identity.valid_my_nric("900312005678", TODAY)
    assert identity.valid_id_nik("3171074503900001", TODAY)
    assert not identity.valid_id_nik("3171074513900001", TODAY)
    assert not identity.valid_id_nik("9971074503900001", TODAY)
    assert identity.valid_eg_nid("29003120101234", TODAY)
    assert not identity.valid_eg_nid("29003129901234", TODAY)
    assert identity.valid_vn_cccd("001090123456", TODAY)
    assert identity.valid_tz_nida("19900312123451234512", TODAY)


def _kinds(text: str) -> list[tuple[str, str, bool]]:
    return [
        (candidate.kind.code, candidate.value, candidate.formatted)
        for candidate in identity.candidates(Document(text))
    ]


def test_candidates_from_runs_formats_and_letters() -> None:
    found = _kinds(
        "cpf 529.982.247-25 run 52998224725 cn 11010519491231002x\n"
        "dni 12345678-Z rc 900312/0005 card 4532 0151 1283 0366\n"
    )
    assert ("br_cpf", "52998224725", True) in found
    assert ("br_cpf", "52998224725", False) in found
    assert ("cn_ric", "11010519491231002X", False) in found
    assert ("es_dni", "12345678Z", False) in found
    assert ("cz_rc", "9003120005", True) in found
    assert not any(code in {"in_aadhaar", "jp_mynumber"} for code, _, _ in found)


def test_formatted_candidates_need_clean_boundaries() -> None:
    assert _kinds("v1.529.982.247-25") == []
    assert _kinds("10.529.982.247-25.3") == []
    assert ("in_aadhaar", "234123412346", True) not in _kinds("1 2341 2341 2346 9")


def _context(*labelled: int, windows: dict[int, str] | None = None) -> identity.Context:
    context = identity.Context()
    for line in labelled:
        context.label(line, "")
    for line, window in (windows or {}).items():
        context.label(line, window)
    return context


def _assess(text: str, context: identity.Context | None = None) -> identity.Assessment:
    return identity.assess(identity.candidates(Document(text)), context or _context(), TODAY)


def test_strong_kinds_need_a_dominant_checksum() -> None:
    valid = [tc_identity(f"{123456780 + i * 7919:09d}") for i in range(6)]
    assert len(_assess("\n".join(valid)).accepted("tr_tckn")) == 6
    noise = [f"{10000000000 + i * 7_654_321:011d}" for i in range(400)]
    mixed = _assess("\n".join(noise))
    assert mixed.accepted("tr_tckn") == {}
    assert mixed.tallies["tr_tckn"].valid > 0


def test_labels_vouch_for_values_inside_noise() -> None:
    valid = [tc_identity(f"{223456780 + i * 7919:09d}") for i in range(5)]
    noise = [f"{10000000000 + i * 7_654_321:011d}" for i in range(400)]
    text = "\n".join([f"TC: {value}" for value in valid] + noise)
    assert set(_assess(text, _context(1, 2, 3, 4, 5)).accepted("tr_tckn")) == set(valid)


def test_weak_kinds_need_ninety_percent() -> None:
    values = [complete_identity("in_aadhaar", f"2{index:010d}") for index in range(10)]
    assert len(_assess("\n".join(values)).accepted("in_aadhaar")) == 10
    assert _assess("\n".join(values[:4])).accepted("in_aadhaar") == {}
    noisy = values[:6] + [f"2{index:011d}" for index in range(1, 8)]
    assert _assess("\n".join(noisy)).accepted("in_aadhaar") == {}


def test_label_kinds_need_a_label_close_to_the_value_or_a_format() -> None:
    values = ["4210148291635", "4210148291636", "3520158204712", "6110193746258", "1730184620394"]
    text = "\n".join(values) + "\n"
    assert _assess(text).accepted("pk_cnic") == {}
    assert _assess(text, _context(1, 2)).accepted("pk_cnic") == {}
    near = _assess(text, _context(windows={1: f": {values[0]}", 2: f" {values[1]}"}))
    assert set(near.accepted("pk_cnic")) == set(values[:2])
    formatted = _assess("42101-4829163-5\n")
    assert formatted.accepted("pk_cnic") == {"4210148291635": 1}


def test_documentation_examples_are_never_accepted() -> None:
    text = "TC 10000000146\nCPF 529.982.247-25\n11010519491231002X\nRSSMRA85T10A562S\n"
    assessed = _assess(text, _context(1, 2, 3, 4))
    assert all(not tally.accepted for tally in assessed.tallies.values())
    assert assessed.tallies
    assert identity.identify("529.982.247-25", TODAY) is None


def _kr_post_2020(head: str) -> str:
    valid = complete_identity("kr_rrn", head)
    return head + str((int(valid[-1]) + 3) % 10)


KR_RANDOM = [_kr_post_2020(head) for head in ("210315482916", "220704391827", "230119573904")]


def test_korean_numbers_after_october_2020() -> None:
    for value in KR_RANDOM:
        assert not identity.valid_kr_rrn(value, TODAY)
        assert identity.valid_kr_rrn_structure(value, TODAY)
    bare = _assess("\n".join(KR_RANDOM))
    assert bare.accepted("kr_rrn") == {}
    punctuated = _assess("\n".join(f"{v[:6]}-{v[6:]}" for v in KR_RANDOM))
    assert set(punctuated.accepted("kr_rrn")) == set(KR_RANDOM)
    lines = {index: f": {value}" for index, value in enumerate(KR_RANDOM, start=1)}
    labelled = _assess("\n".join(KR_RANDOM), _context(windows=lines))
    assert set(labelled.accepted("kr_rrn")) == set(KR_RANDOM)
    line_only = _assess("\n".join(KR_RANDOM), _context(1, 2, 3))
    assert line_only.accepted("kr_rrn") == {}
    checksum = complete_identity("kr_rrn", "900312158204")
    assert _assess(checksum, _context(1)).accepted("kr_rrn") == {checksum: 1}


@pytest.mark.parametrize(
    "value",
    [
        "2103159829163",
        "2103150829163",
        "2113154829163",
        "2102304829163",
        "3003154829163",
        "9001011234567",
        "9001012345678",
        "8001011111111",
        "9001011212121",
    ],
)
def test_korean_structure_refusals(value: str) -> None:
    assert not identity.valid_kr_rrn_structure(value, TODAY)
    assert _assess(f"{value[:6]}-{value[6:]}").accepted("kr_rrn") == {}


def test_pakistani_cnic() -> None:
    assert identity.valid_pk_cnic("4210148291635")
    for bad in (
        "8210148291635",
        "0210148291635",
        "4000048291635",
        "4210100000005",
        "4444444444444",
    ):
        assert not identity.valid_pk_cnic(bad)
    accepted = _assess("42101-4829163-5\n61101-9374625-8\n").accepted("pk_cnic")
    assert set(accepted) == {"4210148291635", "6110193746258"}
    mixed = "42101-48291635\n610119374625-8\n"
    assert _assess(mixed).accepted("pk_cnic") == {}
    near = _assess(mixed, _context(windows={1: ": 42101-48291635", 2: " 610119374625-8"}))
    assert set(near.accepted("pk_cnic")) == {"4210148291635", "6101193746258"}
    examples = "35202-1234567-1\n12345-1234567-1\n42101-2222222-2\n"
    assert _assess(examples, _context(1, 2, 3)).accepted("pk_cnic") == {}


NIK = "3171074503900001"


def test_indonesian_nik() -> None:
    assert identity.valid_id_nik(NIK, TODAY)
    assert identity.valid_id_nik("3275011203880004", TODAY)
    for bad in (
        "2071074503900001",
        "3100074503900001",
        "3171004503900001",
        "3171073203900001",
        "3171077203900001",
        "3171074513900001",
        "3171074503900000",
        "9771074503900001",
    ):
        assert not identity.valid_id_nik(bad, TODAY), bad
    assert _assess(NIK).accepted("id_nik") == {}
    dotted = _assess("31.71.07.450390.0001\n32 75 01 120388 0004\n").accepted("id_nik")
    assert set(dotted) == {NIK, "3275011203880004"}
    labelled = _assess(f"x {NIK}", _context(windows={1: f" {NIK}"}))
    assert labelled.accepted("id_nik") == {NIK: 1}
    assert (
        _assess("3201010101010001", _context(windows={1: "3201010101010001"})).accepted("id_nik")
        == {}
    )


def test_british_nino() -> None:
    assert identity.valid_gb_nino("JH418263D")
    for bad in ("DA418263D", "JO418263D", "GB418263A", "NK418263A", "JH418263E", "JH41826AD"):
        assert not identity.valid_gb_nino(bad), bad
    assert _assess("JH 41 82 63 D\n").accepted("gb_nino") == {"JH418263D": 1}
    assert _assess("JH418263D\n").accepted("gb_nino") == {}
    assert _assess("JH418263D\n", _context(windows={1: ": jh418263d"})).accepted("gb_nino") == {
        "JH418263D": 1
    }
    examples = "AB 12 34 56 C\nQQ 12 34 56 C\nAA 12 34 56 A\nJH 65 43 21 B\n"
    assert _assess(examples, _context(1, 2, 3, 4)).accepted("gb_nino") == {}


def test_tables_and_neighbouring_labels_vouch_through_pii() -> None:
    assert identity.identify("4210148291635", TODAY, vouched=True) is not None
    assert identity.identify(KR_RANDOM[0], TODAY) is None
    kind = identity.identify(KR_RANDOM[0], TODAY, vouched=True)
    assert kind is not None


def test_identify_handles_separators_and_limits() -> None:
    cpf = complete_identity("br_cpf", "123456780")
    formatted = f"{cpf[:3]}.{cpf[3:6]}.{cpf[6:9]}-{cpf[9:]}"
    kind = identity.identify(formatted, TODAY)
    assert kind is not None
    assert kind.code in {"br_cpf", "tr_tckn", "pl_pesel", "ru_snils", "be_nn", "de_steuerid"}
    assert identity.identify("1234567", TODAY) is None
    assert identity.identify("1" * 40, TODAY) is None


def test_kind_table_is_consistent() -> None:
    codes = [kind.code for kind in identity.KINDS]
    assert len(codes) == len(set(codes))
    for kind in identity.KINDS:
        assert kind.display
        if kind.lengths:
            assert kind.shape is not None
    for name, kinds in identity.FORMAT_KINDS.items():
        assert name.startswith("f_")
        assert kinds
