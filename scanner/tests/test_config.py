import pytest

from doxland_scanner.config import (
    SECRET_VARIABLES,
    AdapterAddress,
    ConfigError,
    LogLevel,
    load,
    parse_valkey_url,
    scrub,
)

KEY = "0f" * 32
PASSWORD = "Zx81Kq4mWb7Rt2Vn9Lp3Hs6Dg5Fj0Ac1Ue8Yo4Ti"

VALID = {
    "DOXLAND_SCANNER_VALKEY_URL": f"redis://scanner:{PASSWORD}@127.0.0.1:21379/0",
    "DOXLAND_SCANNER_CORE_INTERNAL_URL": "http://127.0.0.1:21091",
    "DOXLAND_SCANNER_HEALTH_ADDR": "127.0.0.1:21095",
    "DOXLAND_SCANNER_LOG": "info",
    "INTERNAL_HMAC_KEY_ID": "scanner-1",
    "INTERNAL_HMAC_KEY": KEY,
}


def _with(**changes: str | None) -> dict[str, str]:
    env = dict(VALID)
    for name, value in changes.items():
        if value is None:
            env.pop(name, None)
        else:
            env[name] = value
    return env


def test_valid_configuration_loads() -> None:
    config = load(VALID)
    assert config.valkey.host == "127.0.0.1"
    assert config.valkey.port == 21379
    assert config.valkey.db == 0
    assert config.valkey.username == "scanner"
    assert config.valkey.password.reveal() == PASSWORD
    assert config.core.base_url == "http://127.0.0.1:21091"
    assert (config.health.host, config.health.port) == ("127.0.0.1", 21095)
    assert config.log_level is LogLevel.INFO
    assert config.key_id == "scanner-1"
    assert config.key.reveal() == bytes.fromhex(KEY)


def test_configuration_repr_redacts_secrets() -> None:
    text = repr(load(VALID))
    assert KEY not in text
    assert PASSWORD not in text
    assert bytes.fromhex(KEY).hex() not in text
    assert "Secret(***)" in text


@pytest.mark.parametrize("variable", sorted(VALID))
def test_missing_variable_is_named(variable: str) -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(**{variable: None}))
    assert caught.value.variable == variable
    assert str(caught.value) == variable


@pytest.mark.parametrize(
    ("variable", "value"),
    [
        ("INTERNAL_HMAC_KEY_ID", "web-1"),
        ("INTERNAL_HMAC_KEY_ID", "scanner-12345"),
        ("INTERNAL_HMAC_KEY_ID", " scanner-1"),
        ("INTERNAL_HMAC_KEY", KEY.upper()),
        ("INTERNAL_HMAC_KEY", KEY[:-2]),
        ("INTERNAL_HMAC_KEY", KEY + "00"),
        ("INTERNAL_HMAC_KEY", ""),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@10.0.0.5:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@localhost:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"rediss://scanner:{PASSWORD}@127.0.0.1:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", "redis://scanner@127.0.0.1:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://:{PASSWORD}@127.0.0.1:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@127.0.0.1:21379/16"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@127.0.0.1:21379/03"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@127.0.0.1:0/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@127.0.0.1:021379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@127.0.0.1:21379/0?ssl=0"),
        ("DOXLAND_SCANNER_VALKEY_URL", "redis://scanner:pa%zzss@127.0.0.1:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", "redis://scanner:%ff@127.0.0.1:21379/0"),
        ("DOXLAND_SCANNER_VALKEY_URL", f"redis://scanner:{PASSWORD}@[::ffff:7f00:1]:21379/0"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "https://127.0.0.1:21091"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://192.168.1.10:21091"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://localhost:21091"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://127.0.0.1:21091/internal"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://user:pw@127.0.0.1:21091"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://127.0.0.1"),
        ("DOXLAND_SCANNER_CORE_INTERNAL_URL", "http://127.000.000.001:21091"),
        ("DOXLAND_SCANNER_HEALTH_ADDR", "0.0.0.0:21095"),
        ("DOXLAND_SCANNER_HEALTH_ADDR", "203.0.113.1:21095"),
        ("DOXLAND_SCANNER_HEALTH_ADDR", "127.0.0.1"),
        ("DOXLAND_SCANNER_HEALTH_ADDR", "::1:21095"),
        ("DOXLAND_SCANNER_LOG", "verbose"),
        ("DOXLAND_SCANNER_LOG", "INFO"),
    ],
)
def test_malformed_values_are_refused(variable: str, value: str) -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(**{variable: value}))
    assert caught.value.variable == variable


def test_ipv6_loopback_is_accepted() -> None:
    config = load(
        _with(
            DOXLAND_SCANNER_CORE_INTERNAL_URL="http://[::1]:21091",
            DOXLAND_SCANNER_HEALTH_ADDR="[::1]:21095",
        )
    )
    assert config.core.base_url == "http://[::1]:21091"
    assert config.health.host == "::1"


