import { describe, expect, it } from 'vitest';

import { decodeBase64Url, encodeBase64Url } from './base64url';

function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
}

describe('base64url', () => {
    it('matches RFC 4648 test vectors without padding', () => {
        const cases: [string, string][] = [
            ['', ''],
            ['f', 'Zg'],
            ['fo', 'Zm8'],
            ['foo', 'Zm9v'],
            ['foob', 'Zm9vYg'],
            ['fooba', 'Zm9vYmE'],
            ['foobar', 'Zm9vYmFy'],
        ];
        for (const [plain, encoded] of cases) {
            expect(encodeBase64Url(new TextEncoder().encode(plain))).toBe(encoded);
            expect(new TextDecoder().decode(decodeBase64Url(encoded) ?? new Uint8Array([0xff]))).toBe(plain);
        }
    });

    it('uses the URL-safe alphabet', () => {
        expect(encodeBase64Url(new Uint8Array([0xfb, 0xff, 0xbf]))).toBe('-_-_');
        expect(hex(decodeBase64Url('-_-_') ?? new Uint8Array())).toBe('fbffbf');
    });

    it('round-trips random data of every length up to 80 bytes', () => {
        for (let length = 0; length <= 80; length += 1) {
            const bytes = crypto.getRandomValues(new Uint8Array(length));
            const encoded = encodeBase64Url(bytes);
            expect(encoded).toMatch(/^[A-Za-z0-9_-]*$/);
            expect(hex(decodeBase64Url(encoded) ?? new Uint8Array([1]))).toBe(hex(bytes));
        }
    });

    it('rejects padding, the standard alphabet, whitespace and impossible lengths', () => {
        for (const bad of ['Zg==', 'Zm9v+A', 'Zm9v/A', 'Zm 9v', 'Z', 'Zm9vY', 'éAAA', 'AAA\n']) {
            expect(decodeBase64Url(bad)).toBeNull();
        }
    });

    it('rejects non-canonical trailing bits', () => {
        expect(decodeBase64Url('Zh')).toBeNull();
        expect(decodeBase64Url('Zm9')).toBeNull();
        expect(decodeBase64Url('Zm8')).not.toBeNull();
        expect(decodeBase64Url('Zm-')).toBeNull();
    });
});
