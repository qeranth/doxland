import base64
import hashlib
import re
import sys
from pathlib import Path

SECRET_HEADER = b"== ed25519v1-secret: type0 ==\x00\x00\x00"
PUBLIC_HEADER = b"== ed25519v1-public: type0 ==\x00\x00\x00"
NAMES = ("hs_ed25519_secret_key", "hs_ed25519_public_key", "hostname")
HOST = re.compile(r"[a-z2-7]{55}d\.onion")
P = 2**255 - 19
D = -121665 * pow(121666, P - 2, P) % P
BX = 15112221349535400772501151409588531511454012693041857206046113283949847762202
BY = 46316835694926478169428394003475163141307993866256225615783033603165251855960

type Point = tuple[int, int, int, int]


class KeyFileError(Exception):
    pass


def add(a: Point, b: Point) -> Point:
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    pa = (y1 - x1) * (y2 - x2) % P
    pb = (y1 + x1) * (y2 + x2) % P
    pc = 2 * D * t1 * t2 % P
    pd = 2 * z1 * z2 % P
    e, f, g, h = pb - pa, pd - pc, pd + pc, pb + pa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def base_mult(scalar: int) -> bytes:
    result: Point = (0, 1, 1, 0)
    addend: Point = (BX, BY, 1, BX * BY % P)
    while scalar:
        if scalar & 1:
            result = add(result, addend)
        addend = add(addend, addend)
        scalar >>= 1
    x, y, z, _ = result
    inverse = pow(z, P - 2, P)
    x, y = x * inverse % P, y * inverse % P
    return (y | (x & 1) << 255).to_bytes(32, "little")


def onion_host(public: bytes) -> str:
    checksum = hashlib.sha3_256(b".onion checksum" + public + b"\x03").digest()[:2]
    return base64.b32encode(public + checksum + b"\x03").decode("ascii").lower() + ".onion"


def read(directory: Path) -> dict[str, bytes]:
    files: dict[str, bytes] = {}
    for name in NAMES:
        path = directory / name
        if path.is_symlink() or not path.is_file():
            raise KeyFileError(f"{name} is missing or not a regular file")
        files[name] = path.read_bytes()
    return files


def check(directory: Path) -> str:
    files = read(directory)
    secret = files["hs_ed25519_secret_key"]
    public = files["hs_ed25519_public_key"]
    if len(secret) != 96 or not secret.startswith(SECRET_HEADER):
        raise KeyFileError("hs_ed25519_secret_key is not a Tor v3 secret key file")
    if len(public) != 64 or not public.startswith(PUBLIC_HEADER):
        raise KeyFileError("hs_ed25519_public_key is not a Tor v3 public key file")
    scalar = secret[32:64]
    if scalar[0] & 7 or scalar[31] & 128 or not scalar[31] & 64:
        raise KeyFileError("the secret scalar is not clamped")
    key = public[32:]
    if base_mult(int.from_bytes(scalar, "little")) != key:
        raise KeyFileError("the secret key does not belong to the public key")
    host = onion_host(key)
    if not HOST.fullmatch(host) or files["hostname"] != f"{host}\n".encode("ascii"):
        raise KeyFileError("hostname does not match the public key")
    return host


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        sys.stderr.write("usage: onion-key-check.py DIRECTORY\n")
        return 2
    try:
        host = check(Path(argv[1]))
    except (KeyFileError, OSError) as exc:
        sys.stderr.write(f"onion-key-check: {exc}\n")
        return 1
    sys.stdout.write(f"{host}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