def test_debug_logging_is_refused_in_production() -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(DOXLAND_SCANNER_LOG="debug", DOXLAND_ENV="production"))
    assert caught.value.variable == "DOXLAND_SCANNER_LOG"
    assert load(_with(DOXLAND_SCANNER_LOG="debug", DOXLAND_ENV="qa")).log_level is LogLevel.DEBUG
    with pytest.raises(ConfigError):
        load(_with(DOXLAND_ENV="staging"))


def test_percent_encoded_password_is_decoded() -> None:
    settings = parse_valkey_url("redis://scanner:p%40ss%7Eword@127.0.0.1:1/3", "X")
    assert settings.password.reveal() == "p@ss~word"
    assert settings.db == 3


def test_scrub_removes_secret_variables() -> None:
    env = dict(VALID)
    env["DOXLAND_SCANNER_TEST_VALKEY_URL"] = "redis://scanner:x@127.0.0.1:1/3"
    scrub(env)
    assert not set(SECRET_VARIABLES) & set(env)
    assert env["INTERNAL_HMAC_KEY_ID"] == "scanner-1"


def test_tracing_defaults_to_off() -> None:
    config = load(VALID)
    assert config.trace.sample_ratio == 0.0
    assert config.trace.otlp is None


@pytest.mark.parametrize(
    ("raw", "url"),
    [
        ("https://otel.example.net", "https://otel.example.net:443/v1/traces"),
        ("https://OTEL.example.net:4318/otlp/", "https://otel.example.net:4318/otlp/v1/traces"),
        ("http://127.0.0.1:4318", "http://127.0.0.1:4318/v1/traces"),
        ("http://[::1]:4318/a/b", "http://[::1]:4318/a/b/v1/traces"),
        ("https://192.0.2.10:4318", "https://192.0.2.10:4318/v1/traces"),
    ],
)
def test_otlp_endpoints(raw: str, url: str) -> None:
    config = load(_with(DOXLAND_OTLP_ENDPOINT=raw, DOXLAND_TRACE_SAMPLE_RATIO="0.25"))
    assert config.trace.otlp is not None
    assert config.trace.otlp.url == url
    assert config.trace.sample_ratio == 0.25


@pytest.mark.parametrize(
    "raw",
    [
        "http://10.0.0.1:4318",
        "http://otel.example.net:4318",
        "http://localhost:4318",
        "https://localhost",
        "https://user:pw@otel.example.net",
        "https://otel.example.net/v1?x=1",
        "https://otel.example.net/#frag",
        "https://otel.example.net/a/../b",
        "https://otel.example.net//a",
        "https://otel.example.net:0",
        "https://otel.example.net:99999",
        "https://-bad-.example.net",
        "https://123",
        "ftp://otel.example.net",
        "https://[127.0.0.1]",
        " https://otel.example.net",
    ],
)
def test_bad_otlp_endpoints_are_refused(raw: str) -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(DOXLAND_OTLP_ENDPOINT=raw))
    assert caught.value.variable == "DOXLAND_OTLP_ENDPOINT"


@pytest.mark.parametrize("raw", ["", "1.5", "-0.1", "0.1234567", ".5", "nan", "1e-3", "0,5"])
def test_bad_sample_ratios_are_refused(raw: str) -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(DOXLAND_TRACE_SAMPLE_RATIO=raw))
    assert caught.value.variable == "DOXLAND_TRACE_SAMPLE_RATIO"


def test_child_safety_adapter_addresses() -> None:
    assert load(VALID).child_safety is None
    qa = load(_with(DOXLAND_ENV="qa", DOXLAND_CHILD_SAFETY_ADAPTER="tcp:127.0.0.1:21122"))
    assert qa.child_safety == AdapterAddress(host="127.0.0.1", port=21122)
    assert not qa.production
    production = load(
        _with(
            DOXLAND_ENV="production",
            DOXLAND_CHILD_SAFETY_ADAPTER="unix:/run/doxland-childsafety/adapter.sock",
        )
    )
    assert production.child_safety == AdapterAddress(path="/run/doxland-childsafety/adapter.sock")
    assert production.production


@pytest.mark.parametrize(
    ("environment", "raw"),
    [
        ("production", None),
        ("production", ""),
        ("production", "tcp:127.0.0.1:21122"),
        ("qa", "tcp:10.0.0.1:21122"),
        ("qa", "tcp:localhost:21122"),
        ("qa", "http://127.0.0.1:21122"),
        ("qa", "unix:relative.sock"),
        ("qa", "unix:/run/../etc/adapter.sock"),
        ("qa", "unix:/run//adapter.sock"),
        ("qa", "unix:/run/adapter/"),
        ("qa", "unix:/run/adapter sock"),
        ("qa", "unix:/" + "a" * 101),
    ],
)
def test_child_safety_adapter_refusals(environment: str, raw: str | None) -> None:
    with pytest.raises(ConfigError) as caught:
        load(_with(DOXLAND_ENV=environment, DOXLAND_CHILD_SAFETY_ADAPTER=raw))
    assert caught.value.variable == "DOXLAND_CHILD_SAFETY_ADAPTER"
