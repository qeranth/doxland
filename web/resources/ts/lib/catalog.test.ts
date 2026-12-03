import { describe, expect, it } from 'vitest';

import { messages } from '../test/catalog';
import { PLURAL_KEYS, TEXT_KEYS } from './i18n';

describe('client catalogue', () => {
    for (const locale of ['en', 'tr'] as const) {
        it(`has every key the client reads in ${locale}`, () => {
            const catalog = messages(locale);
            for (const key of TEXT_KEYS) {
                expect(typeof catalog[key], key).toBe('string');
            }
            for (const key of PLURAL_KEYS) {
                const forms = catalog[key];
                expect(typeof forms, key).toBe('object');
                expect(Object.keys(forms ?? {}).sort(), key).toEqual(['one', 'other']);
            }
        });

        it(`has no key the client never reads in ${locale}`, () => {
            const known = new Set<string>([...TEXT_KEYS, ...PLURAL_KEYS]);
            expect(Object.keys(messages(locale)).filter((key) => !known.has(key))).toEqual([]);
        });
    }
});
