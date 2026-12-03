export const QUIET_ZONE = 4;
export const MAX_TEXT_BYTES = 2048;
export const SVG_SCALE = 8;

const TEXT = /^https?:\/\/[\x21-\x7e]+$/;
const TYPE_INFO_POLY = 0x537;
const TYPE_INFO_MASK = 0x5412;
const VERSION_INFO_POLY = 0x1f25;
const LEVEL_M_BITS = 0;
const BYTE_MODE = 0x4;

const BLOCKS_M: readonly (readonly [number, readonly (readonly [number, number])[]])[] = [
    [10, [[1, 16]]],
    [16, [[1, 28]]],
    [26, [[1, 44]]],
    [18, [[2, 32]]],
    [24, [[2, 43]]],
    [16, [[4, 27]]],
    [18, [[4, 31]]],
    [22, [[2, 38], [2, 39]]],
    [22, [[3, 36], [2, 37]]],
    [26, [[4, 43], [1, 44]]],
    [30, [[1, 50], [4, 51]]],
    [22, [[6, 36], [2, 37]]],
    [22, [[8, 37], [1, 38]]],
    [24, [[4, 40], [5, 41]]],
    [24, [[5, 41], [5, 42]]],
    [28, [[7, 45], [3, 46]]],
    [28, [[10, 46], [1, 47]]],
    [26, [[9, 43], [4, 44]]],
    [26, [[3, 44], [11, 45]]],
    [26, [[3, 41], [13, 42]]],
    [26, [[17, 42]]],
    [28, [[17, 46]]],
    [28, [[4, 47], [14, 48]]],
    [28, [[6, 45], [14, 46]]],
    [28, [[8, 47], [13, 48]]],
    [28, [[19, 46], [4, 47]]],
    [28, [[22, 45], [3, 46]]],
    [28, [[3, 45], [23, 46]]],
    [28, [[21, 45], [7, 46]]],
    [28, [[19, 47], [10, 48]]],
    [28, [[2, 46], [29, 47]]],
    [28, [[10, 46], [23, 47]]],
    [28, [[14, 46], [21, 47]]],
    [28, [[14, 46], [23, 47]]],
    [28, [[12, 47], [26, 48]]],
    [28, [[6, 47], [34, 48]]],
    [28, [[29, 46], [14, 47]]],
    [28, [[13, 46], [32, 47]]],
    [28, [[40, 47], [7, 48]]],
    [28, [[18, 47], [31, 48]]],
];

const ALIGNMENT: readonly (readonly number[])[] = [
    [],
    [6, 18],
    [6, 22],
    [6, 26],
    [6, 30],
    [6, 34],
    [6, 22, 38],
    [6, 24, 42],
    [6, 26, 46],
    [6, 28, 50],
    [6, 30, 54],
    [6, 32, 58],
    [6, 34, 62],
    [6, 26, 46, 66],
    [6, 26, 48, 70],
    [6, 26, 50, 74],
    [6, 30, 54, 78],
    [6, 30, 56, 82],
    [6, 30, 58, 86],
    [6, 34, 62, 90],
    [6, 28, 50, 72, 94],
    [6, 26, 50, 74, 98],
    [6, 30, 54, 78, 102],
    [6, 28, 54, 80, 106],
    [6, 32, 58, 84, 110],
    [6, 30, 58, 86, 114],
    [6, 34, 62, 90, 118],
    [6, 26, 50, 74, 98, 122],
    [6, 30, 54, 78, 102, 126],
    [6, 26, 52, 78, 104, 130],
    [6, 30, 56, 82, 108, 134],
    [6, 34, 60, 86, 112, 138],
    [6, 30, 58, 86, 114, 142],
    [6, 34, 62, 90, 118, 146],
    [6, 30, 54, 78, 102, 126, 150],
    [6, 24, 50, 76, 102, 128, 154],
    [6, 28, 54, 80, 106, 132, 158],
    [6, 32, 58, 84, 110, 136, 162],
    [6, 26, 54, 82, 110, 138, 166],
    [6, 30, 58, 86, 114, 142, 170],
];

