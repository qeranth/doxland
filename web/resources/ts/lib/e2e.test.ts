import { describe, expect, it } from 'vitest';

import vectors from '../../../../docs/vectors/e2e.json';
import { encodeBase64Url } from './base64url';
import { E2eFailure } from './e2e-codes';
import { isV1, KDF_NONE, needsPassphrase, openV1, parseV1, V1_ENVELOPE_MAX_BYTES, type Envelope } from './e2e';

function fromHex(text: string): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(text.length / 2);
    for (let i = 0; i < out.length; i += 1) {
        out[i] = Number.parseInt(text.slice(i * 2, i * 2 + 2), 16);
    }
    return out;
}

const subtle = crypto.subtle;

function vector(index: number): (typeof vectors.vectors)[number] {
    const found = vectors.vectors[index];
    if (found === undefined) {
        throw new Error('missing vector');
    }
    return found;
}

function passBytes(passphrase: string | null): Uint8Array<ArrayBuffer> | null {
    return passphrase === null ? null : new TextEncoder().encode(passphrase.normalize('NFC'));
}

async function code(promise: Promise<unknown>): Promise<string> {
    try {
        await promise;
    } catch (error) {
        return error instanceof E2eFailure ? error.code : 'other';
    }
    return 'none';
}

function parseCode(text: string): string {
    try {
        parseV1(text);
    } catch (error) {
        return error instanceof E2eFailure ? error.code : 'other';
    }
    return 'none';
}

describe('v1 vectors', () => {
    it('open to the plaintext', async () => {
        for (const item of vectors.vectors) {
            const envelope = parseV1(item.envelope);
            expect(needsPassphrase(envelope)).toBe(item.passphrase !== null);
            expect(await openV1(subtle, envelope, fromHex(item.fragment_key_hex), passBytes(item.passphrase))).toBe(item.plaintext);
        }
    }, 30_000);

    it('derive the published AES key', async () => {
        for (const item of vectors.vectors) {
            const envelope = parseV1(item.envelope);
            const aesKey = await subtle.importKey('raw', fromHex(item.aes_key_hex), 'AES-GCM', false, ['decrypt']);
            const plain = await subtle.decrypt({ name: 'AES-GCM', iv: envelope.iv, additionalData: new TextEncoder().encode(item.aad), tagLength: 128 }, aesKey, envelope.ct);
            expect(new TextDecoder().decode(plain)).toBe(item.plaintext);
        }
    });

    it('are recognised as v1 only by their leading brace', () => {
        for (const item of vectors.vectors) {
            expect(isV1(item.envelope)).toBe(true);
        }
        expect(isV1('RFhFMgI')).toBe(false);
        expect(isV1('')).toBe(false);
    });
});

