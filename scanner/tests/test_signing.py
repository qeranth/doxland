import dataclasses
import hashlib
import pickle
import re

import pytest

from doxland_scanner.config import Secret
from doxland_scanner.signing import (
    CanonicalQueryError,
    DuplicateQueryKeyError,
    SignedRequest,
    Signer,
    UnsafePathError,
    canonical_query,
    check_path,
    new_nonce,
    new_request_id,
    sign,
)
from tests.helpers import SCANNER_VECTOR, VECTORS

VECTOR_IDS = [vector["name"] for vector in VECTORS["requests"]]


def _request(vector: dict[str, str]) -> SignedRequest:
    return SignedRequest(
        method=vector["method"],
        path=vector["path"],
        canonical_query=canonical_query(vector["query"]),
        timestamp=vector["timestamp"],
        nonce=vector["nonce"],
        key_id=vector["key_id"],
        actor=vector["actor"],
        actor_name=vector["actor_name"],
        client_ip=vector["client_ip"],
        body_sha256=hashlib.sha256(vector["body"].encode()).hexdigest(),
    )


@pytest.mark.parametrize("vector", VECTORS["requests"], ids=VECTOR_IDS)
def test_vectors_canonical_and_signature(vector: dict[str, str]) -> None:
    request = _request(vector)
    assert canonical_query(vector["query"]) == vector["canonical_query"]
    assert request.body_sha256 == vector["body_sha256"]
    assert request.canonical() == vector["canonical"]
    assert sign(Secret(bytes.fromhex(vector["key_hex"])), request) == vector["signature"]


def test_signer_reproduces_scanner_vector() -> None:
    vector = SCANNER_VECTOR
    signer = Signer(
        vector["key_id"],
        Secret(bytes.fromhex(vector["key_hex"])),
        clock=lambda: float(vector["timestamp"]),
        nonce=lambda: vector["nonce"],
    )
    headers = signer.headers(
        vector["method"], vector["path"], vector["query"], vector["body"].encode()
    )
    assert headers == {
        "X-Doxland-Key-Id": "scanner-1",
        "X-Doxland-Timestamp": vector["timestamp"],
        "X-Doxland-Nonce": vector["nonce"],
        "X-Doxland-Actor": "service:scanner",
        "X-Doxland-Actor-Name": "-",
        "X-Doxland-Client-Ip": "-",
        "X-Doxland-Signature": vector["signature"],
    }


@pytest.mark.parametrize(
    "field",
    [
        "method",
        "path",
        "canonical_query",
        "timestamp",
        "nonce",
        "key_id",
        "actor",
        "actor_name",
        "client_ip",
        "body_sha256",
    ],
)
def test_every_signed_field_changes_the_signature(field: str) -> None:
    request = _request(SCANNER_VECTOR)
    key = Secret(bytes.fromhex(SCANNER_VECTOR["key_hex"]))
    tampered = dataclasses.replace(request, **{field: getattr(request, field) + "x"})
    assert sign(key, tampered) != SCANNER_VECTOR["signature"]


def test_wrong_key_changes_the_signature() -> None:
    request = _request(SCANNER_VECTOR)
    assert sign(Secret(bytes(32)), request) != SCANNER_VECTOR["signature"]


@pytest.mark.parametrize(
    ("raw", "expected"),
    [
        ("", ""),
        ("&&", ""),
        ("b=2&a=1", "a=1&b=2"),
        ("flag", "flag="),
        ("a=1+2", "a=1%2B2"),
        ("q=%c5%9f", "q=%C5%9F"),
        ("a=%7e", "a=~"),
        ("a=x=y", "a=x%3Dy"),
        ("k=%20&j=", "j=&k=%20"),
    ],
)
def test_canonical_query_rules(raw: str, expected: str) -> None:
    assert canonical_query(raw) == expected


@pytest.mark.parametrize("raw", ["a=%zz", "a=%4", "a=%", "a=%ff", "a=%c3", "a=\u00e9"])
def test_canonical_query_rejects_invalid_escapes(raw: str) -> None:
    with pytest.raises(CanonicalQueryError):
        canonical_query(raw)


def test_canonical_query_rejects_duplicate_keys() -> None:
    with pytest.raises(DuplicateQueryKeyError):
        canonical_query("a=1&a=2")
    with pytest.raises(DuplicateQueryKeyError):
        canonical_query("a=1&%61=2")


@pytest.mark.parametrize(
    "path",
    [
        "/internal/v1/a%2Fb",
        "/internal/v1/a%2fb",
        "/internal/v1/a%5Cb",
        "/internal/v1/a%00",
        "/internal/v1//a",
        "/internal/v1/./a",
        "/internal/v1/../a",
        "/internal/v1/a/..",
        "/internal/v1/a?b",
        "internal/v1",
        "/internal/v1/\u00e9",
    ],
)
def test_unsafe_paths_are_refused(path: str) -> None:
    with pytest.raises(UnsafePathError):
        check_path(path)


def test_safe_path_is_kept() -> None:
    assert check_path("/internal/v1/scanner/pastes/Ab3dE5gH9jK1") == (
        "/internal/v1/scanner/pastes/Ab3dE5gH9jK1"
    )


def test_nonces_and_request_ids_are_random_and_well_formed() -> None:
    nonces = {new_nonce() for _ in range(256)}
    assert len(nonces) == 256
    assert all(re.fullmatch(r"[A-Za-z0-9_-]{22}", nonce) for nonce in nonces)
    request_id = new_request_id()
    assert re.fullmatch(r"[A-Za-z0-9-]{8,64}", request_id)
    assert request_id != new_request_id()


def test_signer_uses_fresh_nonce_and_current_time() -> None:
    signer = Signer("scanner-1", Secret(bytes(32)), clock=lambda: 1793426603.9)
    first = signer.headers("GET", "/internal/v1/languages", "", b"")
    second = signer.headers("GET", "/internal/v1/languages", "", b"")
    assert first["X-Doxland-Timestamp"] == "1793426603"
    assert first["X-Doxland-Nonce"] != second["X-Doxland-Nonce"]
    assert first["X-Doxland-Signature"] != second["X-Doxland-Signature"]


def test_secret_never_appears_in_repr_or_pickle() -> None:
    key = Secret(b"\x01" * 32)
    signer = Signer("scanner-1", key)
    assert "01" not in repr(key)
    assert repr(key) == str(key) == "Secret(***)"
    assert "Secret" not in repr(signer)
    assert "scanner-1" in repr(signer)
    with pytest.raises(TypeError):
        pickle.dumps(key)
