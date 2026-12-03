import base64
import hashlib
import hmac
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

NETWORKS = ("bitcoin", "litecoin", "ethereum", "bsc", "polygon", "arbitrum", "base", "tron", "solana", "ton")
EVM = frozenset({"ethereum", "bsc", "polygon", "arbitrum", "base"})
UTXO = {"bitcoin": "bc", "litecoin": "ltc"}
XPUB_VERSIONS = {
    "bitcoin": {bytes.fromhex("0488B21E"), bytes.fromhex("04B24746")},
    "litecoin": {bytes.fromhex("019DA462"), bytes.fromhex("01B26EF6"), bytes.fromhex("04B24746")},
}
B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
BECH32 = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
FINGERPRINT = re.compile(r"\b[0-9A-HJKMNP-TV-Z]{4}(?:-[0-9A-HJKMNP-TV-Z]{4}){3}\b")
PIN = re.compile(r"\b(?:address|xpub|token):[a-z]+(?:\.[A-Z]+)?:[0-9A-HJKMNP-TV-Z]{4}(?:-[0-9A-HJKMNP-TV-Z]{4}){3}\b")
BECH32_ADDRESS = re.compile(r"\b(?:bc|ltc)1q[02-9ac-hj-np-z]{38}\b")
REASON = "QA receiving address from infra/dev/pay/addresses.txt"
FIELD_P = 2**256 - 2**32 - 977
ORDER_N = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
GEN = (
    0x79BE667EF9DCBBAC55A06295CE870B07029BFCDB2DCE28D959F2815B16F81798,
    0x483ADA7726A3C4655DA4FBFC0E1108A8FD17B448A68554199C47D08FFB10D4B8,
)
MAX_GAP = 1000
RUN_TIMEOUT = 60

type Point = tuple[int, int] | None


class ProvisionError(Exception):
    pass


@dataclass(frozen=True)
class Entry:
    kind: str
    network: str
    value: str
    gap: int


def _rc(t: int) -> int:
    r = 1
    for _ in range(t % 255):
        r <<= 1
        if r & 0x100:
            r ^= 0x171
    return r & 1


ROUND_CONSTANTS = tuple(sum(_rc(j + 7 * i) << (2**j - 1) for j in range(7)) for i in range(24))


