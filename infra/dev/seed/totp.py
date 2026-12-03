import base64
import hashlib
import hmac
import struct
import sys
import time
from pathlib import Path


def read_credentials(path: Path) -> dict[str, str]:
    values: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        name, sep, value = line.partition("=")
        if sep:
            values[name] = value
    return values


def totp(secret_b32: str, at: float, step: int = 30, digits: int = 6) -> str:
    padded = secret_b32 + "=" * (-len(secret_b32) % 8)
    key = base64.b32decode(padded, casefold=False)
    counter = struct.pack(">Q", int(at) // step)
    digest = hmac.new(key, counter, hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    code = (struct.unpack(">I", digest[offset : offset + 4])[0] & 0x7FFFFFFF) % 10**digits
    return f"{code:0{digits}d}"


def main() -> int:
    if len(sys.argv) != 3 or sys.argv[2] not in {"admin", "moderator"}:
        sys.stderr.write("usage: totp.py CREDENTIALS admin|moderator\n")
        return 2
    values = read_credentials(Path(sys.argv[1]))
    secret = values.get(f"DOXLAND_QA_{sys.argv[2].upper()}_TOTP_SECRET")
    if not secret:
        sys.stderr.write("totp: no secret for that account\n")
        return 1
    sys.stdout.write(totp(secret, time.time()) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
