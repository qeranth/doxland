import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { inProcessWorkers, type InProcessWorkers } from '../test/e2e-worker';
import { terminateAll } from './e2e-client';
import { t } from './i18n';
import { resolveWrap, unlockOrPrompt, type KeyringPage } from './keyring';
import { codeText, readText } from './messages-page';

const PAGE: KeyringPage = { user: '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b', marker: 'Q'.repeat(43), wrap: null };
const WRAP = 'W'.repeat(87);

const PROMPT =
    '<div class="acct-keyring" data-keyring-locked hidden><p>locked <button type="button" data-keyring-unlock>unlock</button></p></div>' +
    '<script type="application/json" id="doxland-me">{"username":"ayla_dev","rank":"user","joined":"2026-10-01","staff":false}</script>';

let workers: InProcessWorkers;

async function settle(): Promise<void> {
    for (let step = 0; step < 4; step += 1) {
        await vi.advanceTimersByTimeAsync(5_000);
    }
}

beforeEach(() => {
    workers = inProcessWorkers();
    vi.stubGlobal('Worker', class {});
    vi.stubGlobal('isSecureContext', true);
});

afterEach(() => {
    terminateAll();
    vi.unstubAllGlobals();
});

describe('keyring wrap', () => {
    it('retries a refused or failed wrap fetch and tells an unavailable wrap from a missing one', async () => {
        const waits: number[] = [];
        const wait = (ms: number): Promise<void> => {
            waits.push(ms);
            return Promise.resolve();
        };
        const busy = scriptedFetch();
        busy.reply(jsonResponse({ error: { code: 'rate_limited' } }, { status: 429, headers: { 'retry-after': '3' } }), new Error('offline'), jsonResponse({ wrap: WRAP }));
        expect(await resolveWrap(PAGE, busy.fetcher, wait)).toEqual({ page: { ...PAGE, wrap: WRAP }, known: true });
        expect(busy.calls).toHaveLength(3);
        expect(waits).toEqual([3000, 4000]);

        const down = scriptedFetch(() => jsonResponse({ error: { code: 'service_unavailable' } }, { status: 503 }));
        expect(await resolveWrap(PAGE, down.fetcher, wait)).toEqual({ page: PAGE, known: false });
        expect(down.calls).toHaveLength(3);

        const none = scriptedFetch();
        none.reply(jsonResponse({ wrap: null }));
        expect(await resolveWrap(PAGE, none.fetcher, wait)).toEqual({ page: PAGE, known: true });
        expect(none.calls).toHaveLength(1);

        const odd = scriptedFetch();
        odd.reply(jsonResponse({ wrap: 'short' }));
        expect(await resolveWrap(PAGE, odd.fetcher, wait)).toEqual({ page: PAGE, known: false });
        expect(odd.calls).toHaveLength(1);
    });

    it('shows the unlock prompt with a working retry when the wrap cannot be fetched, and keeps it hidden without a keyring', async () => {
        vi.useFakeTimers({ toFake: ['setTimeout'] });
        try {
            vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(jsonResponse({ error: { code: 'service_unavailable' } }, { status: 503 }))));
            mount(PROMPT);
            const unlocked = vi.fn();
            const started = unlockOrPrompt(document, workers.factory, PAGE, unlocked);
            await settle();
            await started;
            const prompt = need('[data-keyring-locked]', HTMLElement);
            expect(prompt.hidden).toBe(false);
            need('button[data-keyring-unlock]', HTMLButtonElement).click();
            const input = need('#keyring-password', HTMLInputElement);
            input.value = 'correct horse battery';
            need('#keyring-dialog form', HTMLFormElement).requestSubmit();
            await settle();
            expect(need('#keyring-dialog .status', HTMLElement).textContent).toBe(t('toastFailed'));
            expect(unlocked).not.toHaveBeenCalled();

            vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(jsonResponse({ wrap: null }))));
            mount(PROMPT);
            await unlockOrPrompt(document, workers.factory, PAGE, unlocked);
            expect(need('[data-keyring-locked]', HTMLElement).hidden).toBe(true);
            expect(unlocked).not.toHaveBeenCalled();
        } finally {
            vi.useRealTimers();
        }
    });

    it('never words a refused read as sending too much', () => {
        expect(codeText('rate_limited')).toBe(t('messagesLimit'));
        expect(readText('rate_limited')).toBe(t('toastFailed'));
        expect(readText('dm_not_allowed')).toBe(t('messagesCannot'));
        expect(readText('rate_limited', () => 'group')).toBe(t('toastFailed'));
        expect(readText('group_full', () => 'group')).toBe('group');
    });
});
