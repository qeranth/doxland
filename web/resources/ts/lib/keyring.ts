import { el, queryAll } from './dom';
import { failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import type { WireEntryRef, WireVault, WireVaultEntry } from './e2e-protocol';
import { browserFetch, getJson, type Fetcher } from './http';
import { bracketed, t } from './i18n';
import { readIsland, readMe } from './islands';

const MARKER = /^[A-Za-z0-9_-]{43}$/;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const WRAP = /^[A-Za-z0-9_-]{87}$/;
const ROOT = /^[A-Za-z0-9_-]{43}$/;
const ENTRY = /^[A-Za-z0-9_-]{842}$/;
const BATCH = 100;
const WRAP_PATH = '/account/keyring/wrap';
const MAX_WRAP_REPLY = 512;
const WRAP_ATTEMPTS = 3;
const WRAP_WAIT_MS = 2_000;
const WRAP_WAIT_MAX_MS = 10_000;

export interface KeyringPage {
    readonly user: string;
    readonly marker: string;
    readonly wrap: string | null;
}

export interface KeyringAccess {
    entry(): WireVaultEntry | null;
    unlock(): Promise<boolean>;
}

export function parseKeyring(value: unknown): KeyringPage | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const user: unknown = Reflect.get(value, 'user');
    const marker: unknown = Reflect.get(value, 'marker');
    const wrap: unknown = Reflect.get(value, 'wrap') ?? null;
    if (typeof user !== 'string' || !UUID.test(user) || typeof marker !== 'string' || !MARKER.test(marker) || (wrap !== null && (typeof wrap !== 'string' || !WRAP.test(wrap)))) {
        return null;
    }
    return { user, marker, wrap };
}

export function readKeyring(): KeyringPage | null {
    const island = readIsland('doxland-keyring');
    if (typeof island !== 'object' || island === null || Array.isArray(island)) {
        return null;
    }
    const marker = document.querySelector('meta[name="doxland-session"]')?.getAttribute('content') ?? null;
    return parseKeyring({ user: Reflect.get(island, 'user'), marker, wrap: Reflect.get(island, 'wrap') ?? null });
}

export function vaultOf(page: KeyringPage): WireVault {
    return { user: page.user, marker: page.marker, now: Date.now() };
}

export function parseWrapReply(body: unknown): string | null | undefined {
    if (typeof body !== 'object' || body === null || Array.isArray(body) || Object.keys(body).length !== 1) {
        return undefined;
    }
    const wrap: unknown = Reflect.get(body, 'wrap');
    if (wrap === null) {
        return null;
    }
    return typeof wrap === 'string' && WRAP.test(wrap) ? wrap : undefined;
}

export async function fetchWrap(fetcher: Fetcher = browserFetch): Promise<string | null> {
    const outcome = await getJson(fetcher, WRAP_PATH, MAX_WRAP_REPLY, location.origin);
    const wrap = outcome.kind === 'ok' ? parseWrapReply(outcome.body) : undefined;
    return wrap ?? null;
}

export async function withWrap(page: KeyringPage, fetcher: Fetcher = browserFetch): Promise<KeyringPage> {
    return page.wrap !== null ? page : { ...page, wrap: await fetchWrap(fetcher) };
}

export interface ResolvedWrap {
    readonly page: KeyringPage;
    readonly known: boolean;
}

function pause(ms: number): Promise<void> {
    return new Promise((resolve) => {
        setTimeout(resolve, ms);
    });
}

export async function resolveWrap(page: KeyringPage, fetcher: Fetcher = browserFetch, wait: (ms: number) => Promise<void> = pause): Promise<ResolvedWrap> {
    if (page.wrap !== null) {
        return { page, known: true };
    }
    for (let attempt = 1; attempt <= WRAP_ATTEMPTS; attempt += 1) {
        const outcome = await getJson(fetcher, WRAP_PATH, MAX_WRAP_REPLY, location.origin);
        if (outcome.kind === 'ok') {
            const wrap = parseWrapReply(outcome.body);
            return wrap === undefined ? { page, known: false } : { page: { ...page, wrap }, known: true };
        }
        if (outcome.kind !== 'retry' || attempt === WRAP_ATTEMPTS) {
            break;
        }
        await wait(Math.min(WRAP_WAIT_MAX_MS, outcome.afterMs ?? WRAP_WAIT_MS * attempt));
    }
    return { page, known: false };
}

export async function openKeyring(worker: WorkerFactory, given: KeyringPage, password: string | null): Promise<boolean> {
    const page = await withWrap(given);
    if (page.wrap === null) {
        return false;
    }
    const me = readMe();
    if (password !== null && me === null) {
        return false;
    }
    const task = startTask(worker, { type: 'keyring_open', vault: vaultOf(page), wrap: page.wrap, username: password === null ? null : (me?.username ?? null), password }, 'keyring');
    try {
        const unlocked = (await task.result).unlocked;
        if (unlocked && password !== null) {
            document.dispatchEvent(new CustomEvent('doxland:keyring-unlocked'));
        }
        return unlocked;
    } catch (error) {
        if (failureOfTask(error) === null || password !== null) {
            throw error;
        }
        return false;
    }
}

