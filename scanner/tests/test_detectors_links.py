import json
import socket

import pytest

from doxland_scanner.detectors import links
from doxland_scanner.findings import Finding, Severity
from doxland_scanner.text import Document
from doxland_scanner.urls import extract, parse


def _scan(text: str) -> dict[str, Finding]:
    return {finding.detector: finding for finding in links.scan(Document(text))}


def _excerpts(finding: Finding) -> list[str]:
    return [str(item.to_json().get("excerpt", "")) for item in finding.evidence]


@pytest.mark.parametrize(
    "text",
    [
        '<a href="javascript:alert(document.cookie)">x</a>',
        "<a href='JavaScript:fetch(`//203.0.113.4/`+document.cookie)'>",
        '<a href="vbscript:msgbox(1)">',
        "data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==",
        "data:text/html,<script>alert(1)</script>",
    ],
)
def test_script_uris(text: str) -> None:
    finding = _scan(text)["link.script_uri"]
    assert finding.severity is Severity.HIGH
    assert "cookie" not in json.dumps(finding.to_json())


@pytest.mark.parametrize(
    "text",
    [
        '<a href="javascript:void(0)">x</a>',
        "<a href='javascript:;'>x</a>",
        'if (url.startsWith("javascript:")) { reject() }',
        '<a href="javascript:void 0">',
        "text/html is a MIME type",
    ],
)
def test_benign_script_mentions(text: str) -> None:
    assert "link.script_uri" not in _scan(text)


def test_credentials_in_url_are_masked() -> None:
    finding = _scan("see https://deploy:S3cr3tPassw0rd@files.corp.example.net/x")[
        "link.credentials_in_url"
    ]
    assert _excerpts(finding) == ["https://d***:****@files.corp.example.net"]
    assert "S3cr3t" not in json.dumps(finding.to_json())


def test_misleading_userinfo_is_flagged() -> None:
    finding = _scan("https://www.paypal.com@203.0.113.20/login")["link.credentials_in_url"]
    assert "www.paypal.com@203.0.113.20" in _excerpts(finding)[0]
    assert "link.credentials_in_url" not in _scan("ftp://john.doe@files.example.net/")


def test_punycode_and_lookalike_hosts() -> None:
    found = _scan(
        "https://xn--pypal-4ve.com/signin and https://g00gle.com/ and https://paypa1.com/"
    )
    assert found["link.punycode_host"].evidence[0].to_json()["excerpt"] == (
        "https://xn--pypal-4ve.com"
    )
    excerpts = _excerpts(found["link.lookalike_host"])
    assert "https://xn--pypal-4ve.com resembles paypal.com" in excerpts
    assert "https://g00gle.com resembles google.com" in excerpts
    assert "https://paypa1.com resembles paypal.com" in excerpts


def test_unicode_homoglyph_hosts() -> None:
    found = _scan("http://\u0430pple.com/ and https://\u0440\u0430ypal.com/x")
    excerpts = _excerpts(found["link.lookalike_host"])
    assert any("resembles apple.com" in item for item in excerpts)
    assert any("resembles paypal.com" in item for item in excerpts)
    assert all(item.isascii() for item in excerpts)


def test_brand_as_subdomain() -> None:
    found = _scan("https://paypal.com.account-verify.example-login.net/")
    assert "carries paypal.com as a subdomain" in _excerpts(found["link.lookalike_host"])[0]


@pytest.mark.parametrize(
    "text",
    [
        "https://www.paypal.com/signin",
        "https://accounts.google.com/",
        "https://google.de/",
        "https://b\u00fccher.de/",
        "https://github.com/doxland/doxland/releases",
        "https://example.org/apple",
        "https://garantibbva.com.tr/",
        "https://www.google.com.tr/search",
        "https://www.amazon.com.tr/",
    ],
)
def test_legitimate_hosts_are_not_lookalikes(text: str) -> None:
    found = _scan(text)
    assert "link.lookalike_host" not in found
    assert "link.punycode_host" not in found


@pytest.mark.parametrize(
    ("text", "severity"),
    [
        ("http://198.51.99.20/payload", Severity.LOW),
        ("https://[2606:4700:4700::1111]:8443/", Severity.LOW),
        ("http://134744072/", Severity.MEDIUM),
        ("http://0x08080808/", Severity.MEDIUM),
        ("http://8.8.2056/", Severity.MEDIUM),
        ("http://010.010.010.010/", Severity.MEDIUM),
    ],
)
def test_ip_literal_hosts(text: str, severity: Severity) -> None:
    assert _scan(text)["link.ip_literal"].severity is severity