def _rotations() -> tuple[int, ...]:
    offsets = [0] * 25
    x, y = 1, 0
    for t in range(24):
        offsets[x + 5 * y] = ((t + 1) * (t + 2) // 2) % 64
        x, y = y, (2 * x + 3 * y) % 5
    return tuple(offsets)


ROTATIONS = _rotations()
MASK64 = (1 << 64) - 1


def _rol(value: int, shift: int) -> int:
    return ((value << shift) | (value >> (64 - shift))) & MASK64 if shift else value


def _keccak_f(lanes: list[int]) -> None:
    for rc in ROUND_CONSTANTS:
        c = [lanes[x] ^ lanes[x + 5] ^ lanes[x + 10] ^ lanes[x + 15] ^ lanes[x + 20] for x in range(5)]
        d = [c[(x - 1) % 5] ^ _rol(c[(x + 1) % 5], 1) for x in range(5)]
        a = [lanes[i] ^ d[i % 5] for i in range(25)]
        b = [0] * 25
        for x in range(5):
            for y in range(5):
                b[y + 5 * ((2 * x + 3 * y) % 5)] = _rol(a[x + 5 * y], ROTATIONS[x + 5 * y])
        for x in range(5):
            for y in range(5):
                lanes[x + 5 * y] = b[x + 5 * y] ^ (~b[(x + 1) % 5 + 5 * y] & b[(x + 2) % 5 + 5 * y])
        lanes[0] ^= rc


def keccak256(data: bytes) -> bytes:
    rate = 136
    padded = bytearray(data)
    padded.append(0x01)
    padded.extend(bytes(-len(padded) % rate))
    padded[-1] |= 0x80
    lanes = [0] * 25
    for start in range(0, len(padded), rate):
        block = padded[start : start + rate]
        for i in range(rate // 8):
            lanes[i] ^= int.from_bytes(block[8 * i : 8 * i + 8], "little")
        _keccak_f(lanes)
    return b"".join(lane.to_bytes(8, "little") for lane in lanes[:4])


def eip55(address: str) -> str:
    body = address[2:].lower()
    digest = keccak256(body.encode()).hex()
    return "0x" + "".join(ch.upper() if ch.isalpha() and int(digest[i], 16) >= 8 else ch for i, ch in enumerate(body))


def b58decode(text: str) -> bytes:
    if not text or any(ch not in B58 for ch in text):
        raise ProvisionError("not base58")
    number = 0
    for ch in text:
        number = number * 58 + B58.index(ch)
    body = number.to_bytes((number.bit_length() + 7) // 8, "big") if number else b""
    return bytes(len(text) - len(text.lstrip("1"))) + body


def b58encode(data: bytes) -> str:
    number = int.from_bytes(data, "big")
    text = ""
    while number:
        number, rest = divmod(number, 58)
        text = B58[rest] + text
    return "1" * (len(data) - len(data.lstrip(b"\0"))) + text


def b58check_decode(text: str) -> bytes:
    raw = b58decode(text)
    if len(raw) < 5 or hashlib.sha256(hashlib.sha256(raw[:-4]).digest()).digest()[:4] != raw[-4:]:
        raise ProvisionError("bad base58check checksum")
    return raw[:-4]


def crc16_xmodem(data: bytes) -> int:
    crc = 0
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def crockford(data: bytes) -> str:
    bits = int.from_bytes(data, "big")
    count = len(data) * 8 // 5
    chars = [CROCKFORD[(bits >> (5 * (count - 1 - i))) & 31] for i in range(count)]
    return "-".join("".join(chars[i : i + 4]) for i in range(0, count, 4))


def fingerprint(kind: str, scope: str, canonical: str) -> str:
    return crockford(hashlib.sha256(f"doxland-pay-v1|{kind}|{scope}|{canonical}".encode()).digest()[:10])


def canonical_address(network: str, value: str) -> str:
    if network in EVM:
        if not re.fullmatch(r"0x[0-9a-fA-F]{40}", value) or value[2:] in {value[2:].lower(), value[2:].upper()}:
            raise ProvisionError(f"{network}: an EVM address needs 0x, 40 hex digits and a mixed-case EIP-55 checksum")
        if eip55(value) != value:
            raise ProvisionError(f"{network}: EIP-55 checksum mismatch")
        return value
    if network == "tron":
        raw = b58check_decode(value)
        if len(value) != 34 or len(raw) != 21 or raw[0] != 0x41:
            raise ProvisionError("tron: a TRON address is 34 base58check characters with version 0x41")
        return value
    if network == "solana":
        if len(b58decode(value)) != 32 or b58encode(b58decode(value)) != value:
            raise ProvisionError("solana: the address must decode to exactly 32 bytes")
        return value
    if network == "ton":
        return canonical_ton(value)
    raise ProvisionError(f"{network}: no typed address on this network")


def canonical_ton(value: str) -> str:
    raw = re.fullmatch(r"0:([0-9a-fA-F]{64})", value)
    if raw:
        return "0:" + raw.group(1).lower()
    if not re.fullmatch(r"[A-Za-z0-9_-]{48}", value):
        raise ProvisionError("ton: expected 48 base64url characters or 0:<64 hex>")
    data = base64.urlsafe_b64decode(value)
    if data[0] not in {0x11, 0x51} or data[1] != 0:
        raise ProvisionError("ton: only mainnet workchain 0 addresses are accepted")
    if crc16_xmodem(data[:34]).to_bytes(2, "big") != data[34:]:
        raise ProvisionError("ton: CRC16 mismatch")
    return "0:" + data[2:34].hex()


def _point_add(a: Point, b: Point) -> Point:
    if a is None:
        return b
    if b is None:
        return a
    if a[0] == b[0] and (a[1] + b[1]) % FIELD_P == 0:
        return None
    if a == b:
        slope = 3 * a[0] * a[0] * pow(2 * a[1], -1, FIELD_P) % FIELD_P
    else:
        slope = (b[1] - a[1]) * pow(b[0] - a[0], -1, FIELD_P) % FIELD_P
    x = (slope * slope - a[0] - b[0]) % FIELD_P
    return x, (slope * (a[0] - x) - a[1]) % FIELD_P


def _point_mul(k: int, point: Point = GEN) -> Point:
    result: Point = None
    while k:
        if k & 1:
            result = _point_add(result, point)
        point = _point_add(point, point)
        k >>= 1
    return result


def _serialize(point: Point) -> bytes:
    if point is None:
        raise ProvisionError("point at infinity")
    return bytes([2 + (point[1] & 1)]) + point[0].to_bytes(32, "big")


def _decompress(data: bytes) -> Point:
    if len(data) != 33 or data[0] not in {2, 3}:
        raise ProvisionError("the extended key does not hold a compressed public key")
    x = int.from_bytes(data[1:], "big")
    if x >= FIELD_P:
        raise ProvisionError("public key x out of range")
    y = pow((pow(x, 3, FIELD_P) + 7) % FIELD_P, (FIELD_P + 1) // 4, FIELD_P)
    if (y * y - x * x * x - 7) % FIELD_P:
        raise ProvisionError("public key is not on secp256k1")
    if (y & 1) != (data[0] & 1):
        y = FIELD_P - y
    return x, y


def _child(point: Point, chain: bytes, index: int) -> tuple[Point, bytes]:
    digest = hmac.new(chain, _serialize(point) + index.to_bytes(4, "big"), "sha512").digest()
    tweak = int.from_bytes(digest[:32], "big")
    return (_point_add(_point_mul(tweak), point) if tweak < ORDER_N else None), digest[32:]


def _bech32(hrp: str, program: bytes) -> str:
    acc, bits, data = 0, 0, [0]
    for byte in program:
        acc = acc << 8 | byte
        bits += 8
        while bits >= 5:
            bits -= 5
            data.append(acc >> bits & 31)
    if bits:
        data.append(acc << (5 - bits) & 31)
    gens = (0x3B6A57B2, 0x26508E6D, 0x1EA119FA, 0x3D4233DD, 0x2A1462B3)
    check = 1
    for value in [ord(c) >> 5 for c in hrp] + [0] + [ord(c) & 31 for c in hrp] + data + [0] * 6:
        top = check >> 25
        check = (check & 0x1FFFFFF) << 5 ^ value
        for i in range(5):
            check ^= gens[i] if (top >> i) & 1 else 0
    check ^= 1
    return hrp + "1" + "".join(BECH32[v] for v in data + [check >> 5 * (5 - i) & 31 for i in range(6)])


def receive_addresses(network: str, xpub: str, count: int) -> list[str]:
    raw = b58check_decode(xpub)
    if len(raw) != 78 or raw[:4] not in XPUB_VERSIONS[network]:
        raise ProvisionError(f"{network}: not a mainnet account extended public key for this network")
    if raw[4] != 3 or int.from_bytes(raw[9:13], "big") < 2**31:
        raise ProvisionError(f"{network}: the extended key must be an account key (depth 3, hardened)")
    point, chain = _child(_decompress(raw[45:78]), raw[13:45], 0)
    if point is None:
        raise ProvisionError(f"{network}: the receive chain of this key is invalid")
    out: list[str] = []
    index = 0
    while len(out) < count:
        child, _ = _child(point, chain, index)
        index += 1
        if child is not None:
            key_hash = hashlib.new("ripemd160", hashlib.sha256(_serialize(child)).digest()).digest()
            out.append(_bech32(UTXO[network], key_hash))
    return out


def parse_entries(path: Path) -> list[Entry]:
    entries = []
    seen: set[str] = set()
    for number, line in enumerate(path.read_text(encoding="ascii").splitlines(), 1):
        parts = line.split()
        where = f"{path.name}:{number}"
        if len(parts) == 3 and parts[0] == "address":
            entry = Entry("address", parts[1], parts[2], 0)
        elif len(parts) == 4 and parts[0] == "xpub" and parts[3].isdigit():
            entry = Entry("xpub", parts[1], parts[2], int(parts[3]))
        else:
            raise ProvisionError(f"{where}: expected 'address NETWORK VALUE' or 'xpub NETWORK XPUB GAP'")
        if entry.network not in NETWORKS or entry.network in seen:
            raise ProvisionError(f"{where}: unknown or repeated network {entry.network}")
        if (entry.kind == "xpub") != (entry.network in UTXO):
            raise ProvisionError(
                f"{where}: {entry.network} needs {'an xpub' if entry.network in UTXO else 'an address'}"
            )
        if entry.kind == "xpub" and not 1 <= entry.gap <= MAX_GAP:
            raise ProvisionError(f"{where}: gap must be 1 to {MAX_GAP}")
        seen.add(entry.network)
        entries.append(entry)
    if seen != set(NETWORKS):
        raise ProvisionError(f"{path.name}: missing networks {sorted(set(NETWORKS) - seen)}")
    return entries


def check(path: Path) -> list[str]:
    lines = []
    for entry in parse_entries(path):
        if entry.kind == "address":
            canonical = canonical_address(entry.network, entry.value)
            lines.append(f"{entry.network:9} address {fingerprint('address', entry.network, canonical)} {canonical}")
        else:
            first = receive_addresses(entry.network, entry.value, 3)
            lines.append(f"{entry.network:9} xpub    gap {entry.gap} {' '.join(first)}")
    return lines


def load_env(path: Path) -> dict[str, str]:
    env = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        name, sep, value = line.partition("=")
        if sep and re.fullmatch(r"[A-Z][A-Z0-9_]*", name):
            env[name] = value
    return env


class Pay:
    def __init__(self, binary: Path, env_file: Path, home: str) -> None:
        self.binary = binary
        self.env = load_env(env_file) | {
            "DOXLAND_PAY_CRYPTO_ENABLED": "false",
            "DOXLAND_PAY_PINS": "",
            "HOME": home,
            "PATH": "/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
            "TZ": "UTC",
        }

    def run(self, *args: str, refusals: tuple[str, ...] = ()) -> str:
        result = subprocess.run(
            [str(self.binary), *args],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=RUN_TIMEOUT,
            check=False,
            stdin=subprocess.DEVNULL,
        )
        output = result.stdout + result.stderr
        if result.returncode != 0 and not any(f"error: {r}" in output for r in refusals):
            shown = "".join(ch for ch in output if ch.isprintable() or ch == "\n")[-2000:]
            raise ProvisionError(f"doxland-pay {' '.join(args[:2])} exited {result.returncode}:\n{shown}")
        return output

    def pins(self) -> list[str]:
        found: list[str] = PIN.findall(self.run("pins"))
        return found


def only_fingerprint(output: str, what: str) -> str:
    found: list[str] = sorted(set(FINGERPRINT.findall(output)))
    if len(found) != 1:
        raise ProvisionError(f"{what}: expected one fingerprint in the doxland-pay output, found {len(found)}")
    return found[0]


def apply(pay: Pay, path: Path) -> str:
    entries = parse_entries(path)
    pins = set(pay.pins())
    for entry in entries:
        if entry.kind == "address":
            canonical = canonical_address(entry.network, entry.value)
            expected = fingerprint("address", entry.network, canonical)
            if f"address:{entry.network}:{expected}" in pins:
                continue
            shown = only_fingerprint(
                pay.run("address", "set", entry.network, entry.value, "--reason", REASON), entry.network
            )
            if shown != expected:
                raise ProvisionError(
                    f"{entry.network}: doxland-pay printed fingerprint {shown}, SPEC 22.4.2 gives {expected}"
                )
            pay.run("address", "set", entry.network, entry.value, "--reason", REASON, "--confirm", shown)
            continue
        args = ("xpub", "set", entry.network, entry.value, "--gap", str(entry.gap), "--reason", REASON)
        preview = pay.run(*args)
        shown = only_fingerprint(preview, entry.network)
        if f"xpub:{entry.network}:{shown}" in pins:
            continue
        expected_addresses = receive_addresses(entry.network, entry.value, 3)
        if BECH32_ADDRESS.findall(preview)[:3] != expected_addresses:
            raise ProvisionError(f"{entry.network}: doxland-pay derived other first receive addresses than BIP84 gives")
        pay.run(*args, "--confirm", shown)
    final = pay.pins()
    missing = [e.network for e in entries if not any(p.split(":")[1] == e.network for p in final)]
    if missing:
        raise ProvisionError(f"doxland-pay pins lacks {', '.join(missing)} after provisioning")
    for entry in entries:
        pay.run("network", "enable", entry.network, "--reason", "QA watches every network", refusals=("no change",))
    return ",".join(final)


def main(argv: list[str]) -> int:
    try:
        if len(argv) == 3 and argv[1] == "check":
            sys.stdout.write("\n".join(check(Path(argv[2]))) + "\n")
            return 0
        if len(argv) == 6 and argv[1] == "apply":
            sys.stdout.write(apply(Pay(Path(argv[2]), Path(argv[3]), argv[5]), Path(argv[4])) + "\n")
            return 0
    except (ProvisionError, OSError, ValueError, subprocess.TimeoutExpired) as exc:
        sys.stderr.write(f"pay provisioning: {exc}\n")
        return 1
    sys.stderr.write("usage: provision.py check ADDRESSES | apply PAY_BIN PAY_ENV ADDRESSES HOME\n")
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
