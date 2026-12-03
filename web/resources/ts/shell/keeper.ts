import { DM_WORKER, E2E_WORKER } from 'virtual:doxland-client-assets';

import { runDm, type DmEnvironment } from '../lib/dm-client';
import type { DmVault } from '../lib/dm-protocol';
import { cryptoAvailable, pinnedWorkerFactory } from '../lib/e2e-client';
import { browserFetch } from '../lib/http';
import { csrfToken, readIsland, type Me } from '../lib/islands';
import { openKeyring } from '../lib/keyring';
import { currentSession, indexedStore } from '../lib/keyring-store';

export const KEEPER_EVERY_MS = 600_000;
export const KEEPER_RUN_MS = 30_000;
const CHECK_MS = 60_000;
const IDLE_TIMEOUT_MS = 3_000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const MARKER = /^[A-Za-z0-9_-]{43}$/;

export interface KeeperIdentity {
    readonly user: string;
    readonly marker: string;
}

function meta(doc: Document, name: string): string {
    const node = doc.querySelector(`meta[name="${name}"]`);
    return node instanceof HTMLMetaElement ? node.content : '';
}

export function keeperIdentity(doc: Document): KeeperIdentity | null {
    const island = readIsland('doxland-keyring');
    const islandUser: unknown = typeof island === 'object' && island !== null ? Reflect.get(island, 'user') : null;
    const user = meta(doc, 'doxland-user') || (typeof islandUser === 'string' ? islandUser : '');
    const marker = meta(doc, 'doxland-session');
    return UUID.test(user) && MARKER.test(marker) ? { user, marker } : null;
}

function whenIdle(run: () => void): void {
    const idle: unknown = Reflect.get(globalThis, 'requestIdleCallback');
    if (typeof idle === 'function') {
        Reflect.apply(idle, globalThis, [run, { timeout: IDLE_TIMEOUT_MS }]);
    } else {
        setTimeout(run, IDLE_TIMEOUT_MS / 2);
    }
}

export class Keeper {
    private running = false;
    private last = Number.NEGATIVE_INFINITY;

    constructor(
        private readonly env: DmEnvironment,
        private readonly unlocked: () => Promise<boolean>,
        private readonly now: () => number = () => Date.now(),
    ) {}

    async run(force: boolean): Promise<boolean> {
        if (this.running || (!force && this.now() - this.last < KEEPER_EVERY_MS)) {
            return false;
        }
        this.running = true;
        try {
            if (!(await this.unlocked())) {
                return false;
            }
            this.last = this.now();
            const result = await runDm(this.env, { kind: 'keep' }, KEEPER_RUN_MS, 'shell');
            return result.kind === 'ready' && result.device !== null;
        } catch {
            return false;
        } finally {
            this.running = false;
        }
    }
}

export function startKeeper(doc: Document, me: Me): Keeper | null {
    const dm = DM_WORKER;
    const identity = keeperIdentity(doc);
    if (dm === null || identity === null || !cryptoAvailable() || typeof indexedDB !== 'object') {
        return null;
    }
    const vault = (): DmVault => ({ user: identity.user, marker: identity.marker, now: Date.now() });
    const env: DmEnvironment = { factory: pinnedWorkerFactory(dm, 'doxland-dm'), fetcher: browserFetch, csrf: csrfToken, vault, me: me.username };
    const keeper = new Keeper(env, async () => {
        try {
            const store = indexedStore(indexedDB);
            if ((await currentSession(store, identity.marker, identity.user, Date.now())) !== null) {
                return true;
            }
            const pending = await store.get('pending');
            if (pending === null || pending.expires <= Date.now()) {
                return false;
            }
            return await openKeyring(pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e'), { user: identity.user, marker: identity.marker, wrap: null }, null);
        } catch {
            return false;
        }
    });
    whenIdle(() => {
        void keeper.run(true);
    });
    setInterval(() => {
        if (doc.visibilityState === 'visible') {
            void keeper.run(false);
        }
    }, CHECK_MS);
    doc.addEventListener('doxland:keyring-unlocked', () => {
        void keeper.run(true);
    });
    return keeper;
}
