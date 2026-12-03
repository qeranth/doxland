import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { installCatalog } from '../test/catalog';
import { mount, need } from '../test/dom';
import { inProcessWorkers, until, type InProcessWorkers } from '../test/e2e-worker';
import { scriptedWorkers, type ScriptedWorkers } from '../test/intel-fake';
import { loadVectors } from '../test/vectors';
import { contentLimit, STORAGE_MAX_BYTES } from './counter';
import { terminateAll } from './e2e-client';
import { armoredChars, maxPlaintextBytes } from './e2e-size';
import { forgetLink } from './fragment';
import { bindPasteForms, type BoundPasteForm } from './paste-form';
import { newPasteForm } from '../test/forms';
import { BANNER_KEY, TITLE_KEY } from './handover';
import { DRAFT_KEY } from './draft';

const { main } = loadVectors();
const TIERS = [524_288, 1_048_576, 1_572_864, 2_097_152] as const;

const EDIT_FORM =
    '<form method="post" action="/p/Ab3dE5gH9jK1/edit" id="paste-form" class="form form-paste" data-keep-fragment data-e2e-edit data-content-max="%MAX%">' +
    '<input type="hidden" name="content" value="" data-e2e-sealed>' +
    '<p class="notice" data-e2e-status></p>' +
    '<input type="text" id="title" data-e2e-plain disabled><textarea id="content" data-e2e-plain disabled></textarea>' +
    '<select id="display" data-e2e-display><option value="auto">auto</option><option value="text">text</option><option value="code">code</option></select>' +
    '<select id="syntax" data-e2e-syntax><option value="auto">auto</option><option value="text">text</option></select>' +
    '<select id="expiry" name="expiry"><option value="keep">keep</option></select>' +
    '<button type="submit">[ save ]</button></form>';

let workers: InProcessWorkers;
let intel: ScriptedWorkers;

function counterText(): string {
    return need('[data-counter]', HTMLElement).textContent;
}

function bind(html: string): BoundPasteForm | null {
    mount(html);
    return bindPasteForms(document, workers.factory, intel.factory);
}

function bindProtected(html: string): BoundPasteForm | null {
    const bound = bind(html);
    const radio = need('input[name=visibility][value=unlisted]', HTMLInputElement);
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
    return bound;
}

async function submitted(form: HTMLFormElement, statusSelector = '[data-form-status]'): Promise<FormData | null> {
    let captured: FormData | null = null;
    const listener = (event: SubmitEvent): void => {
        if (!event.defaultPrevented) {
            captured = new FormData(form);
            event.preventDefault();
        }
    };
    form.addEventListener('submit', listener);
    form.requestSubmit();
    try {
        await until(() => captured !== null || need(statusSelector, HTMLElement).textContent.startsWith('[!]'), 60_000);
    } finally {
        form.removeEventListener('submit', listener);
    }
    return captured;
}

function choose(value: string): void {
    const radio = need(`input[name=visibility][value=${value}]`, HTMLInputElement);
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
}

