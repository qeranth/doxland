import { describe, expect, it } from 'vitest';

import vectors from '../../../../docs/vectors/qr.json';
import { encodeQr, MAX_TEXT_BYTES, qrAscii, qrSvg, qrUnicode, QUIET_ZONE, reedSolomon } from './qr';

describe('qr encoder', () => {
    it('reproduces every committed matrix, version and mask', () => {
        expect(vectors.ecc).toBe('M');
        expect(vectors.quiet_zone).toBe(QUIET_ZONE);
        expect(vectors.cases.length).toBeGreaterThanOrEqual(16);
        const versions = new Set<number>();
        for (const item of vectors.cases) {
            const code = encodeQr(item.text);
            expect(code.version, item.text).toBe(item.version);
            expect(code.mask, item.text).toBe(item.mask);
            expect(code.rows, item.text).toEqual(item.matrix);
            versions.add(code.version);
        }
        expect(Math.min(...versions)).toBe(1);
        expect(Math.max(...versions)).toBeGreaterThanOrEqual(10);
    });

    it('computes Reed-Solomon codewords of the standard generator', () => {
        expect(reedSolomon([32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17], 10)).toEqual([196, 35, 39, 119, 235, 215, 231, 226, 93, 23]);
    });

    it('refuses text that is not a printable ASCII http(s) URL', () => {
        for (const text of ['', 'ftp://x', 'https://x y', 'https://exämple.test', `https://x.test/${'a'.repeat(MAX_TEXT_BYTES)}`, 'javascript:alert(1)']) {
            expect(() => encodeQr(text), text).toThrow(RangeError);
        }
    });

    it('renders half blocks, ASCII and SVG with the quiet zone', () => {
        const item = vectors.cases[0];
        if (item === undefined) {
            throw new Error('no vector');
        }
        const code = encodeQr(item.text);
        const width = code.size + 2 * QUIET_ZONE;
        const unicode = qrUnicode(code).split('\n');
        expect(unicode.length).toBe(Math.ceil(width / 2));
        expect(unicode.every((line) => [...line].length === width && /^[ ▀▄█]+$/.test(line))).toBe(true);
        expect(unicode[0]?.trim()).toBe('');
        const ascii = qrAscii(code).split('\n');
        expect(ascii.length).toBe(width);
        expect(ascii.every((line) => line.length === 2 * width && /^(?:##|  )+$/.test(line))).toBe(true);
        for (let y = 0; y < code.size; y += 1) {
            for (let x = 0; x < code.size; x += 1) {
                expect(ascii[y + QUIET_ZONE]?.slice(2 * (x + QUIET_ZONE), 2 * (x + QUIET_ZONE) + 2)).toBe(code.rows[y]?.[x] === '1' ? '##' : '  ');
            }
        }
        const svg = qrSvg(code);
        expect(svg.startsWith(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${width}" width="${8 * width}" height="${8 * width}" shape-rendering="crispEdges"><rect width="${width}" height="${width}" fill="#fff"/><path fill="#000" d="M${QUIET_ZONE} ${QUIET_ZONE}h7v1h-7z`)).toBe(true);
        expect(svg).not.toMatch(/<script|style=|on[a-z]+=/i);
        const runs = [...svg.matchAll(/M(\d+) (\d+)h(\d+)v1h-(\d+)z/g)];
        const dark = runs.reduce((sum, run) => sum + Number(run[3]), 0);
        expect(dark).toBe(code.rows.join('').split('').filter((bit) => bit === '1').length);
    });
});
