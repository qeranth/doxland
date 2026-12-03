import { describe, expect, it } from 'vitest';

import vectors from '../../../../docs/vectors/pow.json';
import { isPowScope, parseChallenge } from './pow-challenge';

describe('parseChallenge', () => {
    it('accepts every valid vector and reads scope, bits and expiry', () => {
        for (const vector of vectors.valid) {
            expect(parseChallenge(vector.challenge)).toEqual({ raw: vector.challenge, scope: vector.scope, bits: vector.bits, exp: vector.exp });
        }
    });

    it('rejects malformed challenges', () => {
        const good = vectors.valid[0]?.challenge ?? '';
        const parts = good.split('.');
        const bad = [
            '',
            good.replace('v1.', 'v2.'),
            good.replace('.paste.', '.comment.'),
            good.replace('.16.', '.15.'),
            good.replace('.16.', '.25.'),
            good.replace('.16.', '.016.'),
            [...parts.slice(0, 3), '0793427200', ...parts.slice(4)].join('.'),
            [...parts.slice(0, 4), parts[4]?.slice(1) ?? '', parts[5] ?? ''].join('.'),
            [...parts.slice(0, 5), `${parts[5] ?? ''}A`].join('.'),
            `${good}.extra`,
            [...parts.slice(0, 5), `${parts[5]?.slice(0, -1) ?? ''}/`].join('.'),
            [...parts.slice(0, 4), `${parts[4]?.slice(0, -1) ?? ''}+`, parts[5] ?? ''].join('.'),
            ` ${good}`,
            `${good}\n`,
        ];
        for (const challenge of bad) {
            expect(parseChallenge(challenge)).toBeNull();
        }
    });

    it('knows the scopes', () => {
        expect(isPowScope('paste')).toBe(true);
        expect(isPowScope('report')).toBe(true);
        expect(isPowScope('register')).toBe(true);
        expect(isPowScope('comment')).toBe(false);
    });
});