describe('v1 tamper cases', () => {
    it('fail when the AAD names another KDF', async () => {
        const item = vector(1);
        const downgraded: Envelope = { ...parseV1(item.envelope), kdf: KDF_NONE };
        expect(await code(openV1(subtle, downgraded, fromHex(item.fragment_key_hex), passBytes(item.passphrase)))).toBe('decrypt');
    });

    it('fail for every flipped ciphertext bit', async () => {
        const item = vector(0);
        const envelope = parseV1(item.envelope);
        for (let bit = 0; bit < envelope.ct.length * 8; bit += 1) {
            const ct = new Uint8Array(envelope.ct);
            ct[bit >> 3] = (ct[bit >> 3] ?? 0) ^ (1 << (bit & 7));
            expect(await code(openV1(subtle, { ...envelope, ct }, fromHex(item.fragment_key_hex), null))).toBe('decrypt');
        }
    });

    it('fail for a flipped salt or iv bit', async () => {
        const item = vector(0);
        const envelope = parseV1(item.envelope);
        const salt = new Uint8Array(envelope.salt);
        salt[0] = (salt[0] ?? 0) ^ 1;
        expect(await code(openV1(subtle, { ...envelope, salt }, fromHex(item.fragment_key_hex), null))).toBe('decrypt');
        const iv = new Uint8Array(envelope.iv);
        iv[11] = (iv[11] ?? 0) ^ 0x80;
        expect(await code(openV1(subtle, { ...envelope, iv }, fromHex(item.fragment_key_hex), null))).toBe('decrypt');
    });

    it('fail with a wrong passphrase, a missing passphrase or a wrong key', async () => {
        const item = vector(1);
        const envelope = parseV1(item.envelope);
        const key = fromHex(item.fragment_key_hex);
        expect(await code(openV1(subtle, envelope, key, passBytes('correct horse battery stapler')))).toBe('decrypt');
        expect(await code(openV1(subtle, envelope, key, null))).toBe('passphrase_required');
        expect(await code(openV1(subtle, parseV1(vector(2).envelope), fromHex(vector(0).fragment_key_hex), passBytes(vector(2).passphrase)))).toBe('decrypt');
        expect(await code(openV1(subtle, parseV1(vector(0).envelope), key, null))).toBe('decrypt');
        expect(await code(openV1(subtle, parseV1(vector(0).envelope), new Uint8Array(16), null))).toBe('link');
    }, 30_000);

    it('report invalid UTF-8 inside an authentic envelope as a decryption failure', async () => {
        const item = vector(0);
        const envelope = parseV1(item.envelope);
        const aesKey = await subtle.importKey('raw', fromHex(item.aes_key_hex), 'AES-GCM', false, ['encrypt']);
        const ct = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: envelope.iv, additionalData: new TextEncoder().encode(item.aad), tagLength: 128 }, aesKey, new Uint8Array([0xff, 0xfe, 0x41])));
        expect(await code(openV1(subtle, { ...envelope, ct }, fromHex(item.fragment_key_hex), null))).toBe('decrypt');
    });
});

describe('v1 parsing is canonical', () => {
    const good = '{"v":1,"kdf":"none","salt":"AAAAAAAAAAAAAAAAAAAAAA","iv":"AAAAAAAAAAAAAAAA","ct":"AAAAAAAAAAAAAAAAAAAAAA"}';

    it('accepts the exact serialisation only', () => {
        expect(parseCode(good)).toBe('none');
        const cases: readonly [string, string][] = [
            [good.replace('"v":1', '"v":2'), 'magic'],
            [good.replace('none', 'scrypt'), 'kdf'],
            [good.replace(',"salt"', ', "salt"'), 'field'],
            [good.replace('"ct":"AAAAAAAAAAAAAAAAAAAAAA"', '"ct":"AAAA"'), 'size'],
            [good.replace('AAAAAAAAAAAAAAAAAAAAAA","iv', 'AAAAAAAAAAAAAAAAAAAAAB","iv'), 'encoding'],
            [`${good} `, 'field'],
            [good.replace('"}', '","x":"y"}'), 'encoding'],
            [good.replace('"iv":"AAAAAAAAAAAAAAAA"', '"iv":"AAAA"'), 'field'],
            ['{"v":1,"kdf":"none","salt":"AAAA', 'truncated'],
            ['{RFhFMgI', 'magic'],
            [`{"v":1,"kdf":"none","salt":"${'A'.repeat(V1_ENVELOPE_MAX_BYTES)}"}`, 'too_large'],
            [good.replace('"ct":"AAAAAAAAAAAAAAAAAAAAAA"', `"ct":"${encodeBase64Url(new Uint8Array(15))}"`), 'size'],
            [good.replace('"ct":"AAAAAAAAAAAAAAAAAAAAAA"', '"ct":"AAAAAAAAAAAAAAAAAAAAAA="'), 'encoding'],
        ];
        for (const [text, expected] of cases) {
            expect(parseCode(text), text.slice(0, 80)).toBe(expected);
        }
    });
});
