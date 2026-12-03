import base64
import json

import pytest

from doxland_scanner.detectors import secrets
from doxland_scanner.findings import Finding, Severity
from doxland_scanner.text import Document
from tests.helpers import joined

RANDOM_36 = "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z5A"
RANDOM_64 = "9f2c4b7a1e8d3f6c0b5a2e9d4c7f1a8b3e6d0c5f2a9b4e7d1c8f3a6b0e5d2c9f"


def _jwt(header: dict[str, str]) -> str:
    head = base64.urlsafe_b64encode(json.dumps(header).encode()).rstrip(b"=").decode()
    body = base64.urlsafe_b64encode(b'{"sub":"1234567890","iat":1516239022}').rstrip(b"=").decode()
    return f"{head}.{body}.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"


POSITIVE = {
    "secret.stripe_live_key": joined("sk", "_live_", "4eC39HqLyjWDarjtT1zdp7dc9x"),
    "secret.aws_access_key": joined("AKIA", "Q7RTZ2KD5M3XWP4N"),
    "secret.github_token": joined("gh", "p_", RANDOM_36),
    "secret.gitlab_token": joined("gl", "pat-", "x7Rk2mQ9vLp3Ws8Tz1Nb"),
    "secret.slack_token": joined("xo", "xb-", "1234567890-0987654321-Ab3dE5fG7hJ9kL1m"),
    "secret.openai_key": joined(
        "sk-", "proj-", "Ab3dE5fG7hJ9kL1mN3pQ", "T3Blbk", "FJ", "z9Y8x7W6v5U4t3S2r1Q0"
    ),
    "secret.anthropic_key": joined("sk-ant-", "api03-", RANDOM_36 * 2, "Zz9Yy8Xx7Ww6Vv5Uu4"),
    "secret.npm_token": joined("np", "m_", RANDOM_36),
    "secret.pypi_token": joined("pypi-", "AgEIcHlwaS5vcmc", RANDOM_36, RANDOM_36),
    "secret.digitalocean_token": joined("do", "p_v1_", RANDOM_64),
    "secret.azure_storage_key": joined("AccountKey=", (RANDOM_36 * 3)[:86].replace("_", "+"), "=="),
    "secret.google_api_key": joined("AI", "za", "SyD3vL9kQ2mX7wR4tZ1pN8bF6hJ0cE5gU-a"),
    "secret.telegram_bot_token": joined("123456789", ":", "AAH3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z"),
    "secret.slack_webhook": joined(
        "https://hooks.slack.com/services/", "T024BE7LD/B01ABCDEF12/xY7Kq2Mz9Wv4Rt8Lp3Nb6Hc1"
    ),
    "secret.sendgrid_key": joined(
        "SG", ".", "aB3dE5fG7hJ9kL1mN3pQ5r", ".", "S7tU9vW1xY3z5A7bC9dE1fG3hJ5kL7mN9pQ1rS3tU5v"
    ),
    "secret.huggingface_token": joined("hf", "_", "aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3z"),
    "secret.jwt": _jwt({"alg": "HS256", "typ": "JWT"}),
}


def _scan(text: str) -> dict[str, Finding]:
    return {finding.detector: finding for finding in secrets.scan(Document(text))}


def _assert_redacted(finding: Finding, value: str) -> None:
    rendered = json.dumps(finding.to_json(), ensure_ascii=False)
    assert value not in rendered
    assert value[4:-4] not in rendered


@pytest.mark.parametrize(("detector", "value"), sorted(POSITIVE.items()))
def test_token_rules_detect_and_redact(detector: str, value: str) -> None:
    found = _scan(f"config line one\n  value: {value}\nend\n")
    assert detector in found, found.keys()
    finding = found[detector]
    assert finding.evidence[0].to_json()["line"] == 2
    _assert_redacted(finding, value)


@pytest.mark.parametrize(
    "text",
    [
        "AKIAIOSFODNN7EXAMPLE",
        "AKIAABCDEFGHIJKLMNOP",
        "XAKIAQ7RTZ2KD5M3XWP4N",
        "AKIAQ7RTZ2KD5M3XWP4NX",
        joined("gh", "p_", "short"),
        joined("gh", "p_", "a" * 36),
        joined("sk", "_test_", "4eC39HqLyjWDarjtT1zdp7dc9x"),
        "eyJhbGciOi.eyJzdWIiOi.notreallyajwt",
        "eyJub3RhbGci.eyJzdWIiOiIx.c2lnbmF0dXJl",
        joined("hf", "_", "abcdefghijklmnopqrstuvwxyzabcdefgh"),
        "the word token appears here",
    ],
)
def test_token_rules_ignore_lookalikes(text: str) -> None:
    assert _scan(text) == {}


