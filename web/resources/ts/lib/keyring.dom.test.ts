import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { inProcessWorkers, until, type InProcessWorkers } from '../test/e2e-worker';
import { bindAccountKeys } from './account-keys';
import { startTask, terminateAll } from './e2e-client';
import type { WireVault } from './e2e-protocol';
import { PENDING_MS } from './e2e-tasks';
import { fillVaultTitles, openKeyring, parseKeyring, readKeyring, vaultOf } from './keyring';
import { bindKeyringCleanup } from './keyring-cleanup';

const USER = '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b';
const MARKER = 'Q'.repeat(43);
const NAME = 'ayla_dev';
const PASSWORD = 'correct horse battery';

let workers: InProcessWorkers;

function islands(wrap: string | null): string {
    return (
        `<script type="application/json" id="doxland-me">${JSON.stringify({ username: NAME, rank: 'user', joined: '2026-10-01', staff: false })}</script>` +
        `<meta name="doxland-session" content="${MARKER}">` +
        `<script type="application/json" id="doxland-keyring">${JSON.stringify({ user: USER, wrap })}</script>`
    );
}

function vault(): WireVault {
    return { user: USER, marker: MARKER, now: Date.now() };
}

async function register(): Promise<string> {
    const result = await startTask(workers.factory, { type: 'account_wrap', username: NAME, password: PASSWORD, user: USER }, 'wrapped').result;
    return result.wrap;
}

beforeEach(() => {
    workers = inProcessWorkers();
    vi.stubGlobal('Worker', class {});
    vi.stubGlobal('isSecureContext', true);
    vi.stubGlobal('fetch', vi.fn(() => Promise.reject(new Error('no network'))));
});

afterEach(() => {
    terminateAll();
});

describe('keyring island', () => {
    it('reads the keyring of the signed-in page strictly', () => {
        expect(parseKeyring({ user: USER, marker: MARKER, wrap: null })).toEqual({ user: USER, marker: MARKER, wrap: null });
        for (const bad of [null, { user: 'x', marker: MARKER }, { user: USER, marker: 'short' }, { user: USER, marker: MARKER, wrap: 'bad' }, { marker: MARKER, wrap: null }]) {
            expect(parseKeyring(bad), JSON.stringify(bad)).toBeNull();
        }
        mount(islands(null));
        expect(readKeyring()).toEqual({ user: USER, marker: MARKER, wrap: null });
        mount(`<script type="application/json" id="doxland-keyring">${JSON.stringify({ user: USER, marker: MARKER, wrap: null })}</script>`);
        expect(readKeyring()).toBeNull();
    });

    it('forgets every stored key on signed-out pages and on sign out, but keeps the sign-in key through the two-factor step', () => {
        const deleted: string[] = [];
        vi.stubGlobal('indexedDB', { deleteDatabase: (name: string) => deleted.push(name) });
        mount('<script type="application/json" id="doxland-me">null</script><form data-clear-drafts id="out"></form>');
        bindKeyringCleanup(document);
        expect(deleted).toEqual(['doxland-keys']);
        mount(`${islands(null)}<form data-clear-drafts id="out"></form>`);
        bindKeyringCleanup(document);
        expect(deleted).toEqual(['doxland-keys']);
        need('#out', HTMLFormElement).dispatchEvent(new SubmitEvent('submit', { cancelable: true }));
        expect(deleted).toEqual(['doxland-keys', 'doxland-keys']);
        mount('<script type="application/json" id="doxland-me">null</script><div data-sign-in-step><form data-clear-drafts id="code"></form></div>');
        bindKeyringCleanup(document);
        expect(deleted).toEqual(['doxland-keys', 'doxland-keys']);
    });
});

