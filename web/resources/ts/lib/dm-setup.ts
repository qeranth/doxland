import type { WorkerFactory } from './e2e-client';
import type { DmEnvironment } from './dm-client';
import { browserFetch } from './http';
import { csrfToken, readMe } from './islands';
import { readKeyring, vaultOf } from './keyring';

export function dmEnvironment(factory: WorkerFactory): DmEnvironment | null {
    const page = readKeyring();
    const me = readMe();
    if (page === null || me === null) {
        return null;
    }
    return { factory, fetcher: browserFetch, csrf: csrfToken, vault: () => vaultOf(page), me: me.username };
}