@pytest.mark.parametrize(
    "text",
    [
        "http://127.0.0.1:8080/",
        "http://192.168.1.1/admin",
        "http://10.0.0.5/",
        "http://203.0.113.5/",
        "http://[::1]/",
        "http://3232235777/",
    ],
)
def test_private_and_documentation_ips_are_ignored(text: str) -> None:
    assert "link.ip_literal" not in _scan(text)


def test_shorteners_and_ip_loggers() -> None:
    found = _scan(
        "https://bit.ly/3xYz and https://grabify.link/ABC123 and https://www.iplogger.org/x"
    )
    assert found["link.shortener"].severity is Severity.LOW
    logger = found["link.ip_logger"]
    assert logger.severity is Severity.HIGH
    assert _excerpts(logger) == ["https://grabify.link", "https://www.iplogger.org"]
    assert "link.shortener" not in _scan("https://notbit.ly/x https://bit.ly.example.net/")


def test_risky_files() -> None:
    found = _scan("get https://files.example.net/setup/Invoice.pdf.exe now")
    assert found["link.risky_file"].severity is Severity.MEDIUM
    assert "serves a .exe file" in _excerpts(found["link.risky_file"])[0]
    assert _scan("https://files.example.net/a.zip")["link.risky_file"].severity is Severity.LOW
    assert "link.risky_file" not in _scan("https://files.example.net/readme.html")
    assert "link.risky_file" not in _scan("https://files.example.net/exe")


def test_url_parsing_edge_cases() -> None:
    doc = Document(
        "(see https://example.org/wiki/Foo_(bar)) and https://example.net/x.\n"
        "https://EXAMPLE.com:443/path?q=1#frag, "
        "http://ex%61mple.org/ "
        "https://example\u3002org/ "
        "http://[2001:db8::1]:8080/ http://bad:port/ http://[::zz]/ https://"
    )
    urls = extract(doc)
    hosts = [(url.host, url.port, url.line) for url in urls]
    assert ("example.org", None, 1) in hosts
    assert ("example.net", None, 1) in hosts
    assert ("example.com", 443, 2) in hosts
    assert hosts.count(("example.org", None, 2)) == 2
    assert ("2001:db8::1", 8080, 2) in hosts
    assert urls[0].path == "/wiki/Foo_(bar)"
    assert parse("http://a.example:99999/", 1) is None
    assert parse("http://%zz.example/", 1) is None


def test_scanner_never_touches_the_network(monkeypatch: pytest.MonkeyPatch) -> None:
    def refuse(*_: object, **__: object) -> None:
        raise AssertionError

    monkeypatch.setattr(socket, "getaddrinfo", refuse)
    monkeypatch.setattr(socket, "create_connection", refuse)
    monkeypatch.setattr(socket, "gethostbyname", refuse)
    monkeypatch.setattr(socket.socket, "connect", refuse)
    text = "\n".join(
        f"https://host{i}.example.net/a.exe http://198.51.99.{i}/ https://bit.ly/{i}"
        for i in range(50)
    )
    assert _scan(text)


def test_long_hosts_never_break_the_link_family() -> None:
    label = "a" * 63
    host = ".".join([label, label, label, "bit.ly"])
    found = _scan(
        f"https://{host}/x https://{label}.{label}.{label}.grabify.link/ http://{label}.xn--pypal-4ve.com/"
    )
    for detector in ("link.shortener", "link.ip_logger", "link.punycode_host"):
        assert detector in found
        assert all(len(excerpt) <= 120 for excerpt in _excerpts(found[detector]))


@pytest.mark.parametrize(
    ("host", "expected"),
    [
        ("www.nubank.com.br", "nubank.com.br"),
        ("login.tokopedia.co.id", "tokopedia.co.id"),
        ("a.b.gov.uk", "b.gov.uk"),
        ("shop.example.com.", "example.com"),
        ("portal.gov.sa", "portal.gov.sa"),
        ("x.co.th", "x.co.th"),
    ],
)
def test_registrable_domains_of_locale_regions(host: str, expected: str) -> None:
    assert links.registrable(host) == expected


def test_regional_brand_lookalikes() -> None:
    found = _scan(
        "https://nub\u0430nk.com.br/login https://tokopedla.com/ https://www.nubank.com.br/"
    )
    excerpts = _excerpts(found["link.lookalike_host"])
    assert any("resembles nubank.com.br" in item for item in excerpts)
    assert any("resembles tokopedia.com" in item for item in excerpts)
    assert not any("www.nubank.com.br" in item for item in excerpts)
    assert "link.lookalike_host" not in _scan("https://shopee.co.id/ https://lazada.co.th/")
