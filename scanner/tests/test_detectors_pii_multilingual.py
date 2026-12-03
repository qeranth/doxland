import json

import pytest

from doxland_scanner.detectors import pii
from doxland_scanner.findings import Finding, Severity
from doxland_scanner.text import Document
from tests.helpers import TODAY, complete_identity, tc_identity


def _scan(text: str) -> dict[str, Finding]:
    return {finding.detector: finding for finding in pii.scan(Document(text), TODAY)}


def _rendered(finding: Finding) -> str:
    return json.dumps(finding.to_json(), ensure_ascii=False)


def _categories(finding: Finding) -> set[str]:
    excerpts = [item.to_json().get("excerpt") for item in finding.evidence]
    return {part for excerpt in excerpts if excerpt for part in str(excerpt).split(", ")}


def _profile(text: str) -> Finding:
    return _scan(text)["pii.profile"]


def _marked(text: str) -> dict[int, set[str]]:
    found = pii.Collected(TODAY)
    doc = Document(text)
    pii._collect_labels(doc.lexical, found)
    pii._collect_addresses(doc, doc.lexical, found)
    pii._collect_locations(doc.lexical, found)
    return found.profile.categories


CPF = complete_identity("br_cpf", "123456780")
PESEL = complete_identity("pl_pesel", "9003120123")
CN_ID = complete_identity("cn_ric", "44030619900312123")
INN = complete_identity("ru_inn", "7707083893")
MELLI = complete_identity("ir_melli", "001234567")
NIK = "3171074503900001"
RRN = complete_identity("kr_rrn", "900312158204")

RECORDS = {
    "ru": (
        "ФИО: Иванов Иван Иванович\nДата рождения: 12 марта 1990\n"
        "Адрес: г. Москва, ул. Ленина, д. 5, кв. 12\nТелефон: +7 912 345-67-89\n"
        f"ИНН: {INN}\nИмя матери: Мария\n",
        {"name", "birth_date", "address", "phone", "national_id", "parent_name"},
    ),
    "ar": (
        "الاسم: محمد أحمد\nتاريخ الميلاد: ١٢/٠٣/١٩٩٠\nالعنوان: شارع الملك فهد، حي العليا\n"
        "رقم الجوال: +966 50 123 4567\nاسم الأم: فاطمة\n",
        {"name", "birth_date", "address", "phone", "parent_name"},
    ),
    "zh": (
        f"姓名：张三\n身份证号：{CN_ID}\n出生日期：1990年3月12日\n"
        "地址：北京市朝阳区建国路88号\n手机：138 1234 5678\n",
        {"name", "national_id", "birth_date", "address", "phone"},
    ),
    "ja": (
        "氏名：山田太郎\n生年月日：平成2年3月12日\n住所：東京都千代田区千代田1-1\n電話：090-1234-5678\n",
        {"name", "birth_date", "address", "phone"},
    ),
    "ko": (
        f"이름: 홍길동\n주민등록번호: {RRN[:6]}-{RRN[6:]}\n생년월일: 1990년 3월 12일\n"
        "주소: 서울특별시 중구 세종대로 110\n휴대폰: 010-1234-5678\n",
        {"name", "national_id", "birth_date", "address", "phone"},
    ),
    "pt": (
        f"Nome completo: João da Silva\nCPF: {CPF[:3]}.{CPF[3:6]}.{CPF[6:9]}-{CPF[9:]}\n"
        "Data de nascimento: 12/03/1990\nNome da mãe: Maria da Silva\n"
        "Endereço: Rua Augusta, 123, Consolação\nCelular: (11) 91234-5678\n",
        {"name", "national_id", "birth_date", "parent_name", "address", "phone"},
    ),
    "fa": (
        "نام و نام خانوادگی: علی رضایی\nکد ملی: "
        + MELLI.translate(str.maketrans("0123456789", "۰۱۲۳۴۵۶۷۸۹"))
        + "\nتاریخ تولد: ۱۳۶۹/۰۵/۱۲\nنشانی: تهران، خیابان آزادی، کوچه ۵، پلاک ۱۲\nنام پدر: حسن\n",
        {"name", "national_id", "birth_date", "address", "parent_name"},
    ),
    "hi": (
        "नाम: राहुल शर्मा\nजन्म तिथि: 12/03/1990\nपता: मकान नं 12, गली 5, सेक्टर 15\n"
        "मोबाइल: 98765 43210\nपिता का नाम: सुरेश शर्मा\n",
        {"name", "birth_date", "address", "phone", "parent_name"},
    ),
    "id": (
        f"Nama: Budi Santoso\nNIK: {NIK}\nTTL: Jakarta, 12 Maret 1990\n"
        "Alamat: Jl. Sudirman No. 5 RT 005/RW 003 Kel. Menteng\nNo HP: 0812-3456-7890\n"
        "Nama ibu kandung: Siti\n",
        {"name", "national_id", "birth_date", "address", "phone", "parent_name"},
    ),
    "pl": (
        f"Imię i nazwisko: Jan Kowalski\nPESEL: {PESEL}\nData urodzenia: 12.03.1990\n"
        "Adres: ul. Marszałkowska 10 m. 5, 00-950 Warszawa\nTelefon: +48 512 345 678\n",
        {"name", "national_id", "birth_date", "address", "phone"},
    ),
    "vi": (
        "Họ và tên: Nguyễn Văn An\nNgày sinh: 12/03/1990\n"
        "Địa chỉ: số nhà 12, đường Lê Lợi, phường Bến Nghé, quận 1\nSố điện thoại: 091 234 5678\n",
        {"name", "birth_date", "address", "phone"},
    ),
    "th": (
        "ชื่อ-นามสกุล: สมชาย ใจดี\nวันเกิด: 12 มีนาคม 2533\nที่อยู่: 99 ถนนสุขุมวิท แขวงคลองเตย\n"
        "โทร: 081-234-5678\n",
        {"name", "birth_date", "address", "phone"},
    ),
}


