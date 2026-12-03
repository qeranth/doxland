import { afterEach, describe, expect, it } from 'vitest';

import { forgetLink, formatFragment, linkFragment, MAX_FRAGMENT_CHARS, parseFragment, rememberLink, secretItem } from './fragment';

const KEY = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const PIN = 'qq3xTVQndg992FjDceNV13t4K3UI_nAMG-MBuStfgT0';
const ANCHOR = 'Rt8LRXQPiH-B32Qqii67eg';

afterEach(() => {
    forgetLink();
});

describe('parseFragment', () => {
    it('reads a single line anchor', () => {
        expect(parseFragment('#L12')).toEqual({ secret: [], lines: { start: 12, end: 12 }, hide: false });
    });

    it('reads a range and orders it', () => {
        expect(parseFragment('#L20-L12')).toEqual({ secret: [], lines: { start: 12, end: 20 }, hide: false });
    });

    it('keeps v1 and v2 secret items verbatim and in order', () => {
        expect(parseFragment(`#k=${KEY}&L3-L4`)).toEqual({ secret: [`k=${KEY}`], lines: { start: 3, end: 4 }, hide: false });
        expect(parseFragment(`#L1&k2=${KEY}&h2=${PIN}&hide`)).toEqual({ secret: [`k2=${KEY}`, `h2=${PIN}`], lines: { start: 1, end: 1 }, hide: true });
        expect(parseFragment(`p2=${ANCHOR}`).secret).toEqual([`p2=${ANCHOR}`]);
    });

    it('drops malformed items and anchors', () => {
        expect(parseFragment('#k=short&L0&L1-L&k2=&p2=x&h2')).toEqual({ secret: [], lines: null, hide: false });
        expect(parseFragment(`#k2=${KEY}A&p2=${ANCHOR}A&k2=${KEY.replace('A', '+')}`).secret).toEqual([]);
    });

    it('round-trips through formatFragment', () => {
        const fragment = { secret: [`k2=${KEY}`, `h2=${PIN}`], lines: { start: 7, end: 9 }, hide: true };
        expect(formatFragment(fragment)).toBe(`#k2=${KEY}&h2=${PIN}&L7-L9&hide`);
        expect(parseFragment(formatFragment(fragment))).toEqual(fragment);
        expect(formatFragment({ secret: [], lines: null, hide: false })).toBe('');
    });

    it('ignores oversized fragments and extra parts', () => {
        expect(parseFragment(`#k=${KEY}&L3&${'x'.repeat(MAX_FRAGMENT_CHARS)}`)).toEqual({ secret: [], lines: null, hide: false });
        expect(parseFragment(`#${'a&'.repeat(16)}L4`)).toEqual({ secret: [], lines: null, hide: false });
        expect(parseFragment(`#a&b&L4&k=${KEY}`)).toEqual({ secret: [`k=${KEY}`], lines: { start: 4, end: 4 }, hide: false });
    });

    it('names the secret item without the pin', () => {
        expect(secretItem(parseFragment(`#h2=${PIN}&k2=${KEY}`))).toBe(`k2=${KEY}`);
        expect(secretItem(parseFragment(`#h2=${PIN}`))).toBeNull();
    });
});

describe('the in-memory link', () => {
    it('remembers only fragments that carry a secret', () => {
        rememberLink('#L4');
        expect(linkFragment()).toBe('');
        rememberLink(`#k2=${KEY}&L4`);
        expect(linkFragment()).toBe(`k2=${KEY}&L4`);
        rememberLink('#L9');
        expect(linkFragment()).toBe(`k2=${KEY}&L4`);
        forgetLink();
        expect(linkFragment()).toBe('');
    });
});