def test_private_key_requires_a_body() -> None:
    body = "MIIEowIBAAKCAQEAu1SU1LfVLPHCozMxH2Mo4lgOEePzNm0tRgeLezV6ffAt0gun"
    pem = f"-----BEGIN RSA PRIVATE KEY-----\n{body}\n-----END RSA PRIVATE KEY-----\n"
    found = _scan("x\n" + pem)
    assert found["secret.private_key"].severity is Severity.CRITICAL
    assert found["secret.private_key"].evidence[0].to_json() == {
        "line": 2,
        "excerpt": "-----BEGIN RSA PRIVATE KEY-----",
    }
    _assert_redacted(found["secret.private_key"], body)
    assert _scan('if line == "-----BEGIN RSA PRIVATE KEY-----":\n    pass\n') == {}


@pytest.mark.parametrize(
    "text",
    [
        '{"private_key": "-----BEGIN PRIVATE KEY-----\\n'
        'MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQ"}',
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: GnuPG v2\n\n"
        "lQOYBF3k5x0BCAC4m2n8pQ7rS9tU1vW3xY5zA7bC9dE1fG3hJ5kL7mN9pQ1rS3\n",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----\n\n"
        "MIIFHDBOBgkqhkiG9w0BBQ0wQTApBgkqhkiG9w0BBQwwHAQIr2nA8vXhYbICAggA\n",
        "-----BEGIN OPENSSH PRIVATE KEY-----\n"
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\n",
    ],
)
def test_private_key_variants(text: str) -> None:
    assert "secret.private_key" in _scan(text)


def test_connection_strings() -> None:
    password = "Xk9mQ2vLp7wZ"
    found = _scan(f"DATABASE_URL=postgresql://app_user:{password}@db.internal.corp:5432/app\n")
    finding = found["secret.connection_string"]
    excerpt = str(finding.evidence[0].to_json()["excerpt"])
    assert excerpt.startswith("postgresql://a***:")
    assert excerpt.endswith("@db.internal.corp")
    _assert_redacted(finding, password)
    assert password not in json.dumps([f.to_json() for f in found.values()])


@pytest.mark.parametrize(
    "text",
    [
        "postgres://user:password@db.internal.corp/app",
        "postgres://app:Xk9mQ2vLp7wZ@localhost:5432/app",
        "mysql://root:Xk9mQ2vLp7wZ@127.0.0.1/app",
        "redis://app:${REDIS_PASSWORD}@cache.internal.corp:6379",
        "mongodb://app:<password>@cluster0.example.net/test",
        "amqp://guest:guest@rabbit.internal.corp",
        "postgres://app:Xk9mQ2vLp7wZ@db.example.com/app",
    ],
)
def test_connection_string_placeholders_are_ignored(text: str) -> None:
    assert "secret.connection_string" not in _scan(text)


@pytest.mark.parametrize(
    "text",
    [
        'API_SECRET = "f9A2kQ7xLm3Vp8Rt1Zw6Yc4Nb5Hd0Js"',
        "client_secret: 7d9f2a4c6e8b0d1f3a5c7e9b2d4f6a8c0e2b4d6f",
        "export DB_PASSWORD='q8#Lm2!vZx7@Rt4pWn'",
        '"apiKey": "Zx81Kq4mWb7Rt2Vn9Lp3Hs6Dg5Fj"',
        "$token = 'Kq4mWb7Rt2Vn9Lp3Hs6D!g5F';",
    ],
)
def test_high_entropy_assignments(text: str) -> None:
    found = _scan(text)
    assert "secret.assignment" in found
    assert found["secret.assignment"].severity is Severity.MEDIUM


