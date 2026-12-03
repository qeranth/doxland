import FONTS from '../../data/banner-fonts.json';

export const FONT_KEYS = ['block', 'slab', 'small', 'thin'] as const;
export type FontKey = (typeof FONT_KEYS)[number];

export interface Font {
    readonly key: FontKey;
    readonly height: number;
    readonly glyphs: ReadonlyMap<string, readonly string[]>;
}

export type BannerResult = { readonly kind: 'ok'; readonly text: string; readonly columns: number } | { readonly kind: 'empty' } | { readonly kind: 'too_long' } | { readonly kind: 'too_wide' };

export const COVERAGE = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 ', ...'!?.,:;\'"-_+=/\\()[]#@&*<>'];
export const MAX_INPUT_CHARS = 24;
export const MAX_COLUMNS = 120;
const PRINTABLE = /^[\x20-\x7e]*$/;
const MAX_HEIGHT = 8;
const MAX_GLYPH_WIDTH = 16;

function isFontKey(value: unknown): value is FontKey {
    return typeof value === 'string' && (FONT_KEYS as readonly string[]).includes(value);
}

export function glyphProblem(char: string, rows: unknown, height: number): string | null {
    if (!Array.isArray(rows) || rows.length !== height) {
        return 'height';
    }
    if (!rows.every((row): row is string => typeof row === 'string' && PRINTABLE.test(row))) {
        return 'characters';
    }
    const width = rows[0]?.length ?? 0;
    if (width === 0 || width > MAX_GLYPH_WIDTH || rows.some((row) => row.length !== width)) {
        return 'width';
    }
    if (char !== ' ' && rows.every((row) => row.endsWith(' '))) {
        return 'trailing';
    }
    if (char === ' ' ? rows.some((row) => row.trim() !== '') : rows.every((row) => row.trim() === '')) {
        return 'blank';
    }
    return null;
}

export function parseFonts(data: unknown): Font[] {
    if (typeof data !== 'object' || data === null || Reflect.get(data, 'version') !== 1) {
        return [];
    }
    const list: unknown = Reflect.get(data, 'fonts');
    if (!Array.isArray(list)) {
        return [];
    }
    const out: Font[] = [];
    for (const item of list) {
        if (typeof item !== 'object' || item === null) {
            continue;
        }
        const key: unknown = Reflect.get(item, 'key');
        const height: unknown = Reflect.get(item, 'height');
        const glyphs: unknown = Reflect.get(item, 'glyphs');
        if (!isFontKey(key) || typeof height !== 'number' || !Number.isInteger(height) || height < 1 || height > MAX_HEIGHT || typeof glyphs !== 'object' || glyphs === null) {
            continue;
        }
        const map = new Map<string, readonly string[]>();
        for (const char of COVERAGE) {
            const rows: unknown = Reflect.get(glyphs, char);
            if (glyphProblem(char, rows, height) !== null || !Array.isArray(rows)) {
                break;
            }
            map.set(char, rows.map(String));
        }
        if (map.size === COVERAGE.length) {
            out.push({ key, height, glyphs: map });
        }
    }
    return out;
}

export const FONTS_LOADED: readonly Font[] = parseFonts(FONTS);

export function fontOf(key: string): Font | null {
    return FONTS_LOADED.find((font) => font.key === key) ?? null;
}

function glyphFor(font: Font, char: string): readonly string[] {
    const upper = char >= 'a' && char <= 'z' ? char.toUpperCase() : char;
    return font.glyphs.get(upper) ?? font.glyphs.get('?') ?? [];
}

export function renderBanner(words: string, key: string): BannerResult {
    const font = fontOf(key);
    const chars = [...words.trim()];
    if (font === null || chars.length === 0) {
        return { kind: 'empty' };
    }
    if (chars.length > MAX_INPUT_CHARS) {
        return { kind: 'too_long' };
    }
    const rows: string[] = [];
    for (let row = 0; row < font.height; row += 1) {
        rows.push(chars.map((char) => glyphFor(font, char)[row] ?? '').join(' ').trimEnd());
    }
    const columns = Math.max(...rows.map((row) => row.length));
    if (columns > MAX_COLUMNS) {
        return { kind: 'too_wide' };
    }
    return { kind: 'ok', text: rows.join('\n'), columns };
}
