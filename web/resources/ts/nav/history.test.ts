import { describe, expect, it } from 'vitest';

import { cacheKey, MemoryCache, newKey, readEntry } from './history';
import { parseEnvelope } from './protocol';
import { envelopeObject } from '../test/nav';

const parts = { path: '/browse', lang: 'en', session: 'guest', assets: 'a'.repeat(64) };

function envelope(pageClass: string, status = 200) {
    const value = envelopeObject({ status, page: { modules: [], class: pageClass, tabs: null, focus: null } });
    const parsed = parseEnvelope(JSON.stringify(value));
    if (parsed === null) {
        throw new Error('fixture');
    }
    return { text: JSON.stringify(value), parsed };
}

describe('history entries', () => {
    it('reads only the exact engine state', () => {
        expect(readEntry({ dx: 1, k: '0a1b2c3d', i: 4 })).toEqual({ dx: 1, k: '0a1b2c3d', i: 4 });
        for (const bad of [null, { dx: 1, k: '0a1b2c3d' }, { dx: 2, k: '0a1b2c3d', i: 0 }, { dx: 1, k: 'xyz', i: 0 }, { dx: 1, k: '0a1b2c3d', i: -1 }, { dx: 1, k: '0a1b2c3d', i: 0, url: '/p#k2=x' }]) {
            expect(readEntry(bad)).toBeNull();
        }
        expect(newKey((bytes) => bytes.fill(171))).toBe('abababab');
    });
});

describe('the memory cache', () => {
    it('keeps public and private pages only, as server text, for 16 entries and 5 minutes', () => {
        let now = 0;
        const cache = new MemoryCache(() => now);
        for (const pageClass of ['protected', 'secret']) {
            const { text, parsed } = envelope(pageClass);
            cache.put(parts, text, parsed);
            expect(cache.get(parts)).toBeNull();
        }
        const failed = envelope('public', 404);
        cache.put(parts, failed.text, failed.parsed);
        expect(cache.size()).toBe(0);
        const { text, parsed } = envelope('private');
        cache.put(parts, text, parsed);
        expect(cache.get(parts)).toBe(text);
        expect(cache.get({ ...parts, session: 'B'.repeat(22) })).toBeNull();
        now = 5 * 60_000 + 1;
        expect(cache.get(parts)).toBeNull();
        for (let index = 0; index < 20; index += 1) {
            cache.put({ ...parts, path: `/u/user${String(index)}` }, text, parsed);
        }
        expect(cache.size()).toBe(16);
        expect(cache.get({ ...parts, path: '/u/user0' })).toBeNull();
        expect(cache.get({ ...parts, path: '/u/user19' })).toBe(text);
        cache.clear();
        expect(cache.size()).toBe(0);
        expect(cacheKey(parts)).not.toContain('#');
    });
});