@pytest.mark.parametrize(
    "text",
    [
        "password = hunter2hunter2hunter2",
        "password_file = /run/secrets/database_password",
        "token_url: https://auth.example.org/oauth/token",
        "secret = os.environ['SECRET_KEY_VALUE']",
        "api_key: your_api_key_goes_here_12345",
        "SECRET_KEY = 'changeme-changeme-changeme'",
        "public_key = 'Zx81Kq4mWb7Rt2Vn9Lp3Hs6Dg5Fj'",
        "token = ${GITHUB_TOKEN_FOR_CI_WORKFLOWS}",
        "csrf_token = 'Zx81Kq4mWb7Rt2Vn9Lp3Hs6Dg5Fj'",
        "max_tokens = 4096000000000000000",
        "username = Zx81Kq4mWb7Rt2Vn9Lp3Hs6Dg5Fj",
    ],
)
def test_assignments_with_low_value_are_ignored(text: str) -> None:
    assert "secret.assignment" not in _scan(text)


def test_specific_rule_wins_over_assignment() -> None:
    token = POSITIVE["secret.github_token"]
    found = _scan(f"GITHUB_TOKEN={token}\n")
    assert "secret.github_token" in found
    assert "secret.assignment" not in found


def test_many_occurrences_are_counted() -> None:
    lines = "\n".join(joined("AKIA", f"Q7RTZ2KD5M3X{index:04d}") for index in range(30))
    finding = _scan(lines)["secret.aws_access_key"]
    assert "30 occurrences" in finding.summary
    assert len(finding.evidence) == 20
    assert finding.evidence[-1].to_json()["count"] == 30


@pytest.mark.parametrize(
    "text",
    [
        "Пароль: Xk9#mQ2vLp7wZr4T",
        "密码：Kq4mWb7Rt2Vn9Lp3Hs6D",
        'Şifre = "q8#Lm2!vZx7@Rt4pWn"',
        "passwort=Zx81Kq4mWb7Rt2Vn9Lp3",
        "contraseña: Zx81-Kq4m_Wb7Rt2Vn9",
        "senha_db=Kq4mWb7Rt2Vn9Lp3Hs6D!",
        "パスワード: Zx81Kq4mWb7Rt2Vn9Lp3",
        "비밀번호=Zx81Kq4mWb7Rt2Vn9Lp3",
        "كلمة_المرور: Zx81Kq4mWb7Rt2Vn9Lp3",
    ],
)
def test_credential_names_in_many_languages(text: str) -> None:
    found = _scan(text)
    assert "secret.assignment" in found, text
    rendered = json.dumps(found["secret.assignment"].to_json(), ensure_ascii=False)
    assert text.rsplit(maxsplit=1)[-1].strip('"')[4:-4] not in rendered


@pytest.mark.parametrize(
    "text",
    [
        "kennwort: ihrpasswort12345678",
        "пароль: вашпароль12345678abc",
        "contraseña: tucontraseña1234567",
        "şifre: örnekşifre12345678ab",
        "密码：示例密码abcdefghijklmnop",
        "nome: Zx81Kq4mWb7Rt2Vn9Lp3",
    ],
)
def test_localized_placeholders_and_other_keys_are_ignored(text: str) -> None:
    assert "secret.assignment" not in _scan(text)


@pytest.mark.parametrize(
    ("detector", "value"),
    [
        ("secret.alibaba_access_key", joined("LTAI", "5tB2pQ9xWzK7mN4rS6vY")),
        ("secret.alibaba_access_key", joined("LTAI", "4Fg7Hk2Lm9Np")),
        ("secret.tencent_secret_id", joined("AKID", "z8krbsJ5yKBZQpn74WFkmLPx3gnPhESA")),
        ("secret.yandex_api_key", joined("AQVN", "1HHJReSrfo9jU3aopsXrJyfq_1234567abcd")),
    ],
)
def test_regional_cloud_keys(detector: str, value: str) -> None:
    found = _scan(f"key: {value}\n")
    assert detector in found
    _assert_redacted(found[detector], value)


@pytest.mark.parametrize(
    "text",
    [
        joined("LTAI", "aaaaaaaaaaaaaaaaaaaa"),
        joined("LTAI", "5tB2pQ9xWzK7mN4"),
        joined("AKID", "z8krbsJ5yKBZQpn74WFkmLPx3gnPhES"),
        joined("XAQVN", "1HHJReSrfo9jU3aopsXrJyfq_1234567abcd"),
    ],
)
def test_regional_cloud_key_lookalikes(text: str) -> None:
    found = _scan(text)
    assert not {
        "secret.alibaba_access_key",
        "secret.tencent_secret_id",
        "secret.yandex_api_key",
    } & set(found)
