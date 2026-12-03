import { describe, expect, it } from 'vitest';

import { PrefixHasher, sha256 } from './sha256';

function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

async function reference(data: Uint8Array<ArrayBuffer>): Promise<string> {
    return hex(new Uint8Array(await crypto.subtle.digest('SHA-256', data)));
}

function concat(a: Uint8Array, b: Uint8Array): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(a.length + b.length);
    out.set(a);
    out.set(b, a.length);
    return out;
}

describe('sha256', () => {
    it('matches the FIPS 180-4 examples', () => {
        const enc = new TextEncoder();
        expect(hex(sha256(enc.encode('')))).toBe('e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855');
        expect(hex(sha256(enc.encode('abc')))).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
        expect(hex(sha256(enc.encode('abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq')))).toBe(
            '248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1',
        );
    });

    it('matches WebCrypto for every message length from 0 to 300 bytes', async () => {
        for (let length = 0; length <= 300; length += 1) {
            const data = crypto.getRandomValues(new Uint8Array(length));
            expect(hex(sha256(data))).toBe(await reference(data));
        }
    });

    it('hashes prefix and suffix combinations through the midstate', async () => {
        for (const prefixLength of [0, 1, 55, 56, 63, 64, 65, 89, 92, 127, 128, 200]) {
            const prefix = crypto.getRandomValues(new Uint8Array(prefixLength));
            const hasher = new PrefixHasher(prefix);
            for (const suffixLength of [0, 1, 7, 8, 9, 20, 55, 64, 119, 150]) {
                const suffix = crypto.getRandomValues(new Uint8Array(suffixLength));
                const expected = await reference(concat(prefix, suffix));
                expect(hex(hasher.digest(suffix, suffixLength))).toBe(expected);
                if (suffixLength <= hasher.maxSuffixLength) {
                    expect(hasher.firstWord(suffix, suffixLength).toString(16).padStart(8, '0')).toBe(expected.slice(0, 8));
                }
            }
        }
    });

    it('only reads the requested part of a reused suffix buffer', async () => {
        const prefix = new TextEncoder().encode('v1.paste.16.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTdVUo_iq8gQ4DiAv_ghedU2aKGnatackXikZSs_Mg:');
        const hasher = new PrefixHasher(prefix);
        const buffer = new TextEncoder().encode('11376999999');
        const digest = hasher.digest(buffer, 5);
        expect(hex(digest)).toBe('00000f56012b96bf5a2741a4d68d6057c4d7a1a91aca0caaae1d78cf5e0f5050');
        expect(hasher.firstWord(buffer, 5)).toBe(0x00000f56);
    });
});
