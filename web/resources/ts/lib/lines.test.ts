import { describe, expect, it } from 'vitest';

import { splitLines } from './lines';

describe('splitLines', () => {
    it('splits like the core highlighter', () => {
        expect(splitLines('')).toEqual([]);
        expect(splitLines('one')).toEqual(['one']);
        expect(splitLines('one\n')).toEqual(['one']);
        expect(splitLines('one\ntwo')).toEqual(['one', 'two']);
        expect(splitLines('one\r\ntwo\r\n')).toEqual(['one', 'two']);
        expect(splitLines('\n')).toEqual(['']);
        expect(splitLines('a\n\nb\n\n')).toEqual(['a', '', 'b', '']);
        expect(splitLines('keep\r\r\n')).toEqual(['keep\r']);
        expect(splitLines('\ttab')).toEqual(['\ttab']);
    });

    it('produces as many lines as the SPEC line count', () => {
        const cases: readonly (readonly [string, number])[] = [
            ['', 0],
            ['x', 1],
            ['x\n', 1],
            ['x\ny', 2],
            ['\n\n\n', 3],
            ['a\r\nb', 2],
            ['a\nb\n', 2],
        ];
        for (const [text, lines] of cases) {
            expect(splitLines(text).length).toBe(lines);
        }
    });
});