@pytest.mark.parametrize("language", sorted(RECORDS))
def test_records_in_many_languages(language: str) -> None:
    text, expected = RECORDS[language]
    finding = _profile(text)
    assert expected <= _categories(finding), _categories(finding)
    assert finding.severity is Severity.HIGH or len(expected) == 4
    rendered = _rendered(finding)
    for line in text.splitlines():
        value = line.split(":", 1)[-1].split("：", 1)[-1].strip()
        assert value not in rendered


def test_national_id_dump_across_countries() -> None:
    cpfs = [complete_identity("br_cpf", f"{200000000 + i * 7919:09d}") for i in range(3)]
    pesels = [
        complete_identity("pl_pesel", f"9{i % 9 + 1}0{i % 9 + 1}1201{i:02d}") for i in range(3)
    ]
    text = "\n".join(f"{c[:3]}.{c[3:6]}.{c[6:9]}-{c[9:]}" for c in cpfs) + "\n" + "\n".join(pesels)
    finding = _scan(text)["pii.national_id"]
    assert finding.severity is Severity.HIGH
    counts = {
        item.to_json().get("sample"): item.to_json().get("count") for item in finding.evidence
    }
    assert counts["BR CPF"] == 3
    rendered = _rendered(finding)
    for value in cpfs + pesels:
        assert value not in rendered
        assert value[:-4] not in rendered
    assert "pii.tr_identity" not in _scan(text)


def test_weak_identity_numbers_need_a_clean_dump() -> None:
    aadhaar = [complete_identity("in_aadhaar", f"2{i:010d}") for i in range(10)]
    assert _scan("\n".join(aadhaar))["pii.national_id"].evidence[0].to_json()["count"] == 10
    noisy = aadhaar[:5] + [f"2{i:011d}" for i in range(1, 30)]
    assert "pii.national_id" not in _scan("\n".join(noisy))
    labelled = "\n".join(f"Aadhaar: {value}" for value in aadhaar[:5])
    assert "pii.national_id" in _scan(labelled + "\n" + "\n".join(noisy[5:]))


def test_four_national_ids_are_not_a_dump() -> None:
    cpfs = [complete_identity("br_cpf", f"{300000000 + i * 7919:09d}") for i in range(4)]
    assert "pii.national_id" not in _scan("\n".join(cpfs))


def test_turkish_ids_stay_on_their_own_detector() -> None:
    numbers = [tc_identity(f"{123456780 + i * 7919:09d}") for i in range(6)]
    found = _scan("\n".join(numbers))
    assert "pii.tr_identity" in found
    national = found.get("pii.national_id")
    assert national is None or "TR TC kimlik" not in _rendered(national)


