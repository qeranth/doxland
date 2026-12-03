import hashlib
import os
import re
import secrets
import socket
import subprocess
import time
from collections.abc import AsyncIterator, Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path

import pytest
import pytest_asyncio
import valkey
import valkey.asyncio as avalkey

from doxland_scanner.config import ValkeySettings, parse_valkey_url
from doxland_scanner.pool import DetectorPool
from tests.helpers import REPO

QA = Path(os.environ.get("DOXLAND_QA", str(Path.home() / ".local" / "share" / "doxland-qa")))
VALKEY_SERVER = Path(
    os.environ.get("DOXLAND_SCANNER_VALKEY_SERVER", str(QA / "bin" / "valkey-server"))
)
TEST_DB = 3
ACL_TEMPLATE = REPO / "infra" / "dev" / "valkey" / "users.acl"
ACL_PLACEHOLDER = re.compile(r"@([A-Z][A-Z0-9_]{0,31})_HASH@")


@dataclass(frozen=True)
class PrivateValkey:
    port: int
    passwords: dict[str, str]

    def url(self, user: str, db: int = TEST_DB) -> str:
        return f"redis://{user}:{self.passwords[user]}@127.0.0.1:{self.port}/{db}"

    def settings(self, user: str) -> ValkeySettings:
        return parse_valkey_url(self.url(user), "TEST")

    @contextmanager
    def sync(self, user: str) -> Iterator[valkey.Valkey]:
        client = valkey.Valkey(
            host="127.0.0.1",
            port=self.port,
            db=TEST_DB,
            username=user,
            password=self.passwords[user],
            socket_timeout=5,
        )
        try:
            yield client
        finally:
            client.connection_pool.disconnect()

    def client(self, user: str) -> avalkey.Valkey:
        return avalkey.Valkey(
            host="127.0.0.1",
            port=self.port,
            db=TEST_DB,
            username=user,
            password=self.passwords[user],
            socket_timeout=10,
        )


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        port: int = sock.getsockname()[1]
        return port


def _acl_users() -> list[str]:
    template = ACL_TEMPLATE.read_text(encoding="utf-8")
    return sorted({name.lower() for name in ACL_PLACEHOLDER.findall(template)})


def _render_acl(target: Path, passwords: dict[str, str]) -> None:
    template = ACL_TEMPLATE.read_text(encoding="utf-8")
    for user, password in passwords.items():
        digest = hashlib.sha256(password.encode()).hexdigest()
        template = template.replace(f"@{user.upper()}_HASH@", digest)
    if ACL_PLACEHOLDER.search(template) is not None:
        raise AssertionError(ACL_TEMPLATE)
    target.write_text(template, encoding="utf-8")
    target.chmod(0o600)


@pytest.fixture(scope="session")
def private_valkey(tmp_path_factory: pytest.TempPathFactory) -> Iterator[PrivateValkey]:
    if not os.access(VALKEY_SERVER, os.X_OK):
        pytest.skip("valkey-server binary is not available")
    workdir = tmp_path_factory.mktemp("valkey")
    workdir.chmod(0o700)
    passwords = {user: secrets.token_hex(20) for user in _acl_users()}
    _render_acl(workdir / "users.acl", passwords)
    port = _free_port()
    args = [
        str(VALKEY_SERVER),
        "--port",
        str(port),
        "--bind",
        "127.0.0.1",
        "--protected-mode",
        "yes",
        "--save",
        "",
        "--appendonly",
        "no",
        "--dir",
        str(workdir),
        "--aclfile",
        str(workdir / "users.acl"),
        "--maxmemory",
        "64mb",
        "--maxmemory-policy",
        "noeviction",
        "--logfile",
        str(workdir / "valkey.log"),
    ]
    process = subprocess.Popen(args, stdin=subprocess.DEVNULL)
    server = PrivateValkey(port, passwords)
    try:
        with server.sync("admin") as admin:
            deadline = time.monotonic() + 10
            while True:
                try:
                    if admin.ping():
                        break
                except valkey.ConnectionError:
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(0.05)
        yield server
    finally:
        process.terminate()
        try:
            process.wait(10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(10)


@pytest.fixture
def clean_valkey(private_valkey: PrivateValkey) -> PrivateValkey:
    with private_valkey.sync("admin") as admin:
        admin.flushdb()
    return private_valkey


@pytest_asyncio.fixture
async def pool() -> AsyncIterator[DetectorPool]:
    detector_pool = DetectorPool(size=2)
    await detector_pool.start()
    try:
        yield detector_pool
    finally:
        await detector_pool.close()