describe('keyring tasks', () => {
    it('creates the keyring at registration and unlocks it on the next page without the password', async () => {
        const wrap = await register();
        const before = workers.requests.length;
        expect(workers.keys.records.get('pending')?.key.usages).toEqual(['decrypt']);
        expect(workers.keys.records.get('pending')?.expires).toBeGreaterThan(Date.now() + PENDING_MS - 5000);
        mount(islands(wrap));
        const page = readKeyring();
        if (page === null) {
            throw new Error('no page');
        }
        expect(await openKeyring(workers.factory, page, null)).toBe(true);
        expect(workers.keys.records.has('pending')).toBe(false);
        const session = workers.keys.records.get('session');
        expect(session?.marker).toBe(MARKER);
        expect(session?.user).toBe(USER);
        expect(session?.key.extractable).toBe(false);
        expect(session?.key.usages).toEqual(['deriveKey']);
        expect(await openKeyring(workers.factory, page, null)).toBe(true);
        expect(JSON.stringify(workers.requests.slice(before))).not.toContain(PASSWORD);
    }, 60_000);

    it('unlocks with the password after another sign-in and refuses a wrong one', async () => {
        const wrap = await register();
        workers.keys.records.clear();
        mount(islands(wrap));
        const page = readKeyring();
        if (page === null) {
            throw new Error('no page');
        }
        expect(await openKeyring(workers.factory, page, null)).toBe(false);
        await expect(openKeyring(workers.factory, page, 'not the password')).rejects.toBeDefined();
        expect(workers.keys.records.has('session')).toBe(false);
        expect(await openKeyring(workers.factory, page, PASSWORD)).toBe(true);
        expect(workers.keys.records.has('session')).toBe(true);
    }, 60_000);

    it('keeps a private paste in the keyring at creation, shows its title and opens it without the link', async () => {
        const wrap = await register();
        mount(islands(wrap));
        const page = readKeyring();
        if (page === null) {
            throw new Error('no page');
        }
        await openKeyring(workers.factory, page, null);
        const sealed = await startTask(workers.factory, { type: 'seal_first', input: { content: 'only for me\n', title: 'my secret list', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 1, passphrase: null, cost: null, vault: vaultOf(page) }, 'sealed').result;
        expect(sealed.entry).toMatch(/^[A-Za-z0-9_-]{842}$/);
        const root = sealed.id;
        mount(`${islands(wrap)}<ol><li data-vault-paste="Ab3dE5gH9jK1" data-vault-entry="${sealed.entry ?? ''}" data-e2e-root="${root}"><a href="/p/Ab3dE5gH9jK1"><span data-vault-title>encrypted paste</span></a></li><li data-vault-paste="zzzzzzzzzzzz" data-vault-entry="${sealed.entry ?? ''}" data-e2e-root="${'A'.repeat(43)}"><span data-vault-title>encrypted paste</span></li></ol>`);
        expect(await fillVaultTitles(document, workers.factory, page)).toBe(true);
        const titles = Array.from(document.querySelectorAll('[data-vault-title]'), (node) => node.textContent);
        expect(titles).toEqual(['my secret list', 'encrypted paste']);
        const opened = await startTask(workers.factory, { type: 'open', envelopes: [sealed.armored], revisions: [null], fragment: '', passphrase: null, now: Math.floor(Date.now() / 1000), comments: [], history: null, keep: false, vault: { ...vault(), root, entry: sealed.entry ?? '' } }, 'opened').result;
        expect(opened.documents[0]?.content).toBe('only for me\n');
        workers.keys.records.clear();
        await expect(
            startTask(workers.factory, { type: 'open', envelopes: [sealed.armored], revisions: [null], fragment: '', passphrase: null, now: 0, comments: [], history: null, keep: false, vault: { ...vault(), root, entry: sealed.entry ?? '' } }, 'opened').result,
        ).rejects.toMatchObject({ failure: { error: 'no_key' } });
    }, 60_000);

    it('builds no entry while the keyring is locked', async () => {
        const sealed = await startTask(workers.factory, { type: 'seal_first', input: { content: 'x', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 1, passphrase: null, cost: null, vault: vault() }, 'sealed').result;
        expect(sealed.entry).toBeNull();
    });
});

describe('account forms', () => {
    function loginForm(extra = ''): string {
        return (
            `${islands(null)}<form method="post" action="/login" data-account-keys="login"><input type="hidden" name="_token" value="t"><input type="hidden" name="password_proof" value="">${extra}` +
            '<input type="text" id="username" name="username" value="Ayla_Dev"><input type="password" id="password" data-account-password>' +
            '<button type="submit" data-account-submit hidden>[ sign in ]</button><span data-account-status></span></form>'
        );
    }

    async function send(form: HTMLFormElement): Promise<FormData | null> {
        let captured: FormData | null = null;
        const status = need('[data-account-status]', HTMLElement);
        status.textContent = '';
        const listener = (event: SubmitEvent): void => {
            if (!event.defaultPrevented) {
                captured = new FormData(form);
                event.preventDefault();
            }
        };
        form.addEventListener('submit', listener);
        form.requestSubmit();
        try {
            await until(() => captured !== null || status.textContent.startsWith('[!]'), 60_000);
        } finally {
            form.removeEventListener('submit', listener);
        }
        return captured;
    }

    it('signs in with a proof only, never the password, and keeps the keyring key for the next page', async () => {
        mount(loginForm());
        expect(bindAccountKeys(document, workers.factory)).toHaveLength(1);
        expect(need('button[data-account-submit]', HTMLButtonElement).hidden).toBe(false);
        need('#password', HTMLInputElement).value = PASSWORD;
        const data = await send(need('form', HTMLFormElement));
        expect(data?.get('password_proof')).toBe('rKIUZv1KfphzQcCjgMhQZ9RVw9L--7Q3UC0owVY_4HE');
        expect([...(data?.values() ?? [])].join(' ')).not.toContain(PASSWORD);
        expect(need('#password', HTMLInputElement).value).toBe('');
        expect(workers.keys.records.has('pending')).toBe(true);
    }, 60_000);

    it('sends the old password once more with a fresh keyring for the one-time upgrade', async () => {
        mount(loginForm(`<input type="hidden" name="legacy_upgrade" value="1"><input type="hidden" name="vault_wrap" value=""><input type="hidden" name="user_id" value="${USER}">`));
        bindAccountKeys(document, workers.factory);
        need('#password', HTMLInputElement).value = PASSWORD;
        const data = await send(need('form', HTMLFormElement));
        expect(data?.get('password')).toBe(PASSWORD);
        expect(data?.get('password_proof')).toBe('rKIUZv1KfphzQcCjgMhQZ9RVw9L--7Q3UC0owVY_4HE');
        expect(String(data?.get('vault_wrap'))).toMatch(/^[A-Za-z0-9_-]{87}$/);
    }, 60_000);

    it('checks a new password in the browser and needs the account id to register', async () => {
        const register = (user: string): string =>
            `${islands(null)}<form method="post" action="/register" data-account-keys="register"><input type="hidden" name="password_proof" value=""><input type="hidden" name="vault_wrap" value="">${user}` +
            '<input type="text" name="username" value="ayla_dev"><input type="password" id="new" data-account-password="new"><input type="password" id="repeat" data-account-password="repeat">' +
            '<button type="submit" data-account-submit hidden>[ create account ]</button><span data-account-status></span></form>';
        mount(register(`<input type="hidden" name="user_id" value="${USER}">`));
        bindAccountKeys(document, workers.factory);
        need('#new', HTMLInputElement).value = 'short';
        need('#repeat', HTMLInputElement).value = 'short';
        expect(await send(need('form', HTMLFormElement))).toBeNull();
        expect(need('[data-account-status]', HTMLElement).textContent).toBe('[!] use at least 10 characters.');
        need('#new', HTMLInputElement).value = PASSWORD;
        need('#repeat', HTMLInputElement).value = 'something else';
        expect(await send(need('form', HTMLFormElement))).toBeNull();
        expect(need('[data-account-status]', HTMLElement).textContent).toBe("[!] the passwords don't match.");
        expect(workers.requests).toEqual([]);
        need('#repeat', HTMLInputElement).value = PASSWORD;
        const data = await send(need('form', HTMLFormElement));
        expect(String(data?.get('vault_wrap'))).toMatch(/^[A-Za-z0-9_-]{87}$/);
        mount(register(''));
        bindAccountKeys(document, workers.factory);
        need('#new', HTMLInputElement).value = PASSWORD;
        need('#repeat', HTMLInputElement).value = PASSWORD;
        expect(await send(need('form', HTMLFormElement))).toBeNull();
        expect(need('[data-account-status]', HTMLElement).textContent).toBe('[!] this page is missing something it needs. reload it and try again.');
    }, 60_000);

    it('changes the password by re-wrapping the same keyring', async () => {
        const wrap = await register();
        mount(
            `${islands(wrap)}<form method="post" action="/account/password" data-account-keys="password"><input type="hidden" name="current_password_proof" value=""><input type="hidden" name="new_password_proof" value=""><input type="hidden" name="vault_wrap" value="">` +
                '<input type="password" id="current" data-account-password="current"><input type="password" id="new" data-account-password="new"><input type="password" id="repeat" data-account-password="repeat">' +
                '<button type="submit" data-account-submit hidden>[ change ]</button><span data-account-status></span></form>',
        );
        bindAccountKeys(document, workers.factory);
        need('#current', HTMLInputElement).value = 'not the password';
        need('#new', HTMLInputElement).value = 'a brand new passphrase';
        need('#repeat', HTMLInputElement).value = 'a brand new passphrase';
        expect(await send(need('form', HTMLFormElement))).toBeNull();
        expect(need('[data-account-status]', HTMLElement).textContent).toBe('[!] your current password is not right.');
        need('#current', HTMLInputElement).value = PASSWORD;
        need('#new', HTMLInputElement).dispatchEvent(new Event('input', { bubbles: true }));
        const data = await send(need('form', HTMLFormElement));
        expect(data?.get('current_password_proof')).toBe('rKIUZv1KfphzQcCjgMhQZ9RVw9L--7Q3UC0owVY_4HE');
        const fresh = String(data?.get('vault_wrap'));
        expect(fresh).not.toBe(wrap);
        workers.keys.records.clear();
        mount(islands(fresh));
        const page = readKeyring();
        if (page === null) {
            throw new Error('no page');
        }
        expect(await openKeyring(workers.factory, page, 'a brand new passphrase')).toBe(true);
        await flush();
    }, 120_000);

    it('offers no way to submit without the browser features it needs', () => {
        vi.stubGlobal('isSecureContext', false);
        mount(loginForm());
        expect(bindAccountKeys(document, workers.factory)).toEqual([]);
        expect(need('button[data-account-submit]', HTMLButtonElement).hidden).toBe(true);
        expect(need('[data-account-status]', HTMLElement).textContent).toContain('needs a current browser');
    });
});
