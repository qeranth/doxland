import { describe, expect, it, vi } from 'vitest';

import type { DmEnvironment } from '../lib/dm-client';
import { Keeper, KEEPER_EVERY_MS } from './keeper';

function environment(): { readonly env: DmEnvironment; readonly started: () => number } {
    let count = 0;
    const env: DmEnvironment = {
        factory: () => {
            count += 1;
            return Promise.reject(new Error('no worker'));
        },
        fetcher: vi.fn(),
        csrf: () => null,
        vault: () => ({ user: '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b', marker: 'Q'.repeat(43), now: 1 }),
        me: 'ayla_dev',
    };
    return { env, started: () => count };
}

describe('device keeper', () => {
    it('tries again on the next check while the keyring is still locked, then keeps its ten minute pace', async () => {
        let now = 1_000_000;
        let unlocked = false;
        const { env, started } = environment();
        const keeper = new Keeper(env, () => Promise.resolve(unlocked), () => now);
        expect(await keeper.run(true)).toBe(false);
        expect(started()).toBe(0);
        now += 60_000;
        unlocked = true;
        await keeper.run(false);
        expect(started()).toBe(1);
        now += 60_000;
        await keeper.run(false);
        expect(started()).toBe(1);
        now += KEEPER_EVERY_MS;
        await keeper.run(false);
        expect(started()).toBe(2);
    });
});
