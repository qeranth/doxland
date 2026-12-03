const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';

const LOOKUP: Int16Array = (() => {
    const table = new Int16Array(128).fill(-1);
    for (let i = 0; i < ALPHABET.length; i += 1) {
        table[ALPHABET.charCodeAt(i)] = i;
    }
    return table;
})();

export function encodeBase64Url(bytes: Uint8Array): string {
    let out = '';
    let i = 0;
    for (; i + 2 < bytes.length; i += 3) {
        const n = ((bytes[i] ?? 0) << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
        out += ALPHABET.charAt((n >>> 18) & 63) + ALPHABET.charAt((n >>> 12) & 63) + ALPHABET.charAt((n >>> 6) & 63) + ALPHABET.charAt(n & 63);
    }
    const rest = bytes.length - i;
    if (rest === 1) {
        const n = (bytes[i] ?? 0) << 16;
        out += ALPHABET.charAt((n >>> 18) & 63) + ALPHABET.charAt((n >>> 12) & 63);
    } else if (rest === 2) {
        const n = ((bytes[i] ?? 0) << 16) | ((bytes[i + 1] ?? 0) << 8);
        out += ALPHABET.charAt((n >>> 18) & 63) + ALPHABET.charAt((n >>> 12) & 63) + ALPHABET.charAt((n >>> 6) & 63);
    }
    return out;
}

function sextet(text: string, index: number): number {
    const code = text.charCodeAt(index);
    return code < 128 ? (LOOKUP[code] ?? -1) : -1;
}

export function decodeBase64Url(text: string): Uint8Array<ArrayBuffer> | null {
    const tail = text.length % 4;
    if (tail === 1) {
        return null;
    }
    const full = text.length - tail;
    const out = new Uint8Array((full / 4) * 3 + (tail === 0 ? 0 : tail - 1));
    let o = 0;
    for (let i = 0; i < full; i += 4) {
        const a = sextet(text, i);
        const b = sextet(text, i + 1);
        const c = sextet(text, i + 2);
        const d = sextet(text, i + 3);
        if ((a | b | c | d) < 0) {
            return null;
        }
        const n = (a << 18) | (b << 12) | (c << 6) | d;
        out[o] = n >>> 16;
        out[o + 1] = (n >>> 8) & 255;
        out[o + 2] = n & 255;
        o += 3;
    }
    if (tail === 2) {
        const a = sextet(text, full);
        const b = sextet(text, full + 1);
        if ((a | b) < 0 || (b & 15) !== 0) {
            return null;
        }
        out[o] = (a << 2) | (b >>> 4);
    } else if (tail === 3) {
        const a = sextet(text, full);
        const b = sextet(text, full + 1);
        const c = sextet(text, full + 2);
        if ((a | b | c) < 0 || (c & 3) !== 0) {
            return null;
        }
        out[o] = (a << 2) | (b >>> 4);
        out[o + 1] = ((b & 15) << 4) | (c >>> 2);
    }
    return out;
}