def test_multilingual_phone_dump() -> None:
    numbers = [
        "+90 532 123 45 67",
        "+7 912 345-67-89",
        "+86 138 1234 5678",
        "+91 98765 43210",
        "+55 11 91234-5678",
        "+62 812-3456-7890",
        "+966 50 123 4567",
        "+81 90-1234-5678",
        "+82 10-1234-5678",
        "+234 803 123 4567",
        "0532 765 43 21",
        "138 8765 4321",
        "090-8765-4321",
        "010-8765-4321",
        "(21) 98765-4321",
        "8 (916) 765-43-21",
        "0812-7654-3210",
        "06 98 76 54 32",
        "https://wa.me/905339876543",
        "+48 512 987 654",
    ]
    finding = _scan("\n".join(numbers))["pii.phone_dump"]
    assert finding.evidence[0].to_json()["count"] == 20
    rendered = _rendered(finding)
    assert "532 123" not in rendered
    assert "912 345" not in rendered
    duplicates = [*numbers[:19], "0532 123 45 67"]
    assert "pii.phone_dump" not in _scan("\n".join(duplicates))


def test_fictional_numbers_never_count() -> None:
    fictional = [f"+1 212 555 01{i:02d}" for i in range(30)]
    fictional += [f"+44 7700 900{i:03d}" for i in range(30)]
    assert "pii.phone_dump" not in _scan("\n".join(fictional))


def test_international_email_domains() -> None:
    emails = [f"user{i}@почта{i}.рф" for i in range(20)]
    finding = _scan(" ".join(emails))["pii.email_dump"]
    assert "u***@почта0.рф" in _rendered(finding)
    glued = "联系邮箱abc@qq.com 联系"
    found = pii.Collected(TODAY)
    pii._collect_emails(Document(glued), found)
    assert list(found.emails) == ["abc@qq.com"]
    for bad in ("a@b_c.com", "a@host.local", "a@intranet.internal", "a@-bad.com"):
        found = pii.Collected(TODAY)
        pii._collect_emails(Document(bad), found)
        assert found.emails == {}, bad


@pytest.mark.parametrize(
    ("header", "row"),
    [
        (
            "ad,soyad,tc,dogum_tarihi,anne_adi,adres,gsm",
            "Ahmet,Yılmaz,{tc},12.03.1990,Ayşe,Gül Sk. No 5,0532 123 45 {n:02d}",
        ),
        (
            "nome;cpf;data de nascimento;endereço;telefone",
            "João;{cpf};12/03/1990;Rua Augusta 123;(11) 91234-56{n:02d}",
        ),
        (
            "Full Name\tDOB\tSSN\tAddress\tEmail",
            "Jane Roe\t1985-04-12\t123-45-67{n:02d}\t12 Oak Street\tjane{n}@mail.example-mail.org",
        ),
        (
            "ФИО|дата рождения|паспорт|адрес|телефон",
            "Иванов Иван|12.03.1990|{inn}|ул. Ленина 5|+7 912 345-67-{n:02d}",
        ),
    ],
)
def test_tables_with_headers(header: str, row: str) -> None:
    rows = []
    for index in range(4):
        tc = tc_identity(f"{123456780 + index * 7919:09d}")
        cpf = complete_identity("br_cpf", f"{400000000 + index * 7919:09d}")
        inn = complete_identity("ru_inn", f"77070838{index:02d}")
        rows.append(row.format(tc=tc, cpf=cpf, inn=inn, n=10 + index))
    finding = _profile("\n".join([header, *rows]))
    assert finding.evidence[0].to_json()["count"] == 4
    assert finding.severity is Severity.HIGH
    rendered = _rendered(finding)
    assert "Ahmet" not in rendered
    assert "Augusta" not in rendered


def test_table_rows_stop_at_a_different_shape() -> None:
    header = "name,dob,phone,address"
    rows = [f"Jane,1985-04-12,+44 20 7123 45{i:02d},12 Oak Street" for i in range(3)]
    text = "\n".join([header, *rows, "this line, is prose", "Jane,1985-04-12,+44 20 7123 4599,1 X"])
    found = pii.Collected(TODAY)
    pii._collect_tables(Document(text).lexical, found)
    assert set(found.profile.categories) == {2, 3, 4}
    assert all(
        {"name", "birth_date", "phone"} <= cats for cats in found.profile.categories.values()
    )


def test_headers_need_three_known_columns() -> None:
    found = pii.Collected(TODAY)
    pii._collect_tables(Document("id,name,status\n1,Build,done\n2,Test,done\n").lexical, found)
    assert found.profile.categories == {}
    assert pii.table_header("a" * 2000) is None
    assert pii.table_header('"unterminated,name,phone,address') is None


def test_json_style_records() -> None:
    record = (
        '{"full_name": "Jane Roe", "dob": "1985-04-12", "ssn": "123-45-6701", '
        '"address": "12 Oak Street", "phone": "+44 20 7123 4567"}'
    )
    finding = _profile(record)
    assert {"name", "birth_date", "ssn", "address", "phone"} <= _categories(finding)