const FINDER = [
    [1, 1, 1, 1, 1, 1, 1],
    [1, 0, 0, 0, 0, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 1, 1, 1, 0, 1],
    [1, 0, 0, 0, 0, 0, 1],
    [1, 1, 1, 1, 1, 1, 1],
];

const ADJUSTMENT = [
    [1, 1, 1, 1, 1],
    [1, 0, 0, 0, 1],
    [1, 0, 1, 0, 1],
    [1, 0, 0, 0, 1],
    [1, 1, 1, 1, 1],
];

const TYPE_INFO_COORDINATES: readonly (readonly [number, number])[] = [
    [8, 0],
    [8, 1],
    [8, 2],
    [8, 3],
    [8, 4],
    [8, 5],
    [8, 7],
    [8, 8],
    [7, 8],
    [5, 8],
    [4, 8],
    [3, 8],
    [2, 8],
    [1, 8],
    [0, 8],
];

export interface QrCode {
    readonly version: number;
    readonly mask: number;
    readonly size: number;
    readonly rows: readonly string[];
}

class Bits {
    readonly bits: number[] = [];

    append(value: number, count: number): void {
        for (let i = count - 1; i >= 0; i -= 1) {
            this.bits.push((value >>> i) & 1);
        }
    }

    get size(): number {
        return this.bits.length;
    }

    byteAt(index: number): number {
        let value = 0;
        for (let i = 0; i < 8; i += 1) {
            value = (value << 1) | (this.bits[index * 8 + i] ?? 0);
        }
        return value;
    }
}

const EXP = new Uint8Array(512);
const LOG = new Uint8Array(256);
{
    let value = 1;
    for (let i = 0; i < 255; i += 1) {
        EXP[i] = value;
        LOG[value] = i;
        value <<= 1;
        if (value & 0x100) {
            value ^= 0x11d;
        }
    }
    for (let i = 255; i < 512; i += 1) {
        EXP[i] = EXP[i - 255] ?? 0;
    }
}

function multiply(a: number, b: number): number {
    return a === 0 || b === 0 ? 0 : (EXP[(LOG[a] ?? 0) + (LOG[b] ?? 0)] ?? 0);
}

function generator(degree: number): number[] {
    let poly = [1];
    for (let i = 0; i < degree; i += 1) {
        const next = new Array<number>(poly.length + 1).fill(0);
        for (let j = 0; j < poly.length; j += 1) {
            const coefficient = poly[j] ?? 0;
            next[j] = (next[j] ?? 0) ^ coefficient;
            next[j + 1] = (next[j + 1] ?? 0) ^ multiply(coefficient, EXP[i] ?? 0);
        }
        poly = next;
    }
    return poly;
}

export function reedSolomon(data: readonly number[], degree: number): number[] {
    const gen = generator(degree);
    const remainder = new Array<number>(degree).fill(0);
    for (const byte of data) {
        const factor = byte ^ (remainder[0] ?? 0);
        remainder.shift();
        remainder.push(0);
        for (let i = 0; i < degree; i += 1) {
            remainder[i] = (remainder[i] ?? 0) ^ multiply(gen[i + 1] ?? 0, factor);
        }
    }
    return remainder;
}

function totals(version: number): { readonly total: number; readonly ec: number; readonly blocks: number } {
    const [perBlock, groups] = BLOCKS_M[version - 1] ?? [0, []];
    let total = 0;
    let blocks = 0;
    for (const [count, dataCodewords] of groups) {
        total += count * (dataCodewords + perBlock);
        blocks += count;
    }
    return { total, ec: perBlock * blocks, blocks };
}

function chooseVersion(bits: number): number {
    for (let version = 1; version <= 40; version += 1) {
        const { total, ec } = totals(version);
        if (total - ec >= Math.floor((bits + 8) / 8)) {
            return version;
        }
    }
    throw new RangeError('qr data too big');
}

function countBits(version: number): number {
    return version <= 9 ? 8 : 16;
}

