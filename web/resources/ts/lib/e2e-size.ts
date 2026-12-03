export const ENVELOPE_FIXED_BYTES = 784;
export const CHUNK_BYTES = 65_536;
export const TAG_BYTES = 16;
export const BODY_MIN_BYTES = 4096;
export const FORMAT_CONTENT_MAX_BYTES = 2_097_152;
export const SITE_ARMOR_MAX_CHARS = 2_097_152;
export const SITE_CONTENT_MAX_BYTES = 1_540_096;

function checkedLength(length: number, max: number): number {
    if (!Number.isSafeInteger(length) || length < 0 || length > max) {
        throw new RangeError('length out of range');
    }
    return length;
}

export function padme(length: number): number {
    checkedLength(length, 0xffff_ffff);
    if (length < 2) {
        return length;
    }
    const exponent = 31 - Math.clz32(length);
    const significant = 32 - Math.clz32(exponent);
    const step = 2 ** (exponent - significant);
    return Math.ceil(length / step) * step;
}

export function bodyLength(contentBytes: number): number {
    return padme(Math.max(checkedLength(contentBytes, FORMAT_CONTENT_MAX_BYTES), BODY_MIN_BYTES));
}

export function envelopeBytes(contentBytes: number): number {
    const body = bodyLength(contentBytes);
    return ENVELOPE_FIXED_BYTES + body + TAG_BYTES * Math.ceil(body / CHUNK_BYTES);
}

export function base64UrlChars(bytes: number): number {
    checkedLength(bytes, Number.MAX_SAFE_INTEGER / 2);
    const rest = bytes % 3;
    return Math.floor(bytes / 3) * 4 + (rest === 0 ? 0 : rest + 1);
}

export function armoredChars(contentBytes: number): number {
    return base64UrlChars(envelopeBytes(contentBytes));
}

export function maxPlaintextBytes(armorCap: number): number {
    if (!Number.isSafeInteger(armorCap) || armorCap < armoredChars(0)) {
        return 0;
    }
    const cap = Math.min(armorCap, SITE_ARMOR_MAX_CHARS);
    let fits = 0;
    let tooLarge = FORMAT_CONTENT_MAX_BYTES + 1;
    while (tooLarge - fits > 1) {
        const middle = fits + Math.floor((tooLarge - fits) / 2);
        if (armoredChars(middle) <= cap) {
            fits = middle;
        } else {
            tooLarge = middle;
        }
    }
    return Math.min(fits, SITE_CONTENT_MAX_BYTES);
}
