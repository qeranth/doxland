import { queryAll } from './dom';
import { failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import type { EncryptedView, OpenedSession } from './e2e-view';
import type { Fetcher } from './http';
import { t } from './i18n';
import { csrfToken, readIsland } from './islands';
import { requestJson } from './json-api';
import { vaultOf, type KeyringPage } from './keyring';
import { toast } from './toast';

const ROOT = /^[A-Za-z0-9_-]{43}$/;
const ENTRY = /^[A-Za-z0-9_-]{842}$/;
const PASTE = /^[0-9A-Za-z]{12}$/;

export interface VaultIsland {
    readonly root: string;
    readonly entry: string | null;
    readonly version: number;
    readonly paste: string;
}

export function parseVaultIsland(value: unknown): VaultIsland | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const root: unknown = Reflect.get(value, 'root');
    const entry: unknown = Reflect.get(value, 'entry') ?? null;
    const version: unknown = Reflect.get(value, 'version') ?? 0;
    const paste: unknown = Reflect.get(value, 'paste');
    if (typeof root !== 'string' || !ROOT.test(root) || !(entry === null || (typeof entry === 'string' && ENTRY.test(entry))) || typeof version !== 'number' || !Number.isSafeInteger(version) || version < 0 || typeof paste !== 'string' || !PASTE.test(paste)) {
        return null;
    }
    return { root, entry, version, paste };
}

export function readVaultIsland(): VaultIsland | null {
    return parseVaultIsland(readIsland('doxland-vault'));
}

export async function storeEntry(fetcher: Fetcher, island: VaultIsland, entry: string, version: number): Promise<number | null> {
    const outcome = await requestJson(fetcher, { method: 'PUT', path: `/p/${island.paste}/vault-entry`, body: { entry, version }, csrf: csrfToken(), maxBytes: 4096 }, location.origin);
    if (outcome.kind !== 'ok') {
        return null;
    }
    const stored: unknown = typeof outcome.body === 'object' && outcome.body !== null ? Reflect.get(outcome.body, 'version') : null;
    return typeof stored === 'number' && Number.isSafeInteger(stored) ? stored : version + 1;
}

export interface ReadbackEnv {
    readonly view: EncryptedView;
    readonly worker: WorkerFactory;
    readonly page: KeyringPage | null;
    readonly island: VaultIsland | null;
    readonly fetcher: Fetcher;
}

function keep(doc: Document, env: ReadbackEnv, island: VaultIsland, page: KeyringPage, session: OpenedSession): void {
    for (const button of queryAll(doc, 'button[data-vault-keep]', HTMLButtonElement)) {
        button.hidden = false;
        button.addEventListener('click', () => {
            button.disabled = true;
            const task = startTask(env.worker, { type: 'keep_entry', envelope: session.current, fragment: session.fragment, vault: vaultOf(page), root: island.root }, 'kept');
            void task.result
                .then(async (result) => {
                    const stored = await storeEntry(env.fetcher, island, result.entry, island.version);
                    if (stored === null) {
                        throw new Error('store');
                    }
                    for (const node of queryAll(doc, 'button[data-vault-keep]', HTMLButtonElement)) {
                        node.hidden = true;
                    }
                    toast(t('keyringKept'), 'ok');
                })
                .catch((error: unknown) => {
                    button.disabled = false;
                    if (failureOfTask(error) !== null || error instanceof Error) {
                        toast(t('keyringKeepFailed'), 'error');
                    }
                });
        });
    }
}

export function bindReadback(doc: Document, env: ReadbackEnv): void {
    const island = env.island;
    const page = env.page;
    if (island === null || page === null) {
        return;
    }
    env.view.onOpened((session) => {
        if (session.fromKeyring) {
            for (const node of queryAll(doc, '[data-vault-note]', HTMLElement)) {
                node.hidden = false;
            }
            if (session.refreshedEntry !== null) {
                void storeEntry(env.fetcher, island, session.refreshedEntry, island.version);
            }
            return;
        }
        if (island.entry === null && session.mode === 'key' && session.fragment !== '') {
            keep(doc, env, island, page, session);
        }
    });
}