function interleave(data: Bits, version: number): Bits {
    const { total, ec, blocks } = totals(version);
    const dataBytes = total - ec;
    const group2 = total % blocks;
    const group1 = blocks - group2;
    const totalInGroup1 = Math.floor(total / blocks);
    const dataInGroup1 = Math.floor(dataBytes / blocks);
    const ecPerBlock = totalInGroup1 - dataInGroup1;
    const pairs: { readonly data: number[]; readonly ec: number[] }[] = [];
    let offset = 0;
    for (let block = 0; block < blocks; block += 1) {
        const size = block < group1 ? dataInGroup1 : dataInGroup1 + 1;
        const bytes: number[] = [];
        for (let i = 0; i < size; i += 1) {
            bytes.push(data.byteAt(offset + i));
        }
        offset += size;
        pairs.push({ data: bytes, ec: reedSolomon(bytes, ecPerBlock) });
    }
    const out = new Bits();
    const maxData = Math.max(...pairs.map((pair) => pair.data.length));
    for (let i = 0; i < maxData; i += 1) {
        for (const pair of pairs) {
            const byte = pair.data[i];
            if (byte !== undefined) {
                out.append(byte, 8);
            }
        }
    }
    for (let i = 0; i < ecPerBlock; i += 1) {
        for (const pair of pairs) {
            out.append(pair.ec[i] ?? 0, 8);
        }
    }
    return out;
}

function encodeBits(bytes: Uint8Array): { readonly bits: Bits; readonly version: number } {
    const provisional = chooseVersion(4 + countBits(1) + bytes.length * 8);
    const version = chooseVersion(4 + countBits(provisional) + bytes.length * 8);
    const bits = new Bits();
    bits.append(BYTE_MODE, 4);
    if (bytes.length >= 1 << countBits(version)) {
        throw new RangeError('qr data too long');
    }
    bits.append(bytes.length, countBits(version));
    for (const byte of bytes) {
        bits.append(byte, 8);
    }
    const { total, ec } = totals(version);
    const capacity = (total - ec) * 8;
    for (let i = 0; i < 4 && bits.size < capacity; i += 1) {
        bits.append(0, 1);
    }
    while (bits.size % 8 !== 0) {
        bits.append(0, 1);
    }
    for (let i = 0; bits.size < capacity; i += 1) {
        bits.append(i % 2 === 0 ? 0xec : 0x11, 8);
    }
    return { bits: interleave(bits, version), version };
}

function bch(value: number, poly: number): number {
    const msb = (n: number): number => (n === 0 ? 0 : 32 - Math.clz32(n));
    const polyMsb = msb(poly);
    let out = value << (polyMsb - 1);
    while (msb(out) >= polyMsb) {
        out ^= poly << (msb(out) - polyMsb);
    }
    return out;
}

function maskBit(mask: number, x: number, y: number): boolean {
    switch (mask) {
        case 0:
            return (x + y) % 2 === 0;
        case 1:
            return y % 2 === 0;
        case 2:
            return x % 3 === 0;
        case 3:
            return (x + y) % 3 === 0;
        case 4:
            return (Math.floor(y / 2) + Math.floor(x / 3)) % 2 === 0;
        case 5:
            return ((x * y) % 2) + ((x * y) % 3) === 0;
        case 6:
            return (((x * y) % 2) + ((x * y) % 3)) % 2 === 0;
        default:
            return (((x + y) % 2) + ((x * y) % 3)) % 2 === 0;
    }
}