def test_separator_lines_split_records() -> None:
    block = "Full name: Jane Roe\nDOB: 1985-04-12\nAddress: 12 Oak Street\nSSN: 123-45-67{n}\n"
    text = "-----\n".join(block.format(n=10 + i) for i in range(3))
    finding = _profile(text)
    assert finding.evidence[0].to_json()["count"] == 3


def test_combination_score_drives_severity() -> None:
    nid = complete_identity("br_cpf", "512345670")
    core = f"CPF: {nid}\nData de nascimento: 12/03/1990\nEndereço: Rua Augusta 123\n"
    assert _profile(core).severity is Severity.HIGH
    contact = (
        "Full name: Jane Roe\nPhone: +44 20 7123 4567\nEmail: jane@mail.example-mail.org\n"
        "Address: 12 Oak Street\n"
    )
    finding = _profile(contact)
    assert finding.severity is Severity.MEDIUM
    assert finding.evidence[1].to_json() == {"count": 5, "sample": "highest combination score"}
    assert pii.score({"national_id", "birth_date", "address"}) == pii.HIGH_SCORE


def test_coordinates_and_map_links() -> None:
    marked = _marked(
        "konum: 41.0082, 28.9784\n"
        "https://www.google.com/maps/@41.0082,28.9784,15z\n"
        "location: 0.0000, 0.0000\n"
        "location: 123.4567, 28.1\n"
        "Location: https://example.org/next\n"
    )
    assert marked.get(1) == {"location"}
    assert marked.get(2) == {"location"}
    assert 3 not in marked
    assert 4 not in marked
    assert 5 not in marked


def test_ip_labels_need_public_addresses() -> None:
    marked = _marked("IP: 8.8.4.4\nip adresi: 192.168.1.10\nIP address: 203.0.113.9\nip: 1.2.3\n")
    assert marked == {1: {"ip_address"}}


@pytest.mark.parametrize(
    "line",
    [
        "г. Москва, ул. Ленина, д. 5, кв. 12",
        "Jl. Sudirman No. 5, Kel. Menteng",
        "Hauptstraße 12, 10115 Berlin",
        "Calle Mayor 5, 3º",
        "Via Roma 10, 00184",
        "12 rue de la Paix",
        "Atatürk Mah. Gül Sk. No: 5",
        "北京市朝阳区建国路88号",
        "東京都千代田区千代田1丁目",
        "서울특별시 중구 세종대로 110",
        "래미안아파트 101동 1502호",
        "خیابان آزادی، کوچه ۵، پلاک ۱۲",
        "221 Baker Street",
        "Rua Augusta, 123",
        "99 ถนนสุขุมวิท แขวงคลองเตย",
        "số nhà 12, đường Lê Lợi, phường Bến Nghé",
    ],
)
def test_addresses_without_labels(line: str) -> None:
    assert _marked(line).get(1) == {"address"}, line


@pytest.mark.parametrize(
    "line",
    [
        "Wall Street journal",
        "I walked down the street",
        "sent via email",
        "the road ahead",
        "kata sandi wajib diisi",
        "Name: ____",
        "Adres: ",
        "address: --",
        "uygulama sokak lambası",
    ],
)
def test_ordinary_text_is_not_an_address(line: str) -> None:
    assert "address" not in _marked(line).get(1, set()), line


def test_empty_labels_are_not_personal_data() -> None:
    template = "Ad Soyad: ____\nDoğum Tarihi: __.__.____\nTC: ___________\nAnne Adı:\nTel: \n"
    assert _marked(template) == {}
    assert "pii.profile" not in _scan(template)


def test_unrelated_compounds_are_not_labels() -> None:
    marked = _marked(
        "Email address: someone\nWallet address: 0xabc\nServer address: core\n"
        "e-posta adresi: x\nMAC address: 00:11:22\n"
    )
    assert marked == {}


@pytest.mark.parametrize(
    "text",
    [
        "name: build\nversion: 1.2.3\naddress: 0.0.0.0\n",
        "Released 2021-05-04, born on time.\nContact: team@mail.example-mail.org\n",
        "id,name,price\n1,Widget,9.99\n2,Gadget,19.99\n",
        "Kurfürstendamm 21 is a famous street.\nWe met in 1990.\n",
        "ul. 5 and str. 7 are coordinates in the puzzle",
    ],
)
def test_ordinary_documents_are_not_profiles(text: str) -> None:
    assert "pii.profile" not in _scan(text)
