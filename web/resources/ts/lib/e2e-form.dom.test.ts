import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { capture, newPasteForm, tick } from '../test/forms';
import { mount, need, setHash } from '../test/dom';
import { inProcessWorkers, until, type InProcessWorkers } from '../test/e2e-worker';
import { loadVectors } from '../test/vectors';
import { terminateAll, type WorkerFactory, type WorkerLike } from './e2e-client';
import { bindEncryptedEdit } from './e2e-edit';
import { scriptedWorkers, type ScriptedWorkers } from '../test/intel-fake';
import { bindEncryptForm, bindFork, looksSealed, PASSWORD_COST, restoreReturned, sealedExpiry, type EncryptController, type EncryptOptions } from './e2e-form';
import { readFormat } from './format-controls';
import { displayOfHint, hintOf } from './intel-hint';
import { openPaste, openWithKeys } from './e2e-v2';
import { forgetLink } from './fragment';
import { gateFor } from './submit-gate';

const { main } = loadVectors();

function vector(name: string): (typeof main.pastes)[number] {
    const found = main.pastes.find((item) => item.name === name);
    if (found === undefined) {
        throw new Error(name);
    }
    return found;
}

let workers: InProcessWorkers;
let intel: ScriptedWorkers;

function form(html = newPasteForm(), options: EncryptOptions = { mode: 'any' }, worker: WorkerFactory | null = null): { form: HTMLFormElement; controller: EncryptController } {
    mount(html);
    const element = need('form', HTMLFormElement);
    const controller = bindEncryptForm(element, worker ?? workers.factory, intel.factory, options);
    if (controller === null) {
        throw new Error('not bound');
    }
    gateFor(element).addPreparer(controller);
    return { form: element, controller };
}

function submit(element: HTMLFormElement): Promise<FormData | null> {
    return capture(element, until);
}

function choose(value: string): void {
    const radio = need(`input[name=visibility][value=${value}]`, HTMLInputElement);
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
}

function status(): string {
    return need('[data-form-status]', HTMLElement).textContent;
}

function entries(data: FormData): string[] {
    return [...data.entries()].map(([name, value]) => `${name}=${typeof value === 'string' ? value : 'file'}`);
}

async function opened(element: HTMLFormElement, data: FormData | null, password: string | null = null): Promise<Awaited<ReturnType<typeof openPaste>>> {
    const action = element.getAttribute('action') ?? '';
    return openPaste(crypto.subtle, String(data?.get('content')), action.slice(action.indexOf('#')), password, Math.floor(Date.now() / 1000));
}

beforeEach(() => {
    workers = inProcessWorkers();
    intel = scriptedWorkers([() => ({ type: 'detection', syntax: 'go', confidence: 91, source: 'model' }), () => ({ type: 'failed', code: 'engine' })]);
    vi.stubGlobal('Worker', class {});
    vi.stubGlobal('isSecureContext', true);
    vi.stubGlobal('fetch', vi.fn(() => Promise.reject(new Error('no network'))));
    history.replaceState(null, '', '/new');
    forgetLink();
    sessionStorage.clear();
});

afterEach(() => {
    terminateAll();
});

