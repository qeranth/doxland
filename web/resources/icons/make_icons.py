import json
import struct
import sys
import zlib
from pathlib import Path

GRID = (
    "................",
    "................",
    "..#######.......",
    "..##....##......",
    "..##.....##.....",
    "..##.....##.....",
    "..##.....##.....",
    "..##.....##.....",
    "..##.....##.....",
    "..##.....##.....",
    "..##.....##.....",
    "..##....##..###.",
    "..#######...###.",
    "................",
    "................",
    "................",
)

DARK = ((0, 0, 0), (255, 255, 255))

THEMES = {
    "classic": "#000000",
    "green": "#020c05",
    "amber": "#0c0700",
    "ice": "#00080d",
    "white": "#050505",
}

WEB = Path(__file__).resolve().parents[2]

LENGTH_BASE = (3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258)
LENGTH_EXTRA = (0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0)


class Bits:
    def __init__(self) -> None:
        self.out = bytearray()
        self.acc = 0
        self.count = 0

    def put(self, value: int, width: int) -> None:
        self.acc |= value << self.count
        self.count += width
        while self.count >= 8:
            self.out.append(self.acc & 0xFF)
            self.acc >>= 8
            self.count -= 8

    def code(self, value: int, width: int) -> None:
        self.put(int(format(value, f"0{width}b")[::-1], 2), width)

    def flush(self) -> bytes:
        if self.count:
            self.out.append(self.acc & 0xFF)
        return bytes(self.out)


def literal(bits: Bits, symbol: int) -> None:
    if symbol < 144:
        bits.code(0x30 + symbol, 8)
    elif symbol < 256:
        bits.code(0x190 + symbol - 144, 9)
    elif symbol < 280:
        bits.code(symbol - 256, 7)
    else:
        bits.code(0xC0 + symbol - 280, 8)


def run(bits: Bits, length: int) -> None:
    index = max(i for i, base in enumerate(LENGTH_BASE) if base <= length)
    literal(bits, 257 + index)
    if LENGTH_EXTRA[index]:
        bits.put(length - LENGTH_BASE[index], LENGTH_EXTRA[index])
    bits.code(0, 5)


def deflate(raw: bytes) -> bytes:
    bits = Bits()
    bits.put(1, 1)
    bits.put(1, 2)
    i = 0
    while i < len(raw):
        if i > 0 and raw[i] == raw[i - 1]:
            length = 0
            while i + length < len(raw) and length < 258 and raw[i + length] == raw[i - 1]:
                length += 1
            if length >= 3:
                run(bits, length)
                i += length
                continue
        literal(bits, raw[i])
        i += 1
    literal(bits, 256)
    return b"\x78\x01" + bits.flush() + struct.pack(">I", zlib.adler32(raw))


def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def png(size: int, cell: int, colours: tuple[tuple[int, int, int], tuple[int, int, int]]) -> bytes:
    offset = (size - 16 * cell) // 2
    raw = bytearray()
    for y in range(size):
        row = bytearray()
        gy = (y - offset) // cell if offset <= y < offset + 16 * cell else -1
        for x in range(size):
            gx = (x - offset) // cell if offset <= x < offset + 16 * cell else -1
            on = gy >= 0 and gx >= 0 and GRID[gy][gx] == "#"
            row.extend(colours[1] if on else colours[0])
            row.append(255)
        filtered = bytearray(row[:4])
        filtered.extend((row[j] - row[j - 4]) & 0xFF for j in range(4, len(row)))
        raw.append(1)
        raw.extend(filtered)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", deflate(bytes(raw))) + chunk(b"IEND", b"")


def ico(images: list[tuple[int, bytes]]) -> bytes:
    head = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for size, data in images:
        entries += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return head + entries + b"".join(data for _, data in images)


def runs(row: str) -> list[tuple[int, int]]:
    found = []
    x = 0
    while x < len(row):
        if row[x] == "#":
            start = x
            while x < len(row) and row[x] == "#":
                x += 1
            found.append((start, x - start))
        else:
            x += 1
    return found


def svg() -> bytes:
    rects = "".join(
        f'<rect class="m" x="{x}" y="{y}" width="{w}" height="1"/>' for y, row in enumerate(GRID) for x, w in runs(row)
    )
    style = ".b{fill:#000000}.m{fill:#ffffff}@media (prefers-color-scheme:light){.b{fill:#ffffff}.m{fill:#000000}}"
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="16" height="16" shape-rendering="crispEdges">'
        f'<style>{style}</style><rect class="b" width="16" height="16"/>{rects}</svg>\n'
    ).encode()


def manifest(colour: str) -> bytes:
    data = {
        "name": "doxland",
        "short_name": "doxland",
        "start_url": "/",
        "scope": "/",
        "display": "minimal-ui",
        "background_color": colour,
        "theme_color": colour,
        "icons": [
            {"src": "/icons/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any"},
            {"src": "/icons/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any"},
            {"src": "/icons/icon-maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable"},
        ],
    }
    return (json.dumps(data, indent=2) + "\n").encode()


def files() -> dict[str, bytes]:
    out = {
        "public/favicon.svg": svg(),
        "public/favicon.ico": ico([(16, png(16, 1, DARK)), (32, png(32, 2, DARK)), (48, png(48, 3, DARK))]),
        "public/icons/apple-touch-icon.png": png(180, 10, DARK),
        "public/icons/icon-192.png": png(192, 12, DARK),
        "public/icons/icon-512.png": png(512, 32, DARK),
        "public/icons/icon-maskable-512.png": png(512, 20, DARK),
    }
    for theme, colour in THEMES.items():
        out[f"public/manifest/{theme}.webmanifest"] = manifest(colour)
    return out


def main(argv: list[str]) -> int:
    check = argv[1:] == ["--check"]
    if argv[1:] not in ([], ["--check"]):
        print("usage: make_icons.py [--check]", file=sys.stderr)
        return 2
    stale = []
    for name, data in files().items():
        path = WEB / name
        if check:
            if not path.is_file() or path.read_bytes() != data:
                stale.append(name)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    if stale:
        print("icons out of date: " + ", ".join(stale), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
