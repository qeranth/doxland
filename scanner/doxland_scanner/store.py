import asyncio
import re

import valkey.asyncio as valkey

DONE_TTL = 7 * 24 * 3600
DUPLICATE_WINDOW = 24 * 3600
DUPLICATE_CAP = 1000
RULESET_PATTERN = re.compile(r"[0-9]{4}\.[0-9]{1,2}\.[0-9]{1,3}", re.ASCII)
PASTE_ID = re.compile(r"[0-9A-Za-z]{12}", re.ASCII)
CREW_ID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", re.ASCII)
MAX_CREW_VERSION = 2**31 - 1
STORE_DEADLINE = 3.0
DIGEST = re.compile(r"[0-9a-f]{64}", re.ASCII)
TITLE_PREFIX = 16
DUPLICATES_SCRIPT = """
local key = KEYS[1]
local member = ARGV[1]
local cap = tonumber(ARGV[2])
local window = tonumber(ARGV[3])
if redis.call('SISMEMBER', key, member) == 1 then
  return redis.call('SCARD', key)
end
local size = redis.call('SCARD', key)
if size >= cap then
  return size
end
redis.call('SADD', key, member)
redis.call('EXPIRE', key, window, 'NX')
return size + 1
"""


class InvalidKeyError(ValueError):
    pass


class StoreReplyError(ValueError):
    pass


def _checked(pattern: re.Pattern[str], value: str) -> str:
    if pattern.fullmatch(value) is None:
        raise InvalidKeyError(pattern.pattern)
    return value


class ScanStore:
    def __init__(self, client: valkey.Valkey, ruleset: str) -> None:
        if RULESET_PATTERN.fullmatch(ruleset) is None:
            raise ValueError(ruleset)
        self._client = client
        self._ruleset = ruleset
        self._duplicates = client.register_script(DUPLICATES_SCRIPT)

    @property
    def ruleset(self) -> str:
        return self._ruleset

    def done_key(self, paste_id: str, blob_hash: str, title_tag: str) -> str:
        paste = _checked(PASTE_ID, paste_id)
        blob = _checked(DIGEST, blob_hash)
        title = _checked(DIGEST, title_tag)[:TITLE_PREFIX]
        return f"doxland:scan:done:{paste}:{blob}:{title}:{self._ruleset}"

    def crew_done_key(self, crew_id: str, version: int) -> str:
        crew = _checked(CREW_ID, crew_id)
        if isinstance(version, bool) or not 1 <= version <= MAX_CREW_VERSION:
            raise InvalidKeyError("version")
        return f"doxland:scan:crew:{crew}:{version}:{self._ruleset}"

    async def is_done(self, paste_id: str, blob_hash: str, title_tag: str) -> bool:
        return await self._exists(self.done_key(paste_id, blob_hash, title_tag))

    async def mark_done(self, paste_id: str, blob_hash: str, title_tag: str) -> None:
        await self._mark(self.done_key(paste_id, blob_hash, title_tag))

    async def is_crew_done(self, crew_id: str, version: int) -> bool:
        return await self._exists(self.crew_done_key(crew_id, version))

    async def mark_crew_done(self, crew_id: str, version: int) -> None:
        await self._mark(self.crew_done_key(crew_id, version))

    async def _exists(self, key: str) -> bool:
        async with asyncio.timeout(STORE_DEADLINE):
            return int(await self._client.exists(key)) > 0

    async def _mark(self, key: str) -> None:
        async with asyncio.timeout(STORE_DEADLINE):
            await self._client.set(key, b"1", ex=DONE_TTL)

    async def duplicates(self, content_tag: str, paste_id: str) -> int:
        key = f"doxland:scan:dup:{_checked(DIGEST, content_tag)}"
        member = _checked(PASTE_ID, paste_id)
        async with asyncio.timeout(STORE_DEADLINE):
            result = await self._duplicates(
                keys=[key], args=[member, DUPLICATE_CAP, DUPLICATE_WINDOW]
            )
        count = int(result)
        if not 0 <= count <= DUPLICATE_CAP:
            raise StoreReplyError(count)
        return count

    async def ping(self) -> bool:
        async with asyncio.timeout(STORE_DEADLINE):
            return bool(await self._client.ping())