describe('sealing helpers', () => {
    it('maps expiry choices to the sealed hint and format choices to sealed ids', () => {
        expect(sealedExpiry('never', 1000, 5)).toBe(0);
        expect(sealedExpiry('1h', 1000, 5)).toBe(4600);
        expect(sealedExpiry('1M', 0, 5)).toBe(2_592_000);
        expect(sealedExpiry('keep', 1000, 5)).toBe(5);
        expect(sealedExpiry('bogus', 1000, 5)).toBe(0);
        expect(hintOf('auto', 'auto')).toBe('auto');
        expect(hintOf('auto', 'rust')).toBe('auto');
        expect(hintOf('text', 'rust')).toBe('plain');
        expect(hintOf('code', 'rust')).toBe('rust');
        expect(hintOf('code', 'text')).toBe('text');
        expect(hintOf('code', 'Rust<')).toBe('auto');
        expect(hintOf('code', 'auto')).toBeNull();
        expect(hintOf('bogus', 'rust')).toBe('auto');
        expect(displayOfHint('plain')).toEqual({ display: 'text', syntax: null });
        expect(displayOfHint('python')).toEqual({ display: 'code', syntax: 'python' });
        mount('<select id="syntax" name="syntax"><option value="rust">rust</option><option value="text">text</option></select>');
        const syntax = need('#syntax', HTMLSelectElement);
        syntax.value = 'rust';
        expect(readFormat(document)).toEqual({ display: 'code', syntax: 'rust' });
        syntax.value = 'text';
        expect(readFormat(document)).toEqual({ display: 'auto', syntax: 'text' });
        expect(looksSealed('RFhFMgIBAQ')).toBe(true);
        expect(looksSealed('{"v":1,"kdf":"none"}')).toBe(true);
        expect(looksSealed('plain text')).toBe(false);
        expect(PASSWORD_COST).toEqual({ m: 65_536, t: 3 });
    });
});