export function askPassword(doc: Document, onSubmit: (password: string) => Promise<boolean>): void {
    const existing = doc.getElementById('keyring-dialog');
    existing?.remove();
    const input = el('input', { attrs: { type: 'password', id: 'keyring-password', autocomplete: 'current-password', maxlength: '1024', required: '' } });
    const status = el('p', { className: 'status', attrs: { role: 'status', 'aria-live': 'polite' } });
    const submit = el('button', { className: 'button primary', text: bracketed(t('keyringUnlock')), attrs: { type: 'submit' } });
    const cancel = el('button', { className: 'linkish', text: bracketed(t('termClose')), attrs: { type: 'button' } });
    const form = el('form', { attrs: { method: 'dialog' } }, [el('label', { text: t('keyringPassword'), attrs: { for: 'keyring-password' } }), input, el('p', {}, [submit, doc.createTextNode(' '), cancel]), status]);
    const dialog = el('dialog', { className: 'keyring-dialog', attrs: { id: 'keyring-dialog', 'aria-labelledby': 'keyring-dialog-title' } }, [el('h2', { text: t('keyringLocked'), attrs: { id: 'keyring-dialog-title' } }), form]);
    const opener = doc.activeElement;
    let busy = false;
    cancel.addEventListener('click', () => {
        dialog.close();
    });
    dialog.addEventListener('close', () => {
        input.value = '';
        dialog.remove();
        if (opener instanceof HTMLElement && opener.isConnected) {
            opener.focus();
        }
    });
    form.addEventListener('submit', (event) => {
        event.preventDefault();
        const password = input.value;
        if (busy || password === '') {
            input.focus();
            return;
        }
        busy = true;
        input.value = '';
        status.textContent = t('authDeriving');
        void onSubmit(password)
            .then(
                (ok) => {
                    if (ok) {
                        dialog.close();
                        return;
                    }
                    status.textContent = t('keyringWrong');
                    input.focus();
                },
                () => {
                    status.textContent = t('toastFailed');
                    input.focus();
                },
            )
            .finally(() => {
                busy = false;
            });
    });
    doc.body.append(dialog);
    dialog.showModal();
    input.focus();
}

export function keyringAccess(doc: Document, worker: WorkerFactory, page: KeyringPage, entry: WireEntryRef | null): KeyringAccess {
    return {
        entry: () => (entry === null ? null : { ...vaultOf(page), ...entry }),
        unlock: () =>
            new Promise<boolean>((resolve) => {
                askPassword(doc, async (password) => {
                    const ok = await openKeyring(worker, page, password);
                    if (ok) {
                        resolve(true);
                    }
                    return ok;
                });
            }),
    };
}

export function readEntry(value: unknown): WireEntryRef | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const root: unknown = Reflect.get(value, 'root');
    const entry: unknown = Reflect.get(value, 'entry');
    return typeof root === 'string' && ROOT.test(root) && typeof entry === 'string' && ENTRY.test(entry) ? { root, entry } : null;
}

interface Row {
    readonly node: HTMLElement;
    readonly title: HTMLElement;
    readonly ref: WireEntryRef;
}

function vaultRows(doc: Document): Row[] {
    const rows: Row[] = [];
    for (const node of queryAll(doc, '[data-vault-paste][data-vault-entry][data-e2e-root]', HTMLElement)) {
        const ref = readEntry({ root: node.dataset['e2eRoot'], entry: node.dataset['vaultEntry'] });
        const title = node.querySelector('[data-vault-title]');
        if (ref !== null && title instanceof HTMLElement) {
            rows.push({ node, title, ref });
        }
    }
    return rows;
}

export async function fillVaultTitles(doc: Document, worker: WorkerFactory, page: KeyringPage): Promise<boolean> {
    const rows = vaultRows(doc);
    let opened = 0;
    for (let start = 0; start < rows.length; start += BATCH) {
        const batch = rows.slice(start, start + BATCH);
        const task = startTask(worker, { type: 'keyring_titles', vault: vaultOf(page), entries: batch.map((row) => row.ref) }, 'titles');
        const { titles } = await task.result;
        batch.forEach((row, index) => {
            const title = titles[index];
            if (title !== null && title !== undefined) {
                row.title.textContent = title === '' ? t('e2eUntitled') : title;
                row.title.setAttribute('dir', 'auto');
                opened += 1;
            }
        });
    }
    return opened > 0 || rows.length === 0;
}

export function bindKeyringPrompt(doc: Document, worker: WorkerFactory, page: KeyringPage, onUnlocked: () => void, unknown = false): void {
    for (const prompt of queryAll(doc, '[data-keyring-locked]', HTMLElement)) {
        prompt.hidden = page.wrap === null && !unknown;
        const button = prompt.querySelector('button[data-keyring-unlock]');
        if (!(button instanceof HTMLButtonElement)) {
            continue;
        }
        button.addEventListener('click', () => {
            askPassword(doc, async (password) => {
                const current = await resolveWrap(page);
                if (!current.known) {
                    throw new Error('keyring wrap unavailable');
                }
                const ok = await openKeyring(worker, current.page, password);
                if (ok) {
                    for (const node of queryAll(doc, '[data-keyring-locked]', HTMLElement)) {
                        node.hidden = true;
                    }
                    onUnlocked();
                }
                return ok;
            });
        });
    }
}

export async function unlockOrPrompt(doc: Document, worker: WorkerFactory, island: KeyringPage, onUnlocked: () => void): Promise<void> {
    const { page, known } = await resolveWrap(island);
    const unlocked = known && page.wrap !== null && (await openKeyring(worker, page, null).catch(() => false));
    if (unlocked) {
        onUnlocked();
        return;
    }
    bindKeyringPrompt(doc, worker, page, onUnlocked, !known);
}

export async function bindVaultPage(doc: Document, worker: WorkerFactory): Promise<void> {
    const island = readKeyring();
    if (island === null) {
        return;
    }
    const { page, known } = await resolveWrap(island);
    const titles = (): Promise<boolean> => fillVaultTitles(doc, worker, page).catch(() => false);
    const unlocked = known && page.wrap !== null && (await openKeyring(worker, page, null).catch(() => false));
    if (unlocked && (await titles())) {
        return;
    }
    bindKeyringPrompt(
        doc,
        worker,
        page,
        () => {
            void titles();
        },
        !known,
    );
}
