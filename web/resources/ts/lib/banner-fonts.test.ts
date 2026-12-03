import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { COVERAGE, FONT_KEYS, FONTS_LOADED, glyphProblem, MAX_COLUMNS, MAX_INPUT_CHARS, parseFonts, renderBanner } from './banner-fonts';

const RAW: unknown = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../data/banner-fonts.json'), 'utf8'));
const HEIGHTS: Readonly<Record<string, number>> = { block: 5, slab: 6, small: 4, thin: 3 };
const INPUTS = ['doxland', 'DOX', 'hello world', 'a', '0123456789', 'rain!', 'night train', 'why?', 'a.b,c:d;e', "it's \"ok\"", 'x-y_z+1=2', '/\\()[]', '#@&*<>', 'ŞEHİR', 'emoji 😀', 'zz', 'Mix3d CaSe', '   padded   ', '12:30', 'q'];

describe('banner fonts', () => {
    it('has the four fonts with their heights and covers the whole set', () => {
        expect(FONTS_LOADED.map((font) => font.key)).toEqual([...FONT_KEYS]);
        for (const font of FONTS_LOADED) {
            expect(font.height, font.key).toBe(HEIGHTS[font.key]);
            expect([...font.glyphs.keys()].sort(), font.key).toEqual([...COVERAGE].sort());
        }
        expect(COVERAGE).toHaveLength(26 + 10 + 1 + 24);
    });

    it('keeps every glyph to the shape rules', () => {
        for (const font of FONTS_LOADED) {
            for (const [char, rows] of font.glyphs) {
                expect(glyphProblem(char, rows, font.height), `${font.key} ${char}`).toBeNull();
                expect(rows.every((row) => /^[\x20-\x7e]+$/.test(row)), `${font.key} ${char}`).toBe(true);
            }
        }
        expect(glyphProblem('A', ['#', '##'], 2)).toBe('width');
        expect(glyphProblem('A', ['# ', '# '], 2)).toBe('trailing');
        expect(glyphProblem('A', ['é', 'é'], 2)).toBe('characters');
        expect(glyphProblem('A', ['#'], 2)).toBe('height');
        expect(glyphProblem('A', ['  ', '  '], 2)).toBe('trailing');
        expect(glyphProblem(' ', [' #', '  '], 2)).toBe('blank');
    });

    it('never repeats a glyph inside a font or across fonts of the same height', () => {
        for (const font of FONTS_LOADED) {
            const seen = new Map<string, string>();
            for (const [char, rows] of font.glyphs) {
                const key = rows.join('\n');
                expect(seen.get(key), `${font.key} ${char}`).toBeUndefined();
                seen.set(key, char);
            }
        }
        for (const a of FONTS_LOADED) {
            for (const b of FONTS_LOADED) {
                if (a === b || a.height !== b.height) {
                    continue;
                }
                const other = new Set([...b.glyphs.values()].map((rows) => rows.join('\n')));
                for (const [char, rows] of a.glyphs) {
                    expect(other.has(rows.join('\n')), `${a.key} ${char}`).toBe(false);
                }
            }
        }
    });

    it('renders deterministically, right-trimmed, with unknown characters as the font\'s question mark', () => {
        const digest = createHash('sha256');
        for (const key of FONT_KEYS) {
            for (const input of INPUTS) {
                const first = renderBanner(input, key);
                expect(renderBanner(input, key), `${key} ${input}`).toEqual(first);
                if (first.kind === 'ok') {
                    expect(first.text.split('\n').every((line) => line === line.trimEnd()), `${key} ${input}`).toBe(true);
                    expect(first.columns).toBeLessThanOrEqual(MAX_COLUMNS);
                    digest.update(`${key}|${input}|${first.text}\n`);
                } else {
                    digest.update(`${key}|${input}|${first.kind}\n`);
                }
            }
        }
        expect(digest.digest('hex')).toBe('0dab9f042d1842340fb8cd3a3ef2f8789203cd2cc01c51c5aa465c7da0a8779f');
        const thin = renderBanner('DOX', 'thin');
        expect(thin).toEqual({ kind: 'ok', text: "|\\  .-. \\ /\n| ) | |  X\n|/  '-' / \\", columns: 11 });
        expect(renderBanner('dox', 'block')).toEqual(renderBanner('DOX', 'block'));
        expect(renderBanner('é', 'small')).toEqual(renderBanner('?', 'small'));
    });

    it('refuses long input and banners wider than 120 columns', () => {
        expect(renderBanner('a'.repeat(MAX_INPUT_CHARS), 'small').kind).toBe('ok');
        expect(renderBanner('a'.repeat(MAX_INPUT_CHARS + 1), 'small').kind).toBe('too_long');
        expect(renderBanner('wide letters', 'slab').kind).toBe('too_wide');
        expect(renderBanner('   ', 'block').kind).toBe('empty');
        expect(renderBanner('x', 'figlet').kind).toBe('empty');
    });

    it('drops a font that breaks a rule instead of rendering it', () => {
        const fonts = JSON.parse(JSON.stringify(RAW)) as { fonts: { key: string; glyphs: Record<string, string[]> }[] };
        const block = fonts.fonts[0];
        if (block === undefined) {
            throw new Error('no font');
        }
        block.glyphs['A'] = ['#####', '#   #'];
        expect(parseFonts(fonts).map((font) => font.key)).toEqual(['slab', 'small', 'thin']);
        expect(parseFonts({ version: 2, fonts: [] })).toEqual([]);
        expect(parseFonts(null)).toEqual([]);
    });
});
