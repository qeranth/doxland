import { DM_WORKER, E2E_WORKER, INTEL_WORKER, MEDIA_WORKER } from 'virtual:doxland-client-assets';

import { endPageTasks } from './page-tasks';
import { pinnedWorkerFactory } from './e2e-client';
import { bindEncryptedComments } from './e2e-comments';
import { fetchPinned } from './e2e-pinned';
import { nowSeconds } from './e2e-ui';
import { bindEncryptedView, pastePath, type EncryptedView } from './e2e-view';
import { currentFragment } from './fragment';
import { browserFetch } from './http';
import { readIsland } from './islands';
import { keyringAccess, openKeyring, readEntry, readKeyring } from './keyring';
import { bindReadback, readVaultIsland } from './keyring-readback';
import type { PhotoPageHandle } from './photo-view';

export interface EncryptedPaste {
    destroy(): void;
}

export interface EncryptedPasteHost {
    readonly signal: AbortSignal;
    readonly photos: (load: (module: typeof import('./photo-view')) => PhotoPageHandle | null) => Promise<PhotoPageHandle | null>;
    readonly crew: () => Promise<typeof import('./crew-client')>;
    readonly navigate: (url: string) => void;
}

export function openEncryptedPaste(host: EncryptedPasteHost): EncryptedPaste {
    const e2e = pinnedWorkerFactory(E2E_WORKER, 'doxland-e2e');
    const page = readKeyring();
    const entry = readEntry(readIsland('doxland-vault'));
    const vaultIsland = readVaultIsland();
    const keepKeys = document.querySelector('form[data-e2e-comment-form]') !== null || vaultIsland !== null || document.getElementById('doxland-photos') !== null;
    const keyring = page === null ? null : keyringAccess(document, e2e, page, entry);
    let view: EncryptedView | null = null;
    let photos: PhotoPageHandle | null = null;
    const bindView = (): void => {
        if (host.signal.aborted) {
            return;
        }
        view = bindEncryptedView({ worker: e2e, intel: pinnedWorkerFactory(INTEL_WORKER, 'doxland-intel'), now: nowSeconds, fetchPinned: (id, pin) => fetchPinned(id, pin), keepKeys, keyring, signal: host.signal });
        const opened = view;
        if (opened !== null) {
            bindEncryptedComments(document, opened, e2e);
            bindReadback(document, { view: opened, worker: e2e, page, island: vaultIsland, fetcher: browserFetch });
        }
        if (document.getElementById('doxland-photos') === null) {
            return;
        }
        const media = pinnedWorkerFactory(MEDIA_WORKER, 'doxland-media');
        void host
            .photos((module) => module.bindPhotoPage(document, { e2e, media, opened: opened === null ? null : (listener) => opened.onOpened(listener), pasteId: pastePath(location.pathname)?.id ?? '', navigate: host.navigate }))
            .then((handle) => {
                photos = handle;
                if (handle === null || opened === null) {
                    return;
                }
                void opened.settled().then(() => {
                    if (!host.signal.aborted && opened.session() === null && (opened.state() === 'no_key' || opened.state() === 'needs_passphrase')) {
                        handle.lock();
                    }
                });
            });
    };
    const crewOpen = async (unlocked: boolean): Promise<void> => {
        const dm = DM_WORKER;
        if (!unlocked || dm === null || document.getElementById('doxland-crew-key') === null || currentFragment(true) !== '' || host.signal.aborted) {
            return;
        }
        const module = await host.crew();
        await module.openCrewFromIsland(document, dm);
    };
    if (page !== null) {
        void openKeyring(e2e, page, null)
            .catch(() => false)
            .then(crewOpen)
            .catch(() => undefined)
            .then(bindView);
    } else {
        bindView();
    }
    return {
        destroy: () => {
            view?.destroy();
            view = null;
            photos?.releaseAll();
            photos = null;
            endPageTasks();
        },
    };
}