function build(bits: Bits, version: number, mask: number): Int8Array[] {
    const size = 17 + 4 * version;
    const matrix = Array.from({ length: size }, () => new Int8Array(size).fill(-1));
    const set = (x: number, y: number, value: number): void => {
        const row = matrix[y];
        if (row !== undefined) {
            row[x] = value;
        }
    };
    const get = (x: number, y: number): number => matrix[y]?.[x] ?? 0;
    const finder = (x0: number, y0: number): void => {
        for (let y = 0; y < 7; y += 1) {
            for (let x = 0; x < 7; x += 1) {
                set(x0 + x, y0 + y, FINDER[y]?.[x] ?? 0);
            }
        }
    };
    finder(0, 0);
    finder(size - 7, 0);
    finder(0, size - 7);
    for (let x = 0; x < 8; x += 1) {
        set(x, 7, 0);
        set(size - 8 + x, 7, 0);
        set(x, size - 8, 0);
    }
    for (let y = 0; y < 7; y += 1) {
        set(7, y, 0);
        set(size - 8, y, 0);
        set(7, size - 7 + y, 0);
    }
    set(8, size - 8, 1);
    const centers = ALIGNMENT[version - 1] ?? [];
    for (const cy of centers) {
        for (const cx of centers) {
            if (get(cx, cy) !== -1) {
                continue;
            }
            for (let y = 0; y < 5; y += 1) {
                for (let x = 0; x < 5; x += 1) {
                    set(cx - 2 + x, cy - 2 + y, ADJUSTMENT[y]?.[x] ?? 0);
                }
            }
        }
    }
    for (let i = 8; i < size - 8; i += 1) {
        const bit = (i + 1) % 2;
        if (get(i, 6) === -1) {
            set(i, 6, bit);
        }
        if (get(6, i) === -1) {
            set(6, i, bit);
        }
    }
    const typeInfo = (LEVEL_M_BITS << 3) | mask;
    const typeBits = (((typeInfo << 10) | bch(typeInfo, TYPE_INFO_POLY)) ^ TYPE_INFO_MASK) & 0x7fff;
    for (let i = 0; i < 15; i += 1) {
        const bit = (typeBits >>> i) & 1;
        const [x1, y1] = TYPE_INFO_COORDINATES[i] ?? [0, 0];
        set(x1, y1, bit);
        if (i < 8) {
            set(size - i - 1, 8, bit);
        } else {
            set(8, size - 7 + (i - 8), bit);
        }
    }
    if (version >= 7) {
        const versionBits = (version << 12) | bch(version, VERSION_INFO_POLY);
        let index = 17;
        for (let i = 0; i < 6; i += 1) {
            for (let j = 0; j < 3; j += 1) {
                const bit = (versionBits >>> (17 - index)) & 1;
                index -= 1;
                set(i, size - 11 + j, bit);
                set(size - 11 + j, i, bit);
            }
        }
    }
    let bitIndex = 0;
    let direction = -1;
    let x = size - 1;
    let y = size - 1;
    while (x > 0) {
        if (x === 6) {
            x -= 1;
        }
        while (y >= 0 && y < size) {
            for (let i = 0; i < 2; i += 1) {
                const xx = x - i;
                if (get(xx, y) !== -1) {
                    continue;
                }
                let bit = bitIndex < bits.size ? (bits.bits[bitIndex] ?? 0) : 0;
                bitIndex += 1;
                if (maskBit(mask, xx, y)) {
                    bit ^= 1;
                }
                set(xx, y, bit);
            }
            y += direction;
        }
        direction = -direction;
        y += direction;
        x -= 2;
    }
    return matrix;
}

function penaltyRuns(matrix: readonly Int8Array[], horizontal: boolean): number {
    const size = matrix.length;
    let penalty = 0;
    for (let i = 0; i < size; i += 1) {
        let run = 0;
        let previous = -1;
        for (let j = 0; j < size; j += 1) {
            const bit = horizontal ? (matrix[i]?.[j] ?? 0) : (matrix[j]?.[i] ?? 0);
            if (bit === previous) {
                run += 1;
            } else {
                if (run >= 5) {
                    penalty += 3 + (run - 5);
                }
                run = 1;
                previous = bit;
            }
        }
        if (run >= 5) {
            penalty += 3 + (run - 5);
        }
    }
    return penalty;
}

function penaltyBlocks(matrix: readonly Int8Array[]): number {
    const size = matrix.length;
    let count = 0;
    for (let y = 0; y < size - 1; y += 1) {
        for (let x = 0; x < size - 1; x += 1) {
            const value = matrix[y]?.[x];
            if (value === matrix[y]?.[x + 1] && value === matrix[y + 1]?.[x] && value === matrix[y + 1]?.[x + 1]) {
                count += 1;
            }
        }
    }
    return 3 * count;
}