beforeEach(() => {
    workers = inProcessWorkers();
    intel = scriptedWorkers([() => ({ type: 'detection', syntax: 'text', confidence: 99, source: 'model' })]);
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

describe('content limit of the form', () => {
    it('reads data-content-max strictly and falls back to the storage cap', () => {
        const form = document.createElement('form');
        expect(contentLimit(null)).toBe(STORAGE_MAX_BYTES);
        expect(contentLimit(form)).toBe(STORAGE_MAX_BYTES);
        for (const [raw, expected] of [
            ['524288', 524_288],
            ['1', 1],
            ['2097152', 2_097_152],
            ['2097153', STORAGE_MAX_BYTES],
            ['0', STORAGE_MAX_BYTES],
            ['-1', STORAGE_MAX_BYTES],
            ['0100', STORAGE_MAX_BYTES],
            ['1e6', STORAGE_MAX_BYTES],
            ['1.5', STORAGE_MAX_BYTES],
            [' 100', STORAGE_MAX_BYTES],
            ['99999999', STORAGE_MAX_BYTES],
        ] as const) {
            form.dataset['contentMax'] = raw;
            expect(contentLimit(form), raw).toBe(expected);
        }
    });

    it('counts plain edits against the tier cap the page carries', () => {
        const bound = bind('<form class="form form-paste" data-content-max="5"><textarea name="content">abcdef</textarea></form>');
        expect(bound?.kind).toBe('plain_edit');
        expect(counterText()).toBe('[!] 1 too many');
    });

    it('counts new plain pastes against the cap and encrypted ones against the bound of the cap', () => {
        const bound = bind(newPasteForm({ max: 524_288 }));
        expect(bound?.kind).toBe('new');
        choose('public');
        const content = need('#content', HTMLTextAreaElement);
        content.value = 'a'.repeat(400_000);
        bound?.counter?.update();
        expect(counterText()).toBe('');
        content.value = 'a'.repeat(500_000);
        bound?.counter?.update();
        expect(counterText()).toBe('24,288 left');
        choose('unlisted');
        expect(counterText()).toBe('[!] 114,976 too many');
    });
});

describe('encrypted size bound per tier', () => {
    it('refuses plaintext one byte above the bound of every tier before anything is sealed', async () => {
        for (const cap of TIERS) {
            const bound = maxPlaintextBytes(cap);
            bindProtected(newPasteForm({ max: cap }));
            need('#content', HTMLTextAreaElement).value = 'a'.repeat(bound + 1);
            expect(await submitted(need('form', HTMLFormElement)), String(cap)).toBeNull();
            expect(need('[data-form-status]', HTMLElement).textContent, String(cap)).toBe('[!] this text is too long for an encrypted paste. shorten it a little and try again.');
            expect(workers.requests, String(cap)).toEqual([]);
        }
    }, 60_000);

    it('seals the largest guest plaintext into an envelope that fits the guest cap', async () => {
        const cap = TIERS[0];
        const bound = maxPlaintextBytes(cap);
        bindProtected(newPasteForm({ max: cap }));
        need('#content', HTMLTextAreaElement).value = 'a'.repeat(bound);
        const data = await submitted(need('form', HTMLFormElement));
        const armored = String(data?.get('content'));
        expect(armored.length).toBe(armoredChars(bound));
        expect(armored.length).toBeLessThanOrEqual(cap);
        expect(data?.get('encrypted')).toBe('1');
    }, 60_000);

    it('speaks Turkish when the bound is exceeded', async () => {
        installCatalog('tr');
        bindProtected(newPasteForm({ max: 524_288 }));
        need('#content', HTMLTextAreaElement).value = 'a'.repeat(385_025);
        expect(await submitted(need('form', HTMLFormElement))).toBeNull();
        expect(need('[data-form-status]', HTMLElement).textContent).toBe('[!] bu metin şifreli bir paste için çok uzun. biraz kısaltıp yeniden deneyin.');
    });

    it('bounds encrypted edits by the cap the edit page carries', async () => {
        const item = main.pastes.find((paste) => paste.name === 'key_unicode');
        if (item === undefined) {
            throw new Error('vector missing');
        }
        history.replaceState(null, '', `/p/Ab3dE5gH9jK1/edit#${item.fragment}`);
        const bound = bind(`${EDIT_FORM.replace('%MAX%', String(armoredChars(0)))}<script type="application/json" id="doxland-e2e-envelope">${JSON.stringify(item.armored)}</script>`);
        expect(bound?.kind).toBe('encrypted_edit');
        const content = need('#content', HTMLTextAreaElement);
        await until(() => !content.disabled);
        content.value = 'a'.repeat(4097);
        content.dispatchEvent(new Event('input'));
        bound?.counter?.update();
        expect(counterText()).toBe('[!] 1 too many');
        const form = need('form', HTMLFormElement);
        expect(await submitted(form, '[data-e2e-status]')).toBeNull();
        expect(need('[data-e2e-status]', HTMLElement).textContent).toBe('[!] this text is too long for an encrypted paste. shorten it a little and try again.');
        content.value = 'a'.repeat(4096);
        content.dispatchEvent(new Event('input'));
        const data = await submitted(form, '[data-e2e-status]');
        expect(String(data?.get('content')).length).toBe(armoredChars(4096));
    }, 60_000);
});

describe('new paste form hand-overs', () => {
    it('restores a public draft as public and keeps the server\'s everyone default on a fresh form', () => {
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ title: 'back', content: 'my draft', syntax: 'auto', expiry: '1M', visibility: 'public', comments: true, burn: false }));
        bind(newPasteForm());
        expect(need('#content', HTMLTextAreaElement).value).toBe('my draft');
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('#content', HTMLTextAreaElement).name).toBe('content');
        sessionStorage.clear();
        bind(newPasteForm());
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).checked).toBe(false);
        expect(need('#content', HTMLTextAreaElement).name).toBe('content');
    });

    it('takes the terminal title and the banner once, and keeps contest entries public', () => {
        sessionStorage.setItem(TITLE_KEY, 'from the terminal');
        sessionStorage.setItem(BANNER_KEY, '#  #\n####');
        bind(newPasteForm({ attrs: 'data-contest-entry="2026-11-02"' }));
        expect(need('#title', HTMLInputElement).value).toBe('from the terminal');
        expect(need('#content', HTMLTextAreaElement).value).toBe('#  #\n####\n');
        expect(sessionStorage.getItem(TITLE_KEY)).toBeNull();
        expect(sessionStorage.getItem(BANNER_KEY)).toBeNull();
        expect(need('input[value=public]', HTMLInputElement).checked).toBe(true);
        expect(need('input[value=unlisted]', HTMLInputElement).disabled).toBe(true);
        sessionStorage.setItem(BANNER_KEY, '<script>');
        sessionStorage.setItem(TITLE_KEY, 'x\u202ey');
        bind(newPasteForm());
        expect(need('#title', HTMLInputElement).value).toBe('');
        expect(need('#content', HTMLTextAreaElement).value).toBe('<script>\n');
    });

    it('opens the options when they hold an error', () => {
        bind(newPasteForm({ extra: '' }).replace('<select id="expiry" name="expiry">', '<select id="expiry" name="expiry" aria-invalid="true">'));
        expect(need('details.more', HTMLDetailsElement).open).toBe(true);
        bind(newPasteForm());
        expect(need('details.more', HTMLDetailsElement).open).toBe(false);
    });
});