describe('who can see it', () => {
    it('enables the protected choices only when the browser can encrypt and starts on "everyone"', () => {
        form(newPasteForm({ guest: true }));
        expect(document.querySelector('[data-who-nojs]')).toBeNull();
        expect(need('input[value=unlisted]', HTMLInputElement).disabled).toBe(false);
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=private]', HTMLInputElement).disabled).toBe(true);
        expect(need('input[name=burn_after_read]', HTMLInputElement).disabled).toBe(false);
        expect(need('#content', HTMLTextAreaElement).hasAttribute('name')).toBe(true);
        choose('unlisted');
        expect(need('#content', HTMLTextAreaElement).hasAttribute('name')).toBe(false);
        expect(need('#title', HTMLInputElement).hasAttribute('name')).toBe(false);
        expect(need('#content', HTMLTextAreaElement).getAttribute('spellcheck')).toBe('false');
    });

    it('keeps "everyone" when encryption is missing and says why', () => {
        vi.stubGlobal('isSecureContext', false);
        form();
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).disabled).toBe(true);
        expect(need('input[data-protect=password]', HTMLInputElement).disabled).toBe(true);
        expect(need('[data-who-note]', HTMLElement).hidden).toBe(false);
        expect(need('[data-who-note]', HTMLElement).textContent).toContain("can't do the encryption");
        expect(need('#content', HTMLTextAreaElement).name).toBe('content');
    });

    it('keeps the server\'s default and every choice the server sent back, and keeps the protected choices off for contest entries', () => {
        form(newPasteForm(), { mode: 'any' });
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).checked).toBe(false);
        form(newPasteForm({ invalid: true }), { mode: 'any' });
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('#content', HTMLTextAreaElement).name).toBe('content');
        form(newPasteForm({ who: 'unlisted' }), { mode: 'public' });
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).disabled).toBe(true);
        expect(need('input[name=burn_after_read]', HTMLInputElement).disabled).toBe(true);
        form(newPasteForm({ who: 'public' }), { mode: 'protected' });
        expect(need('input[value=public]', HTMLInputElement).disabled).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).checked).toBe(true);
    });

    it('moves to "anyone with the link" when a protection is ticked and drops protections for "everyone"', () => {
        vi.useFakeTimers();
        try {
            form();
            choose('public');
            expect(need('#content', HTMLTextAreaElement).name).toBe('content');
            tick(need('input[data-protect=password]', HTMLInputElement));
            expect(need('input[value=unlisted]', HTMLInputElement).checked).toBe(true);
            expect(need('[data-password-row]', HTMLElement).hidden).toBe(false);
            const note = need('[data-who-note]', HTMLElement);
            expect(note.textContent).toContain('protected pastes are never listed');
            expect(note.getAttribute('role')).toBe('status');
            vi.advanceTimersByTime(8000);
            expect(note.hasAttribute('role')).toBe(false);
            expect(note.hidden).toBe(false);
            need('#paste-password', HTMLInputElement).value = 'second factor';
            tick(need('#limit-views', HTMLInputElement));
            expect(need('[data-views-row]', HTMLElement).hidden).toBe(false);
            expect(need('#max_views', HTMLInputElement).disabled).toBe(false);
            expect(need('[data-comments-row]', HTMLElement).hidden).toBe(true);
            expect(need('input[name=comments_enabled]', HTMLInputElement).disabled).toBe(true);
            choose('public');
            expect(need('input[data-protect=password]', HTMLInputElement).checked).toBe(false);
            expect(need('#limit-views', HTMLInputElement).checked).toBe(false);
            expect(need('#paste-password', HTMLInputElement).value).toBe('');
            expect(need('#max_views', HTMLInputElement).disabled).toBe(true);
            expect(need('[data-comments-row]', HTMLElement).hidden).toBe(false);
            expect(note.textContent).toContain('"everyone" can\'t have a password');
            choose('private');
            expect(need('[data-comments-row]', HTMLElement).hidden).toBe(true);
            expect(note.hidden).toBe(true);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe('new encrypted paste', () => {
    it('seals content, title, format, expiry and the first-view flag, and sends only the envelope', async () => {
        const { form: element } = form();
        need('#title', HTMLInputElement).value = 'my notes';
        need('#content', HTMLTextAreaElement).value = 'line one\nline two\n';
        need('input[name=display][value=code]', HTMLInputElement).checked = true;
        need('#syntax', HTMLSelectElement).value = 'rust';
        need('#expiry', HTMLSelectElement).value = '1h';
        tick(need('input[name=burn_after_read]', HTMLInputElement));
        const data = await submit(element);
        if (data === null) {
            throw new Error(status());
        }
        expect(data.getAll('content')).toHaveLength(1);
        expect(data.get('encrypted')).toBe('1');
        expect(data.get('title')).toBe('');
        expect(data.get('display')).toBe('auto');
        expect(data.get('syntax')).toBe('text');
        expect(data.get('visibility')).toBe('unlisted');
        expect(data.get('burn_after_read')).toBe('1');
        expect(data.has('comments_enabled')).toBe(false);
        expect(entries(data).join('\n')).not.toContain('line one');
        expect(entries(data).join('\n')).not.toContain('my notes');
        expect(element.getAttribute('action')).toMatch(/^\/new#k2=[A-Za-z0-9_-]{43}$/);
        const paste = await opened(element, data);
        if (paste.version !== 2) {
            throw new Error('v2 expected');
        }
        expect(paste.paste.content).toBe('line one\nline two\n');
        expect(paste.paste.title).toBe('my notes');
        expect(paste.paste.syntax).toBe('rust');
        expect(paste.paste.burnAfterRead).toBe(true);
        expect(paste.paste.mode).toBe(1);
        expect(paste.paste.expiresAt).toBeGreaterThan(Math.floor(Date.now() / 1000) + 3500);
        expect(intel.requests).toEqual([]);
    }, 60_000);

    it('detects the code language for "code" with "find out automatically"', async () => {
        const { form: element } = form();
        choose('unlisted');
        need('#content', HTMLTextAreaElement).value = 'package main\n';
        need('input[name=display][value=code]', HTMLInputElement).checked = true;
        const data = await submit(element);
        const paste = await opened(element, data);
        expect(paste.version === 2 && paste.paste.syntax).toBe('go');
        expect(intel.requests).toEqual([{ type: 'detect', text: 'package main\n', title: '' }]);
    }, 60_000);

    it('needs a matching password, seals with key and password, and clears the password', async () => {
        const { form: element } = form();
        tick(need('input[data-protect=password]', HTMLInputElement));
        need('#content', HTMLTextAreaElement).value = 'secret';
        expect(await submit(element)).toBeNull();
        expect(status()).toContain('type a password');
        need('#paste-password', HTMLInputElement).value = 'second factor';
        need('#paste-password-repeat', HTMLInputElement).value = 'second factr';
        expect(await submit(element)).toBeNull();
        expect(status()).toContain("don't match");
        expect(workers.requests).toEqual([]);
        need('#paste-password-repeat', HTMLInputElement).value = 'second factor';
        const data = await submit(element);
        expect(entries(data ?? new FormData()).join('\n')).not.toContain('second factor');
        expect(need('#paste-password', HTMLInputElement).value).toBe('');
        const paste = await opened(element, data, 'second factor');
        expect(paste.version === 2 && paste.paste.content).toBe('secret');
        expect(paste.version === 2 && paste.paste.mode).toBe(2);
        const request = JSON.stringify(workers.requests.at(-1));
        expect(request).toContain('"m":65536');
    }, 60_000);

    it('sends private and view-limited choices with the envelope', async () => {
        const { form: element } = form();
        choose('private');
        need('#content', HTMLTextAreaElement).value = 'only me';
        let data = await submit(element);
        expect(data?.get('visibility')).toBe('private');
        expect(data?.get('encrypted')).toBe('1');
        form();
        tick(need('#limit-views', HTMLInputElement));
        need('#max_views', HTMLInputElement).value = '3';
        need('#content', HTMLTextAreaElement).value = 'three times';
        data = await submit(need('form', HTMLFormElement));
        expect(data?.get('max_views')).toBe('3');
        expect(data?.get('visibility')).toBe('unlisted');
    }, 60_000);

    it('never sends the plaintext of a protected paste, not even when a field was added', async () => {
        const { form: element } = form(newPasteForm({ extra: '<input type="hidden" name="content" value="leak" id="planted"><input type="hidden" name="password" value="leak" id="planted-password">' }));
        choose('unlisted');
        need('#content', HTMLTextAreaElement).value = 'leak';
        expect(await submit(element)).toBeNull();
        expect(status()).toContain('nothing was sent');
        need('#planted-password', HTMLInputElement).remove();
        const sealed = await submit(element);
        expect(sealed?.getAll('content')).toHaveLength(1);
        expect(entries(sealed ?? new FormData()).join('\n')).not.toContain('leak');
        expect(need('#planted', HTMLInputElement).hasAttribute('name')).toBe(false);
        const texts = ['α', 'plain words', 'x'.repeat(3000), 'tab\tand\nnewline'];
        for (const text of texts) {
            const fresh = form().form;
            choose('unlisted');
            need('#content', HTMLTextAreaElement).value = text;
            need('#title', HTMLInputElement).value = `title ${text.slice(0, 10)}`;
            const data = await submit(fresh);
            expect(data, text.slice(0, 10)).not.toBeNull();
            for (const entry of entries(data ?? new FormData())) {
                expect(entry.endsWith(`=${text}`)).toBe(false);
                expect(entry).not.toContain(`title ${text.slice(0, 10)}`);
            }
        }
    }, 120_000);

    it('seals the short form on the home page, which keeps its other choices in hidden fields', async () => {
        const home =
            '<form method="post" action="/new" id="paste-form" data-content-max="2097152" data-e2e>' +
            '<input type="hidden" name="_token" value="csrf-token-value-0123456789"><input type="hidden" name="encrypted" value="0">' +
            '<input type="hidden" name="title" value=""><input type="hidden" name="expiry" value=""><input type="hidden" name="display" value="auto"><input type="hidden" name="syntax" value="auto"><input type="hidden" name="comments_enabled" value="1">' +
            '<textarea id="content" name="content" required></textarea>' +
            '<fieldset class="who" data-who><legend>who can see it?</legend>' +
            '<label><input type="radio" name="visibility" value="unlisted" disabled>unlisted</label><label><input type="radio" name="visibility" value="public" checked>public</label><label><input type="radio" name="visibility" value="private" disabled>private</label>' +
            '<p class="who-note" data-who-note role="status" aria-live="polite" hidden></p></fieldset>' +
            '<div class="submit"><button type="submit">[ create paste ]</button><span class="status" data-form-status aria-live="polite"></span></div></form>';
        const { form: element } = form(home);
        choose('unlisted');
        need('#content', HTMLTextAreaElement).value = 'eggs\nbread\n';
        const data = await submit(element);
        if (data === null) {
            throw new Error(status());
        }
        for (const name of ['content', 'title', 'display', 'syntax', 'encrypted']) {
            expect(data.getAll(name), name).toHaveLength(1);
        }
        expect(data.get('title')).toBe('');
        expect(data.get('syntax')).toBe('text');
        expect(entries(data).join('\n')).not.toContain('eggs');
        const paste = await opened(element, data);
        expect(paste.version === 2 ? paste.paste.content : '').toBe('eggs\nbread\n');
        const fresh = form(home).form;
        need('#content', HTMLTextAreaElement).value = 'eggs\nbread\n';
        choose('public');
        const plain = await submit(fresh);
        expect(plain?.get('content')).toBe('eggs\nbread\n');
        expect(plain?.getAll('title')).toEqual(['']);
        expect(plain?.getAll('syntax')).toEqual(['auto']);
    }, 60_000);

    it('sends public pastes untouched', async () => {
        const { form: element } = form();
        choose('public');
        need('#title', HTMLInputElement).value = 'plain';
        need('#content', HTMLTextAreaElement).value = 'visible';
        const data = await submit(element);
        expect(data?.get('content')).toBe('visible');
        expect(data?.get('title')).toBe('plain');
        expect(data?.get('encrypted')).toBe('0');
        expect(element.getAttribute('action')).toBe('/new');
        expect(workers.requests).toEqual([]);
    });

    it('sends nothing when sealing is cancelled and keeps the text', async () => {
        const silent: WorkerFactory = async () => {
            const worker: WorkerLike = { postMessage: () => undefined, terminate: () => undefined, addEventListener: () => undefined };
            return worker;
        };
        const { form: element } = form(newPasteForm(), { mode: 'any' }, silent);
        choose('unlisted');
        need('#content', HTMLTextAreaElement).value = 'keep me';
        const pending = submit(element);
        await until(() => element.querySelector('[data-form-status] button') !== null);
        need('[data-form-status] button', HTMLButtonElement).click();
        expect(await pending).toBeNull();
        expect(status()).toContain('nothing was sent');
        expect(need('#content', HTMLTextAreaElement).value).toBe('keep me');
    });

    it('puts the plaintext back after a back-forward cache restore', async () => {
        const { form: element, controller } = form();
        choose('unlisted');
        need('#title', HTMLInputElement).value = 'kept';
        need('#content', HTMLTextAreaElement).value = 'restore me';
        need('input[name=display][value=text]', HTMLInputElement).checked = true;
        await submit(element);
        expect(document.querySelector('input[type=radio][name=display]')).toBeNull();
        controller.reset();
        expect(need('input[name=display][value=text]', HTMLInputElement).checked).toBe(true);
        expect(document.querySelector('[data-sealed-name]')).toBeNull();
        expect(need('#content', HTMLTextAreaElement).value).toBe('restore me');
        expect(need('#title', HTMLInputElement).value).toBe('kept');
        expect(need('input[name=encrypted]', HTMLInputElement).value).toBe('0');
        expect(element.querySelector('[data-sealed-fields]')).toBeNull();
        expect(element.getAttribute('action')).toBe('/new');
    }, 60_000);

    it('opens a returned envelope back into the editor and removes the key from the address bar', async () => {
        const item = vector('key_metadata');
        mount(newPasteForm({ who: 'unlisted' }));
        const element = need('form', HTMLFormElement);
        const content = need('#content', HTMLTextAreaElement);
        content.value = item.armored ?? '';
        setHash(`#${item.fragment}`);
        const controller = bindEncryptForm(element, workers.factory, intel.factory, { mode: 'any' });
        if (controller === null) {
            throw new Error('not bound');
        }
        expect(restoreReturned(controller, content, workers.factory)).toBe(true);
        expect(location.hash).toBe('');
        await until(() => content.value !== '');
        expect(content.value.length).toBe(item.expected.content_len);
        expect(need('#title', HTMLInputElement).value).toBe(item.expected.title);
        expect(need('input[name=display][value=code]', HTMLInputElement).checked).toBe(true);
        expect(need('#syntax', HTMLSelectElement).value).toBe('rust');
        expect(need('input[value=unlisted]', HTMLInputElement).checked).toBe(true);
    }, 60_000);

    it('opens an encrypted original, drops its key from the address bar and seals the copy with a new key', async () => {
        const item = vector('key_unicode');
        mount(newPasteForm({ attrs: 'data-e2e-fork data-e2e-required', extra: `<script type="application/json" id="doxland-e2e-fork-envelope">${JSON.stringify(item.armored)}</script>` }));
        const element = need('form', HTMLFormElement);
        setHash(`#${item.fragment}&L2`);
        const controller = bindEncryptForm(element, workers.factory, intel.factory, { mode: 'protected' });
        if (controller === null) {
            throw new Error('not bound');
        }
        gateFor(element).addPreparer(controller);
        expect(bindFork(element, controller, workers.factory)).toBe(true);
        expect(location.hash).toBe('#L2');
        const content = need('#content', HTMLTextAreaElement);
        await until(() => content.value !== '');
        expect(content.value).toBe(item.content);
        expect(need('input[value=public]', HTMLInputElement).disabled).toBe(true);
        const data = await submit(element);
        const action = element.getAttribute('action') ?? '';
        expect(action).not.toContain(item.fragment);
        const paste = await openPaste(crypto.subtle, String(data?.get('content')), action.split('#')[1] ?? '', null, 0);
        expect(paste.version === 2 && paste.paste.content).toBe(item.content);
    }, 60_000);
});

describe('encrypted edit', () => {
    const EDIT =
        '<form method="post" action="/p/Ab3dE5gH9jK1/edit" id="paste-form" class="form form-paste" data-keep-fragment data-e2e-edit>' +
        '<input type="hidden" name="content" value="" data-e2e-sealed><input type="hidden" name="e2e" value="">' +
        '<p class="notice" data-e2e-status></p>' +
        '<div class="e2e-progress" data-e2e-progress hidden><span data-e2e-progress-text></span><button type="button" data-e2e-cancel>[ cancel ]</button></div>' +
        '<div class="row" data-e2e-unlock hidden><input type="password" id="e2e-pass"><button type="button" data-e2e-unlock-submit>[ decrypt ]</button></div>' +
        '<input type="text" id="title" data-e2e-plain disabled><textarea id="content" data-e2e-plain disabled></textarea>' +
        '<select id="display" data-e2e-display><option value="auto">auto</option><option value="text">text</option><option value="code">code</option></select>' +
        '<select id="syntax" data-e2e-syntax><option value="auto">auto</option><option value="text">text</option><option value="rust">rust</option></select>' +
        '<select id="expiry" name="expiry"><option value="keep">keep</option><option value="1h">1h</option></select>' +
        '<button type="submit">[ save ]</button></form>';

    it('opens the base revision and seals the next one chained to it with the same key', async () => {
        const item = vector('key_unicode');
        mount(EDIT + `<script type="application/json" id="doxland-e2e-envelope">${JSON.stringify(item.armored)}</script>`);
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/edit#${item.fragment}`);
        const element = need('form', HTMLFormElement);
        const controller = bindEncryptedEdit(element, workers.factory, intel.factory);
        await until(() => controller?.state === 'ready');
        const content = need('#content', HTMLTextAreaElement);
        expect(content.disabled).toBe(false);
        expect(content.value).toBe(item.content);
        content.value = `${content.value}an added line\n`;
        content.dispatchEvent(new Event('input'));
        let captured: FormData | null = null;
        element.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                captured = new FormData(element);
                event.preventDefault();
            }
        });
        element.requestSubmit();
        await until(() => captured !== null);
        const data = captured as FormData | null;
        expect(data?.has('title')).toBe(false);
        expect(data?.get('e2e')).toBe('');
        const sealed = String(data?.get('content'));
        const base = await openPaste(crypto.subtle, item.armored ?? '', item.fragment, null, 0);
        if (base.version !== 2) {
            throw new Error('v2 expected');
        }
        const next = await openWithKeys(crypto.subtle, sealed, base.keys, 0);
        expect(next.revision).toBe(1);
        expect(Buffer.from(next.parent).toString('hex')).toBe(item.envelope_id_hex);
        expect(next.content).toBe(`${item.content ?? ''}an added line\n`);
    }, 60_000);

    it('shows the sealed display after decryption and seals a changed display as the new hint', async () => {
        const item = vector('key_unicode');
        mount(EDIT + `<script type="application/json" id="doxland-e2e-envelope">${JSON.stringify(item.armored)}</script>`);
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/edit#${item.fragment}`);
        const element = need('form', HTMLFormElement);
        const controller = bindEncryptedEdit(element, workers.factory, intel.factory);
        await until(() => controller?.state === 'ready');
        const display = need('#display', HTMLSelectElement);
        expect(display.value).toBe('code');
        expect(need('#syntax', HTMLSelectElement).value).toBe('auto');
        expect(controller?.ready()).toBe(true);
        display.value = 'text';
        display.dispatchEvent(new Event('change'));
        expect(controller?.ready()).toBe(false);
        expect(await controller?.prepare()).toBe(true);
        expect(controller?.apply()).toBe(true);
        const base = await openPaste(crypto.subtle, item.armored ?? '', item.fragment, null, 0);
        if (base.version !== 2) {
            throw new Error('v2 expected');
        }
        const next = await openWithKeys(crypto.subtle, String(new FormData(element).get('content')), base.keys, 0);
        expect(next.syntax).toBe('plain');
        expect(next.content).toBe(item.content);
        expect(intel.requests).toEqual([]);
    }, 60_000);

    it('leaves the sealed content out when nothing sealed changed', async () => {
        const item = vector('key_one_byte');
        mount(EDIT + `<script type="application/json" id="doxland-e2e-envelope">${JSON.stringify(item.armored)}</script>`);
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/edit#${item.fragment}`);
        const element = need('form', HTMLFormElement);
        const controller = bindEncryptedEdit(element, workers.factory, intel.factory);
        await until(() => controller?.state === 'ready');
        expect(controller?.ready()).toBe(true);
        expect(controller?.apply()).toBe(true);
        expect(new FormData(element).has('content')).toBe(false);
        controller?.reset();
        expect(need('input[name=content]', HTMLInputElement).disabled).toBe(false);
    }, 60_000);

    it('asks for the passphrase of a protected base and stays locked until then', async () => {
        const item = vector('key_passphrase_min');
        mount(EDIT + `<script type="application/json" id="doxland-e2e-envelope">${JSON.stringify(item.armored)}</script>`);
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/edit#${item.fragment}`);
        const element = need('form', HTMLFormElement);
        const controller = bindEncryptedEdit(element, workers.factory, intel.factory);
        await until(() => !need('[data-e2e-unlock]', HTMLElement).hidden);
        expect(await controller?.prepare()).toBe(false);
        need('#e2e-pass', HTMLInputElement).value = item.passphrase ?? '';
        need('[data-e2e-unlock-submit]', HTMLButtonElement).click();
        await until(() => controller?.state === 'ready');
        expect(need('#e2e-pass', HTMLInputElement).value).toBe('');
    }, 60_000);
});