function penaltyFinders(matrix: readonly Int8Array[]): number {
    const size = matrix.length;
    const at = (x: number, y: number): number => matrix[y]?.[x] ?? -1;
    const pattern = [1, 0, 1, 1, 1, 0, 1];
    let penalty = 0;
    for (let y = 0; y < size; y += 1) {
        for (let x = 0; x < size; x += 1) {
            if (x + 6 < size && pattern.every((value, k) => at(x + k, y) === value)) {
                const after = x + 10 < size && [7, 8, 9, 10].every((k) => at(x + k, y) === 0);
                const before = x - 4 >= 0 && [1, 2, 3, 4].every((k) => at(x - k, y) === 0);
                if (after || before) {
                    penalty += 40;
                }
            }
            if (y + 6 < size && pattern.every((value, k) => at(x, y + k) === value)) {
                const after = y + 10 < size && [7, 8, 9, 10].every((k) => at(x, y + k) === 0);
                const before = y - 4 >= 0 && [1, 2, 3, 4].every((k) => at(x, y - k) === 0);
                if (after || before) {
                    penalty += 40;
                }
            }
        }
    }
    return penalty;
}

function penaltyBalance(matrix: readonly Int8Array[]): number {
    const size = matrix.length;
    let dark = 0;
    for (const row of matrix) {
        for (const value of row) {
            if (value === 1) {
                dark += 1;
            }
        }
    }
    return Math.floor(Math.abs(dark / (size * size) - 0.5) * 20) * 10;
}

export function penalty(matrix: readonly Int8Array[]): number {
    return penaltyRuns(matrix, true) + penaltyRuns(matrix, false) + penaltyBlocks(matrix) + penaltyFinders(matrix) + penaltyBalance(matrix);
}

export function encodeQr(text: string): QrCode {
    const bytes = new TextEncoder().encode(text);
    if (bytes.length > MAX_TEXT_BYTES || !TEXT.test(text)) {
        throw new RangeError('qr text must be a printable ASCII http(s) URL');
    }
    const { bits, version } = encodeBits(bytes);
    let best: Int8Array[] | null = null;
    let bestMask = 0;
    let bestPenalty = Number.POSITIVE_INFINITY;
    for (let mask = 0; mask < 8; mask += 1) {
        const matrix = build(bits, version, mask);
        const score = penalty(matrix);
        if (score < bestPenalty) {
            bestPenalty = score;
            bestMask = mask;
            best = matrix;
        }
    }
    const rows = (best ?? build(bits, version, bestMask)).map((row) => Array.from(row, (value) => (value === 1 ? '1' : '0')).join(''));
    return { version, mask: bestMask, size: rows.length, rows };
}

function dark(code: QrCode, x: number, y: number): boolean {
    const cx = x - QUIET_ZONE;
    const cy = y - QUIET_ZONE;
    return cx >= 0 && cy >= 0 && cx < code.size && cy < code.size && code.rows[cy]?.[cx] === '1';
}

export function qrWidth(code: QrCode): number {
    return code.size + 2 * QUIET_ZONE;
}

export function qrUnicode(code: QrCode): string {
    const width = qrWidth(code);
    const lines: string[] = [];
    for (let y = 0; y < width; y += 2) {
        let line = '';
        for (let x = 0; x < width; x += 1) {
            const top = dark(code, x, y);
            const bottom = dark(code, x, y + 1);
            line += top && bottom ? '█' : top ? '▀' : bottom ? '▄' : ' ';
        }
        lines.push(line);
    }
    return lines.join('\n');
}

export function qrAscii(code: QrCode): string {
    const width = qrWidth(code);
    const lines: string[] = [];
    for (let y = 0; y < width; y += 1) {
        let line = '';
        for (let x = 0; x < width; x += 1) {
            line += dark(code, x, y) ? '##' : '  ';
        }
        lines.push(line);
    }
    return lines.join('\n');
}

export function qrSvg(code: QrCode): string {
    const width = qrWidth(code);
    let path = '';
    for (let y = 0; y < width; y += 1) {
        let x = 0;
        while (x < width) {
            if (!dark(code, x, y)) {
                x += 1;
                continue;
            }
            const start = x;
            while (x < width && dark(code, x, y)) {
                x += 1;
            }
            path += `M${start} ${y}h${x - start}v1h-${x - start}z`;
        }
    }
    const pixels = SVG_SCALE * width;
    return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${width}" width="${pixels}" height="${pixels}" shape-rendering="crispEdges"><rect width="${width}" height="${width}" fill="#fff"/><path fill="#000" d="${path}"/></svg>`;
}
