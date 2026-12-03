import { describe, expect, it } from 'vitest';

import { counterText, utf8Length } from './counter';

describe('utf8Length', () => {
    it('agrees with TextEncoder, including astral and lone surrogates', () => {
        const samples = ['', 'a', 'é', 'ş', '€', '✓', '😀', 'a😀b', '\ud800', '\udc00', '\ud800x', 'x\udfff', 'gizli içerik — ünicode ✓\n', '\u0000\u007f\u0080\u07ff\u0800\uffff'];
        for (const sample of samples) {
            expect(utf8Length(sample)).toBe(new TextEncoder().encode(sample).length);
        }
    });

    it('agrees with TextEncoder on random strings', () => {
        for (let round = 0; round < 200; round += 1) {
            const units = crypto.getRandomValues(new Uint16Array(64));
            const text = String.fromCharCode(...units);
            expect(utf8Length(text)).toBe(new TextEncoder().encode(text).length);
        }
    });
});

describe('counterText', () => {
    it('says nothing below 80 % of the cap, then what is left, then how far over', () => {
        expect(counterText(0, 1000)).toBe('');
        expect(counterText(799, 1000)).toBe('');
        expect(counterText(800, 1000)).toBe('200 left');
        expect(counterText(999, 1000)).toBe('1 left');
        expect(counterText(1000, 1000)).toBe('0 left');
        expect(counterText(1001, 1000)).toBe('[!] 1 too many');
        expect(counterText(3500, 1000)).toBe('[!] 2,500 too many');
    });
});
