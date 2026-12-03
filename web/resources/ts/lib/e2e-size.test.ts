import { beforeAll, describe, expect, it } from 'vitest';

import { body_len_for } from '../../wasm/e2e/doxland_e2e.js';
import { loadE2eWasm, loadVectors } from '../test/vectors';
import { E2eFailure } from './e2e-codes';
import { armoredChars, base64UrlChars, bodyLength, envelopeBytes, FORMAT_CONTENT_MAX_BYTES, maxPlaintextBytes, padme, SITE_ARMOR_MAX_CHARS, SITE_CONTENT_MAX_BYTES } from './e2e-size';
import { freshRandom, MODE_KEY, sealFirst } from './e2e-v2';

const { main, large } = loadVectors();

const TIERS = [
    { tier: 'guest', cap: 524_288, plaintext: 385_024 },
    { tier: 'user', cap: 1_048_576, plaintext: 770_048 },
    { tier: 'rich', cap: 1_572_864, plaintext: 1_146_880 },
    { tier: 'elite', cap: 2_097_152, plaintext: 1_540_096 },
] as const;

beforeAll(() => {
    loadE2eWasm();
});

async function sealedLength(bytes: number): Promise<number> {
    const sealed = await sealFirst(crypto.subtle, { content: 'a'.repeat(bytes), title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, { mode: MODE_KEY, passphrase: null, cost: null }, freshRandom);
    return sealed.armored.length;
}

describe('E2E v2 sizing', () => {
    it('pads exactly like the reference vectors and the WebAssembly module', () => {
        for (const [length, padded] of main.sizes.body_len_from_content_len) {
            expect(bodyLength(length), String(length)).toBe(padded);
        }
        for (const [length, padded] of main.sizes.padme) {
            expect(padme(length), String(length)).toBe(padded);
        }
        for (let length = 0; length <= FORMAT_CONTENT_MAX_BYTES; length += 4093) {
            expect(bodyLength(length), String(length)).toBe(body_len_for(length));
        }
        expect(padme(0)).toBe(0);
        expect(padme(1)).toBe(1);
        expect(() => bodyLength(FORMAT_CONTENT_MAX_BYTES + 1)).toThrow(RangeError);
        expect(() => bodyLength(-1)).toThrow(RangeError);
        expect(() => bodyLength(1.5)).toThrow(RangeError);
    });

    it('predicts the envelope and armor length of every positive vector', () => {
        for (const item of main.pastes) {
            const bytes = item.expected.content_len;
            expect(bodyLength(bytes), item.name).toBe(item.intermediate.body_len);
            expect(envelopeBytes(bytes), item.name).toBe(item.envelope_len);
            const armored = item.armored ?? (item.armored_in === undefined ? undefined : large.armored[item.name]);
            if (armored !== undefined) {
                expect(armoredChars(bytes), item.name).toBe(armored.length);
            }
        }
        expect([0, 1, 2, 3, 4, 5, 6].map(base64UrlChars)).toEqual([0, 2, 3, 4, 6, 7, 8]);
    });

    it('derives the site constant from the site armor cap', () => {
        expect(SITE_CONTENT_MAX_BYTES).toBe(main.constants.site_content_max_bytes);
        expect(SITE_ARMOR_MAX_CHARS).toBe(main.constants.site_armor_max_chars);
        expect(maxPlaintextBytes(SITE_ARMOR_MAX_CHARS)).toBe(SITE_CONTENT_MAX_BYTES);
        expect(armoredChars(1_572_864)).toBe(2_098_710);
    });

    it('bounds the plaintext of every tier by its stored byte cap', () => {
        for (const { tier, cap, plaintext } of TIERS) {
            expect(maxPlaintextBytes(cap), tier).toBe(plaintext);
            expect(armoredChars(plaintext), tier).toBeLessThanOrEqual(cap);
            expect(armoredChars(plaintext + 1), tier).toBeGreaterThan(cap);
            expect(maxPlaintextBytes(armoredChars(plaintext)), tier).toBe(plaintext);
            expect(maxPlaintextBytes(armoredChars(plaintext) - 1), tier).toBeLessThan(plaintext);
        }
    });

    it('fails closed on caps that hold nothing and clamps caps above the site limit', () => {
        expect(maxPlaintextBytes(0)).toBe(0);
        expect(maxPlaintextBytes(armoredChars(0) - 1)).toBe(0);
        expect(maxPlaintextBytes(armoredChars(0))).toBe(4096);
        expect(maxPlaintextBytes(-5)).toBe(0);
        expect(maxPlaintextBytes(Number.NaN)).toBe(0);
        expect(maxPlaintextBytes(1.5e6 + 0.5)).toBe(0);
        expect(maxPlaintextBytes(Number.MAX_SAFE_INTEGER)).toBe(SITE_CONTENT_MAX_BYTES);
        expect(maxPlaintextBytes(10_000_000)).toBe(SITE_CONTENT_MAX_BYTES);
    });

    it('matches real envelopes sealed at the guest and user bounds', async () => {
        for (const { tier, cap, plaintext } of TIERS.slice(0, 2)) {
            const fits = await sealedLength(plaintext);
            expect(fits, tier).toBe(armoredChars(plaintext));
            expect(fits, tier).toBeLessThanOrEqual(cap);
            const over = await sealedLength(plaintext + 1);
            expect(over, tier).toBe(armoredChars(plaintext + 1));
            expect(over, tier).toBeGreaterThan(cap);
        }
    }, 120_000);

    it('agrees with the sealer that one byte above the elite bound is refused', async () => {
        expect(await sealedLength(SITE_CONTENT_MAX_BYTES)).toBe(armoredChars(SITE_CONTENT_MAX_BYTES));
        await expect(sealedLength(SITE_CONTENT_MAX_BYTES + 1)).rejects.toBeInstanceOf(E2eFailure);
    }, 120_000);
});
