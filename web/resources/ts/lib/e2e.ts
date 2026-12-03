import { decodeBase64Url } from './base64url';
import { E2eFailure, fail } from './e2e-codes';

export const KDF_NONE = 'none';
export const KDF_PBKDF2 = 'pbkdf2-sha256-600000';
export type Kdf = typeof KDF_NONE | typeof KDF_PBKDF2;

export const KEY_BYTES = 32;
export const PBKDF2_ITERATIONS = 600_000;
export const V1_ENVELOPE_MAX_BYTES = 2_097_152;

const SALT_BYTES = 16;
const IV_BYTES = 12;
const TAG_BYTES = 16;
const HKDF_INFO = 'doxland-e2e-v1:aes-256-gcm';
const AAD_PREFIX = 'doxland-e2e:v1:';
const HEAD = '{"v":1,"kdf":"';
const SALT_ITEM = '","salt":"';
const IV_ITEM = '","iv":"';
const CT_ITEM = '","ct":"';
const TAIL = '"}';

export interface Envelope {
    readonly kdf: Kdf;
    readonly salt: Uint8Array<ArrayBuffer>;
    readonly iv: Uint8Array<ArrayBuffer>;
    readonly ct: Uint8Array<ArrayBuffer>;
}

export function isV1(text: string): boolean {
    return text.startsWith('{');
}

function strip(text: string, prefix: string): string | null {
    return text.startsWith(prefix) ? text.slice(prefix.length) : null;
}

function decodeExact(text: string, length: number): Uint8Array<ArrayBuffer> {
    const bytes = decodeBase64Url(text);
    if (bytes === null || bytes.length !== length) {
        fail('encoding');
    }
    return bytes;
}

export function parseV1(text: string): Envelope {
    if (text.length > V1_ENVELOPE_MAX_BYTES || new TextEncoder().encode(text).length > V1_ENVELOPE_MAX_BYTES) {
        fail('too_large');
    }
    let rest = strip(text, HEAD) ?? fail('magic');
    let kdf: Kdf;
    if (rest.startsWith(KDF_PBKDF2)) {
        kdf = KDF_PBKDF2;
    } else if (rest.startsWith(KDF_NONE)) {
        kdf = KDF_NONE;
    } else {
        fail('kdf');
    }
    rest = strip(rest.slice(kdf.length), SALT_ITEM) ?? fail('field');
    if (rest.length < 22) {
        fail('truncated');
    }
    const salt = rest.slice(0, 22);
    rest = strip(rest.slice(22), IV_ITEM) ?? fail('field');
    if (rest.length < 16) {
        fail('truncated');
    }
    const iv = rest.slice(0, 16);
    rest = strip(rest.slice(16), CT_ITEM) ?? fail('field');
    if (!rest.endsWith(TAIL)) {
        fail('field');
    }
    const saltBytes = decodeExact(salt, SALT_BYTES);
    const ivBytes = decodeExact(iv, IV_BYTES);
    const ctBytes = decodeBase64Url(rest.slice(0, rest.length - TAIL.length));
    if (ctBytes === null) {
        fail('encoding');
    }
    if (ctBytes.length < TAG_BYTES) {
        fail('size');
    }
    return { kdf, salt: saltBytes, iv: ivBytes, ct: ctBytes };
}

export function needsPassphrase(envelope: Envelope): boolean {
    return envelope.kdf === KDF_PBKDF2;
}

function utf8(text: string): Uint8Array<ArrayBuffer> {
    return new TextEncoder().encode(text);
}

async function aesKey(subtle: SubtleCrypto, key: Uint8Array<ArrayBuffer>, envelope: Envelope, passphrase: Uint8Array<ArrayBuffer> | null): Promise<CryptoKey> {
    const ikm = new Uint8Array(passphrase === null ? KEY_BYTES : KEY_BYTES * 2);
    ikm.set(key);
    try {
        if (passphrase !== null) {
            const passKey = await subtle.importKey('raw', passphrase, 'PBKDF2', false, ['deriveBits']);
            const stretched = new Uint8Array(await subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: envelope.salt, iterations: PBKDF2_ITERATIONS }, passKey, 256));
            ikm.set(stretched, KEY_BYTES);
            stretched.fill(0);
        }
        const base = await subtle.importKey('raw', ikm, 'HKDF', false, ['deriveKey']);
        return await subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: envelope.salt, info: utf8(HKDF_INFO) }, base, { name: 'AES-GCM', length: 256 }, false, ['decrypt']);
    } finally {
        ikm.fill(0);
    }
}

export async function openV1(subtle: SubtleCrypto, envelope: Envelope, key: Uint8Array<ArrayBuffer>, passphrase: Uint8Array<ArrayBuffer> | null): Promise<string> {
    if (key.length !== KEY_BYTES) {
        fail('link');
    }
    if (needsPassphrase(envelope) && passphrase === null) {
        fail('passphrase_required');
    }
    let plain: Uint8Array<ArrayBuffer>;
    try {
        const derived = await aesKey(subtle, key, envelope, needsPassphrase(envelope) ? passphrase : null);
        plain = new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: envelope.iv, additionalData: utf8(AAD_PREFIX + envelope.kdf), tagLength: 128 }, derived, envelope.ct));
    } catch (error) {
        throw error instanceof E2eFailure ? error : new E2eFailure('decrypt');
    }
    try {
        return new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(plain);
    } catch {
        fail('decrypt');
    } finally {
        plain.fill(0);
    }
}
