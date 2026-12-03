import pytest
import valkey.asyncio as avalkey

from doxland_scanner import RULESET
from doxland_scanner.store import DUPLICATE_WINDOW, InvalidKeyError, ScanStore
from tests.conftest import PrivateValkey
from tests.helpers import BLOB, EMPTY_TITLE, title_tag

DIGEST = "cd" * 32


@pytest.mark.asyncio
async def test_duplicates_are_counted_once_per_paste_and_capped(
    clean_valkey: PrivateValkey, monkeypatch: pytest.MonkeyPatch
) -> None:
    client = clean_valkey.client("scanner")
    store = ScanStore(client, RULESET)
    try:
        assert await store.duplicates(DIGEST, "Aaaaaaaaaaa1") == 1
        assert await store.duplicates(DIGEST, "Aaaaaaaaaaa1") == 1
        assert await store.duplicates(DIGEST, "Aaaaaaaaaaa2") == 2
        ttl = await client.ttl(f"doxland:scan:dup:{DIGEST}")
        assert DUPLICATE_WINDOW - 30 < ttl <= DUPLICATE_WINDOW
        monkeypatch.setattr("doxland_scanner.store.DUPLICATE_CAP", 3)
        assert await store.duplicates(DIGEST, "Aaaaaaaaaaa3") == 3
        assert await store.duplicates(DIGEST, "Aaaaaaaaaaa4") == 3
        with clean_valkey.sync("admin") as admin:
            assert admin.scard(f"doxland:scan:dup:{DIGEST}") == 3
    finally:
        await client.aclose()


@pytest.mark.asyncio
async def test_done_markers(clean_valkey: PrivateValkey) -> None:
    client = clean_valkey.client("scanner")
    store = ScanStore(client, RULESET)
    try:
        assert not await store.is_done("Aaaaaaaaaaa1", BLOB, EMPTY_TITLE)
        await store.mark_done("Aaaaaaaaaaa1", BLOB, EMPTY_TITLE)
        assert await store.is_done("Aaaaaaaaaaa1", BLOB, EMPTY_TITLE)
        assert not await store.is_done("Aaaaaaaaaaa1", BLOB, title_tag("renamed"))
        assert await store.ping()
    finally:
        await client.aclose()


@pytest.mark.parametrize(
    ("paste_id", "digest", "title"),
    [
        ("short", DIGEST, EMPTY_TITLE),
        ("Aaaaaaaaaaa1:x", DIGEST, EMPTY_TITLE),
        ("Aaaaaaaaaaa1", "CD" * 32, EMPTY_TITLE),
        ("Aaaaaaaaaaa1", "cd" * 31, EMPTY_TITLE),
        ("Aaaaaaaaaaa1", DIGEST + "*", EMPTY_TITLE),
        ("Aaaaaaaaaaa1", DIGEST, EMPTY_TITLE[:16]),
        ("Aaaaaaaaaaa1", DIGEST, EMPTY_TITLE.upper()),
        ("Aaaaaaaaaaa1", DIGEST, EMPTY_TITLE + ":x"),
    ],
)
def test_key_components_are_validated(paste_id: str, digest: str, title: str) -> None:
    store = ScanStore.__new__(ScanStore)
    store._ruleset = RULESET
    with pytest.raises(InvalidKeyError):
        store.done_key(paste_id, digest, title)


def test_done_key_names_blob_title_prefix_and_ruleset() -> None:
    store = ScanStore(avalkey.Valkey(), RULESET)
    renamed = title_tag("nginx notes")
    assert store.done_key("Aaaaaaaaaaa1", DIGEST, renamed) == (
        f"doxland:scan:done:Aaaaaaaaaaa1:{DIGEST}:{renamed[:16]}:{RULESET}"
    )
    assert store.done_key("Aaaaaaaaaaa1", DIGEST, renamed) != store.done_key(
        "Aaaaaaaaaaa1", DIGEST, EMPTY_TITLE
    )
    assert store.ruleset == RULESET == "2026.11.3"


def test_ruleset_is_validated() -> None:
    with pytest.raises(ValueError, match="x"):
        ScanStore(avalkey.Valkey(), "x")
