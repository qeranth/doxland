import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import v1Vectors from '../../../../docs/vectors/e2e.json';
import { instantAnimations } from '../test/animation';
import { mount, need, setHash } from '../test/dom';
import { inProcessWorkers, until, type InProcessWorkers } from '../test/e2e-worker';
import { scriptedWorkers, type ScriptedWorkers } from '../test/intel-fake';
import { mixed } from '../test/intel-docs';
import { engine, inProcessIntel } from '../test/intel-wasm';
import { loadVectors } from '../test/vectors';
import { bindEncryptedComments } from './e2e-comments';
import { terminateAll } from './e2e-client';
import { freshRandom, MODE_KEY, openComment, sealFirst } from './e2e-v2';
import { bindEncryptedView, linkFor, metaText, offersCodeView, pastePath, readCommentIsland, readHistoryIsland, requestedView, type EncryptedView } from './e2e-view';
import { decodeDocument } from './intel-model';
import { renderDocument } from './intel-render';
import { currentFragment, forgetLink } from './fragment';
import { gateFor } from './submit-gate';

const { main } = loadVectors();
const NOW = main.now;
const PASTE_ID = 'Ab3dE5gH9jK1';
const ROOT_PIN = 'qq3xTVQndg992FjDceNV13t4K3UI_nAMG-MBuStfgT0';

function vector(name: string): (typeof main.pastes)[number] {
    const found = main.pastes.find((item) => item.name === name);
    if (found === undefined) {
        throw new Error(name);
    }
    return found;
}

function armored(name: string): string {
    return vector(name).armored ?? '';
}

function pinOf(name: string): string {
    return Buffer.from(vector(name).envelope_id_hex, 'hex').toString('base64url');
}

function island(id: string, value: unknown): string {
    return `<script type="application/json" id="${id}">${JSON.stringify(value).replace(/</g, '\\u003c')}</script>`;
}

function page(envelope: string, mode: string, extra = ''): void {
    mount(
        `<h2 id="paste-title"><bdi data-e2e-title>encrypted paste</bdi></h2><p class="meta paste-meta"><bdi>anonymous</bdi> · <bdi><time datetime="2026-11-04T10:00:00Z" data-when="past">2 hours ago</time></bdi><span data-e2e-meta hidden></span> · <bdi>encrypted</bdi></p>` +
            `<div id="e2e-view" data-e2e-view data-e2e-mode="${mode}">` +
            '<p class="notice notice-info" data-e2e-status role="status">[*] encrypted</p>' +
            '<div class="e2e-progress" data-e2e-progress hidden><span data-e2e-progress-text></span><button type="button" class="linkish" data-e2e-cancel>[ cancel ]</button></div>' +
            '<form id="e2e-unlock" class="form" data-e2e-unlock hidden><input type="password" id="e2e-pass"><button type="submit">[ decrypt ]</button></form>' +
            '<div class="e2e-tools" data-e2e-tools hidden><button type="button" class="linkish" data-e2e-copy-link>[ copy link ]</button><button type="button" class="linkish" data-e2e-hide-key>[ hide key ]</button><p class="hint" data-e2e-link-warning>anyone with the link can read it</p></div>' +
            '<div class="doc" id="e2e-doc" hidden></div><p class="meta"><a href="/verify" data-e2e-verify>[ verify ]</a></p>' +
            `</div><div class="actions"><button type="button" class="linkish" data-copy="#e2e-doc" data-copy-toast="text" hidden>[ copy ]</button><a data-download-local download="${PASTE_ID}.txt" hidden>[ download ]</a><details class="menu"><summary>[ more v ]</summary><ul class="menu-list"><li><a href="/p/${PASTE_ID}/as/code" data-keep-fragment data-e2e-code-only hidden>show as code</a></li></ul></details></div>${island('doxland-e2e-envelope', envelope)}${extra}`,
    );
}

function status(): string {
    return need('[data-e2e-status]', HTMLElement).textContent;
}

let workers: InProcessWorkers;
let intel: ScriptedWorkers;
let fetchSpy: ReturnType<typeof vi.fn>;
let pinnedSpy: ReturnType<typeof vi.fn<(id: string, pin: string) => Promise<string | null>>>;
const clipboard: string[] = [];

function bind(): EncryptedView {
    const view = bindEncryptedView({ worker: workers.factory, intel: intel.factory, now: () => NOW, fetchPinned: pinnedSpy, keepKeys: true, keyring: null });
    if (view === null) {
        throw new Error('view not bound');
    }
    return view;
}

function rendered(): HTMLElement {
    return need('#e2e-doc', HTMLElement);
}

let restoreAnimations: () => void = () => undefined;

beforeEach(() => {
    restoreAnimations = instantAnimations();
    workers = inProcessWorkers();
    intel = inProcessIntel();
    fetchSpy = vi.fn(() => Promise.reject(new Error('no network in tests')));
    pinnedSpy = vi.fn<(id: string, pin: string) => Promise<string | null>>(() => Promise.resolve(null));
    clipboard.length = 0;
    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('Worker', class {});
    vi.stubGlobal('isSecureContext', true);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: (text: string) => Promise.resolve(void clipboard.push(text)) } });
    history.replaceState(null, '', `/p/${PASTE_ID}`);
    forgetLink();
    localStorage.clear();
    sessionStorage.clear();
});

afterEach(() => {
    terminateAll();
    restoreAnimations();
});

describe('paths, islands and links', () => {
    it('reads the paste and revision path', () => {
        expect(pastePath(`/p/${PASTE_ID}`)).toEqual({ id: PASTE_ID, revision: null, view: null });
        expect(pastePath(`/p/${PASTE_ID}/rev/7`)).toEqual({ id: PASTE_ID, revision: 7, view: null });
        expect(pastePath(`/p/${PASTE_ID}/as/text`)).toEqual({ id: PASTE_ID, revision: null, view: 'text' });
        expect(pastePath(`/p/${PASTE_ID}/rev/7/as/code`)).toEqual({ id: PASTE_ID, revision: 7, view: 'code' });
        expect(pastePath(`/p/${PASTE_ID}/as/auto`)).toBeNull();
        expect(pastePath(`/p/${PASTE_ID}/as/code/x`)).toBeNull();
        expect(pastePath(`/p/${PASTE_ID}/rev/0`)).toBeNull();
        expect(pastePath(`/p/${PASTE_ID}/rev/101`)).toBeNull();
        expect(pastePath('/p/short')).toBeNull();
    });

    it('accepts only well-formed comment island entries', () => {
        const good = { id: '0190f3a2-7b1c-7d2e-8f3a-123456789abc', envelope: main.comments[0]?.armored ?? '' };
        expect(readCommentIsland([good, { id: 'x', envelope: good.envelope }, { id: good.id, envelope: 'short' }, { id: good.id, envelope: `${good.envelope}+` }, null])).toEqual([good]);
        expect(readCommentIsland('nope')).toEqual([]);
    });

    it('accepts a history island only when it ends with a present revision', () => {
        expect(readHistoryIsland(['RFhF', null, 'RFhF'])).toEqual(['RFhF', null, 'RFhF']);
        expect(readHistoryIsland(['RFhF', null])).toBeNull();
        expect(readHistoryIsland([])).toBeNull();
        expect(readHistoryIsland(['a b'])).toBeNull();
        expect(readHistoryIsland(new Array(101).fill('RFhF'))).toBeNull();
    });

    it('builds copy links from the secret item only, with an optional pin', () => {
        const key = vector('key_unicode').fragment;
        expect(linkFor(`/p/${PASTE_ID}`, `L4&${key}&hide`, null)).toBe(`${location.origin}/p/${PASTE_ID}#${key}`);
        expect(linkFor(`/p/${PASTE_ID}`, key, ROOT_PIN)).toBe(`${location.origin}/p/${PASTE_ID}#${key}&h2=${ROOT_PIN}`);
    });
});

describe('encrypted paste view', () => {
    it('decrypts title, metadata, content and comments without touching storage, the network or the page title', async () => {
        const item = vector('key_unicode');
        const simple = main.comments.find((c) => c.name === 'comment_simple')?.armored ?? '';
        const onRevision = main.comments.find((c) => c.name === 'comment_on_revision')?.armored ?? '';
        const comments = [
            { id: '0190f3a2-7b1c-7d2e-8f3a-000000000001', envelope: simple },
            { id: '0190f3a2-7b1c-7d2e-8f3a-000000000002', envelope: onRevision },
            { id: '0190f3a2-7b1c-7d2e-8f3a-000000000003', envelope: simple },
        ];
        page(item.armored ?? '', 'key', island('doxland-e2e-comments', comments) + comments.map((c) => `<article class="comment"><div class="comment-body meta" data-e2e-comment="${c.id}">encrypted comment</div></article>`).join(''));
        document.title = 'encrypted paste - doxland';
        setHash(`#${item.fragment}`);
        const setItem = vi.spyOn(Storage.prototype, 'setItem');
        const log = vi.spyOn(console, 'log');
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('decrypted');
        expect(need('[data-e2e-title]', HTMLElement).textContent).toBe(item.expected.title === '' ? 'untitled' : item.expected.title);
        expect(need('[data-e2e-meta]', HTMLElement).hidden).toBe(false);
        expect(need('[data-e2e-meta]', HTMLElement).textContent).toMatch(/^\u00b7 \d+ lines? $/);
        expect(need('[data-e2e-status]', HTMLElement).hidden).toBe(true);
        expect(need('.actions button[data-copy]', HTMLButtonElement).hidden).toBe(false);
        expect(need('a[data-download-local]', HTMLAnchorElement).hidden).toBe(false);
        const rows = Array.from(need('#e2e-code', HTMLTableElement).rows, (row) => row.cells[1]?.textContent);
        expect(rows.length).toBeGreaterThan(0);
        expect(rendered().className).toBe('doc doc-code');
        const bodies = Array.from(document.querySelectorAll('[data-e2e-comment]'), (node) => node.textContent);
        expect(bodies[0]).toBe('first comment');
        expect(bodies[1]).toBe('this comment belongs to a version that could not be checked.');
        expect(document.querySelectorAll('article.comment')[2]?.hasAttribute('hidden')).toBe(true);
        expect(need('[data-e2e-tools]', HTMLElement).hidden).toBe(false);
        expect(document.title).toBe('encrypted paste - doxland');
        expect(setItem).not.toHaveBeenCalled();
        expect(log).not.toHaveBeenCalled();
        expect(fetchSpy).not.toHaveBeenCalled();
        expect(history.state).toBeNull();
        expect(workers.live()).toBe(0);
        expect(workers.terminated()).toBe(1);
        expect(intel.requests).toEqual([{ type: 'analyze', text: item.content, title: item.expected.title, syntax: 'markdown', view: 'code', highlight: true }]);
        expect(JSON.stringify(intel.requests)).not.toContain(item.fragment.slice(3));
        expect(view.session()?.keys.base.extractable).toBe(false);
    });

    it('verifies the whole revision chain from a history island and binds comments to every verified revision', async () => {
        const current = vector('key_revision_2');
        const simple = main.comments.find((c) => c.name === 'comment_simple')?.armored ?? '';
        const comments = [{ id: '0190f3a2-7b1c-7d2e-8f3a-000000000001', envelope: simple }];
        page(current.armored ?? '', 'key', island('doxland-e2e-comments', comments) + island('doxland-e2e-history', [armored('key_unicode'), null, current.armored]) + `<article class="comment"><div class="comment-body meta" data-e2e-comment="${comments[0]?.id ?? ''}">encrypted comment</div></article>`);
        setHash(`#${current.fragment}`);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('decrypted');
        expect(document.querySelector('[data-e2e-comment]')?.textContent).toBe('first comment');
        page(current.armored ?? '', 'key', island('doxland-e2e-history', [armored('key_unicode'), armored('key_revision_2'), current.armored]));
        const broken = bind();
        await broken.settled();
        expect(broken.state()).toBe('failed');
    });

    it('asks for the link when the key is missing and never starts a worker', async () => {
        page(armored('key_one_byte'), 'key');
        setHash('#L3');
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('no_key');
        expect(status()).toContain('the full link, including the part after #');
        expect(workers.requests).toEqual([]);
    });

    it('tells a passphrase-only reader that the link is incomplete', async () => {
        page(armored('passphrase_min'), 'passphrase');
        const view = bind();
        await view.settled();
        expect(status()).toContain('this link is incomplete');
        expect(workers.requests).toEqual([]);
    });

    it('reports a malformed key part without a worker', async () => {
        page(armored('key_one_byte'), 'key');
        setHash('#k2=short');
        const view = bind();
        await view.settled();
        expect(status()).toContain('this link is damaged');
        expect(workers.requests).toEqual([]);
    });

    it('shows one generic failure for a wrong key', async () => {
        page(armored('key_one_byte'), 'key');
        setHash('#k2=pGyCExYosx4lc8-CF2X7vrtPVumyyT2SMrpuX4zRp9w');
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('failed');
        expect(status()).toBe('[!] this link or password does not open this paste.');
        expect(rendered().hidden).toBe(true);
        expect(intel.requests).toEqual([]);
    });

    it('asks for the passphrase first, treats a wrong one like a wrong key and clears the field', async () => {
        const item = vector('key_passphrase_min');
        page(item.armored ?? '', 'key_passphrase');
        setHash(`#${item.fragment}`);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('needs_passphrase');
        expect(workers.requests).toEqual([]);
        const form = need('form[data-e2e-unlock]', HTMLFormElement);
        const input = need('#e2e-pass', HTMLInputElement);
        expect(form.hidden).toBe(false);
        input.value = 'not the passphrase';
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        expect(input.value).toBe('');
        await view.settled();
        expect(status()).toContain('does not open this paste');
        expect(form.hidden).toBe(false);
        input.value = item.passphrase ?? '';
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        await view.settled();
        expect(view.state()).toBe('decrypted');
        expect(form.hidden).toBe(true);
        expect(document.body.innerHTML).not.toContain(item.passphrase ?? 'x');
    }, 60_000);

    it('opens v1 envelopes through the worker', async () => {
        const item = v1Vectors.vectors[0];
        if (item === undefined) {
            throw new Error('missing v1');
        }
        page(item.envelope, 'v1');
        setHash(item.fragment);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('decrypted');
        expect(rendered().querySelector('#L1')?.textContent).toBe('hello, doxland');
        expect(rendered().querySelector('table')).toBeNull();
        expect(need('[data-e2e-tools]', HTMLElement).hidden).toBe(true);
    });

    it('hides the key from the address bar while copy links and keep-fragment still carry it', async () => {
        const item = vector('key_one_byte');
        page(item.armored ?? '', 'key');
        setHash(`#${item.fragment}&L1`);
        const view = bind();
        await view.settled();
        need('button[data-e2e-hide-key]', HTMLButtonElement).click();
        expect(location.hash).toBe('#L1');
        expect(history.state).toBeNull();
        expect(currentFragment()).toBe(`#${item.fragment}&L1`);
        need('button[data-e2e-copy-link]', HTMLButtonElement).click();
        await until(() => clipboard.length > 0);
        expect(clipboard[0]).toBe(`${location.origin}/p/${PASTE_ID}#${item.fragment}`);
        need('button[data-e2e-copy-pinned]', HTMLButtonElement).click();
        await until(() => clipboard.length > 1);
        expect(clipboard[1]).toBe(`${location.origin}/p/${PASTE_ID}#${item.fragment}&h2=${pinOf('key_one_byte')}`);
    });

    it('removes the key right after opening when the author asked for it', async () => {
        const item = vector('key_one_byte');
        page(item.armored ?? '', 'key');
        setHash(`#${item.fragment}&hide`);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('decrypted');
        expect(location.hash).toBe('');
        expect(document.querySelector('[data-e2e-key-hidden]')).not.toBeNull();
    });

    it('fetches the pinned revision named by h2 before any key work and shows it', async () => {
        const root = vector('key_unicode');
        const current = vector('key_revision_2');
        page(current.armored ?? '', 'key');
        const pin = pinOf('key_unicode');
        pinnedSpy.mockResolvedValue(root.armored ?? null);
        setHash(`#${root.fragment}&h2=${pin}`);
        const view = bind();
        await until(() => view.state() === 'decrypted' || view.state() === 'failed');
        await view.settled();
        expect(pinnedSpy).toHaveBeenCalledWith(PASTE_ID, pin);
        expect(view.state()).toBe('decrypted');
        expect(document.querySelector('[data-e2e-pinned]')?.textContent).toContain('version 1');
        expect(view.session()?.current).toBe(current.armored);
    });

    it('fails when the pinned revision cannot be produced', async () => {
        const current = vector('key_revision_2');
        page(current.armored ?? '', 'key');
        setHash(`#${current.fragment}&h2=${ROOT_PIN}`);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('failed');
        expect(rendered().hidden).toBe(true);
    });

    it('refuses a revision page whose envelope is not that revision', async () => {
        page(armored('key_revision_1'), 'key');
        history.replaceState(null, '', `/p/${PASTE_ID}/rev/3#${vector('key_revision_1').fragment}`);
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('failed');
        page(armored('key_revision_1'), 'key');
        history.replaceState(null, '', `/p/${PASTE_ID}/rev/2#${vector('key_revision_1').fragment}`);
        const second = bind();
        await second.settled();
        expect(second.state()).toBe('decrypted');
    });

    it('does not show content past the sealed expiry', async () => {
        const item = vector('key_metadata');
        page(item.armored ?? '', 'key');
        setHash(`#${item.fragment}`);
        const view = bindEncryptedView({ worker: workers.factory, intel: intel.factory, now: () => item.expected.expires_at, fetchPinned: pinnedSpy, keepKeys: false, keyring: null });
        await view?.settled();
        expect(status()).toContain('that time has passed');
        expect(rendered().hidden).toBe(true);
        expect(intel.requests).toEqual([]);
    });

    it('picks up a key added later and clears plaintext on pagehide', async () => {
        const item = vector('key_one_byte');
        page(item.armored ?? '', 'key');
        const view = bind();
        await view.settled();
        expect(view.state()).toBe('no_key');
        setHash(`#${item.fragment}`);
        dispatchEvent(new HashChangeEvent('hashchange'));
        await until(() => view.state() === 'decrypted');
        await view.settled();
        expect(rendered().querySelectorAll('span.ln-t').length).toBe(1);
        expect(rendered().hidden).toBe(false);
        dispatchEvent(new Event('pagehide'));
        expect(rendered().childNodes.length).toBe(0);
        expect(rendered().hidden).toBe(true);
        expect(need('[data-e2e-title]', HTMLElement).textContent).toBe('encrypted paste');
        expect(need('[data-e2e-meta]', HTMLElement).hidden).toBe(true);
        expect(need('.actions button[data-copy]', HTMLButtonElement).hidden).toBe(true);
        expect(need('a[data-download-local]', HTMLAnchorElement).hidden).toBe(true);
        expect(view.session()).toBeNull();
    });

    it('decrypts comments for a reader who cannot comment without keeping any key', async () => {
        const item = vector('key_unicode');
        const simple = main.comments.find((c) => c.name === 'comment_simple')?.armored ?? '';
        const comments = [{ id: '0190f3a2-7b1c-7d2e-8f3a-000000000001', envelope: simple }];
        page(item.armored ?? '', 'key', island('doxland-e2e-comments', comments) + `<article class="comment"><div class="comment-body meta" data-e2e-comment="${comments[0]?.id ?? ''}">encrypted comment</div></article>`);
        setHash(`#${item.fragment}`);
        const view = bindEncryptedView({ worker: workers.factory, intel: intel.factory, now: () => NOW, fetchPinned: pinnedSpy, keepKeys: false, keyring: null });
        await view?.settled();
        expect(view?.state()).toBe('decrypted');
        expect(need('[data-e2e-comment]', HTMLElement).textContent).toBe('first comment');
        expect(view?.session()).toBeNull();
        expect(workers.requests[0]).toMatchObject({ keep: false });
    });

    it('hands the base key back only when the page needs it', async () => {
        const item = vector('key_one_byte');
        page(item.armored ?? '', 'key');
        setHash(`#${item.fragment}`);
        const view = bindEncryptedView({ worker: workers.factory, intel: intel.factory, now: () => NOW, fetchPinned: pinnedSpy, keepKeys: false, keyring: null });
        await view?.settled();
        expect(view?.state()).toBe('decrypted');
        expect(view?.session()).toBeNull();
        expect(workers.requests[0]).toMatchObject({ keep: false });
    });

    it('reports a missing capability instead of falling back', () => {
        vi.stubGlobal('Worker', undefined);
        page(armored('key_one_byte'), 'key');
        setHash(`#${vector('key_one_byte').fragment}`);
        const view = bind();
        expect(view.state()).toBe('unavailable');
        expect(workers.requests).toEqual([]);
    });
});

const GERMAN = 'Liebe Nachbarn, am Samstag feiern wir das Sommerfest im Hof. Bitte bringt Stühle und gute Laune mit, wir freuen uns auf euch alle!\n';
const CODE = 'import json\n\ndef load(path):\n    with open(path) as handle:\n        return json.load(handle)\n\nif __name__ == "__main__":\n    print(load("config.json"))\n';
const MIXED = 'the importer stops at row two, see https://example.org/issues/12\nthis is the loop:\n\n```python\ndef load(path):\n    return open(path)\n```\n\nthanks\r\n';
const PREFS = '<form method="post" action="/prefs/code" data-code-prefs="wrap" hidden><input type="hidden" name="wrap" value="1"><input type="hidden" name="numbers" value="1"><button type="submit">[ wrap long lines ]</button></form>';

async function sealed(content: string, syntax: string, title = 'notes.txt'): Promise<{ readonly armored: string; readonly fragment: string }> {
    const result = await sealFirst(crypto.subtle, { content, title, syntax, expiresAt: 0, burnAfterRead: false }, { mode: MODE_KEY, passphrase: null, cost: null }, freshRandom);
    return { armored: result.armored, fragment: result.fragment };
}

function engineTree(content: string, title: string, syntax: string, view: 'auto' | 'text' | 'code', prefs = { wrap: false, numbers: true }): string {
    const model = decodeDocument(engine.analyze_json(content, title, syntax, view, true), view);
    return renderDocument(document, model, { encrypted: true, prefs, codeViewUrl: `/p/${PASTE_ID}/as/code` }).outerHTML;
}

async function open(content: string, syntax: string, extra = '', attributes = ''): Promise<EncryptedView> {
    const item = await sealed(content, syntax);
    page(item.armored, 'key', PREFS + extra);
    for (const attribute of attributes.split(' ').filter((part) => part !== '')) {
        const [name = '', value = ''] = attribute.split('=');
        need('[data-e2e-view]', HTMLElement).setAttribute(name, value);
    }
    setHash(`#${item.fragment}`);
    const view = bind();
    await view.settled();
    await new Promise((resolve) => setTimeout(resolve, 0));
    return view;
}

describe('encrypted documents', () => {
    it('renders exactly the tree the engine and the shared renderer give for the decrypted text', async () => {
        const view = await open(MIXED, 'auto');
        expect(view.state()).toBe('decrypted');
        const shown = rendered().cloneNode(true) as HTMLElement;
        for (const button of shown.querySelectorAll('button.b-copy')) {
            expect(button.hasAttribute('hidden')).toBe(false);
            button.setAttribute('hidden', '');
        }
        expect(shown.outerHTML).toBe(engineTree(MIXED, 'notes.txt', '', 'auto'));
        expect(rendered().dataset['view']).toBe('auto');
        expect(rendered().querySelector('table')).toBeNull();
        const link = rendered().querySelector('a[href^="https://"]');
        expect(link?.getAttribute('rel')).toBe('nofollow ugc noopener noreferrer');
        expect(link?.hasAttribute('target')).toBe(false);
        expect(need('form[data-code-prefs]', HTMLFormElement).hidden).toBe(true);
        expect(need('[data-e2e-meta]', HTMLElement).textContent).toBe('\u00b7 9 lines ');
        expect(need('a[data-e2e-code-only]', HTMLAnchorElement).hidden).toBe(false);
        expect(document.querySelector('[data-e2e-observations]')?.textContent).toBe('mixed line endings');
        expect(fetchSpy).not.toHaveBeenCalled();
        expect(intel.requests).toHaveLength(1);
        expect(Object.keys(intel.requests[0] as object).sort()).toEqual(['highlight', 'syntax', 'text', 'title', 'type', 'view']);
    }, 30_000);

    it('opens the sealed display: plain text, code with its syntax, and the route view first', async () => {
        await open(MIXED, 'plain');
        expect(rendered().dataset['view']).toBe('text');
        expect(rendered().outerHTML).toBe(engineTree(MIXED, 'notes.txt', '', 'text'));
        expect(need('a[data-e2e-code-only]', HTMLAnchorElement).hidden).toBe(false);
        await open('fn main() {}\n', 'rust', '', 'data-wrap=1 data-numbers=0');
        expect(rendered().className).toBe('doc doc-code');
        expect(rendered().outerHTML).toBe(engineTree('fn main() {}\n', 'notes.txt', 'rust', 'code', { wrap: true, numbers: false }));
        expect(need('table#e2e-code', HTMLTableElement).rows.length).toBe(1);
        expect(need('form[data-code-prefs]', HTMLFormElement).hidden).toBe(false);
        expect(intel.requests.at(-1)).toMatchObject({ syntax: 'rust', view: 'code' });
        expect(need('[data-e2e-meta]', HTMLElement).textContent).toBe('\u00b7 1 line ');
        expect(need('a[data-e2e-code-only]', HTMLAnchorElement).hidden).toBe(true);
        await open('fn main() {}\n', 'rust', '', 'data-e2e-as=text');
        expect(rendered().dataset['view']).toBe('text');
        history.replaceState(null, '', `/p/${PASTE_ID}/as/code`);
        await open(MIXED, 'auto');
        expect(rendered().dataset['view']).toBe('code');
        expect(intel.requests.at(-1)).toMatchObject({ syntax: '', view: 'code' });
        history.replaceState(null, '', `/p/${PASTE_ID}`);
        await open(CODE, 'auto');
        expect(rendered().dataset['kind']).toBe('code');
        expect(need('a[data-e2e-code-only]', HTMLAnchorElement).hidden).toBe(false);
        await open(GERMAN, 'auto');
        expect(rendered().getAttribute('data-kind')).toBe('text');
        expect(need('[data-e2e-meta]', HTMLElement).textContent).toBe('\u00b7 1 line ');
        expect(need('a[data-e2e-code-only]', HTMLAnchorElement).hidden).toBe(true);
        const items = [...need('[data-e2e-meta]', HTMLElement).childNodes];
        expect(items.filter((node) => node.nodeType === Node.ELEMENT_NODE).map((node) => (node as Element).tagName)).toEqual(['BDI']);
    }, 60_000);

    it('falls back to plain lines when the engine fails twice', async () => {
        intel = scriptedWorkers([() => ({ type: 'failed', code: 'engine' }), () => ({ type: 'document', json: '{}' })]);
        await open('one\n\u202etwo\n\nthree\n', 'auto');
        expect(intel.requests.map((request) => Reflect.get(request as object, 'highlight'))).toEqual([true, false]);
        expect(Array.from(rendered().querySelectorAll('p.b-p'), (node) => [node.getAttribute('dir'), node.textContent])).toEqual([
            ['auto', 'one[U+202E]two'],
            ['auto', 'three'],
        ]);
        expect(document.querySelector('[data-e2e-intel].notice-error')?.textContent).toContain('could not be read in detail');
        expect(need('[data-e2e-meta]', HTMLElement).textContent).toBe('\u00b7 4 lines ');
        intel = scriptedWorkers([null, null]);
        vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
        try {
            const item = await sealed('a\nb\n', 'rust');
            page(item.armored, 'key');
            setHash(`#${item.fragment}`);
            const view = bind();
            await vi.waitFor(() => {
                expect(intel.requests).toHaveLength(1);
            });
            await vi.advanceTimersByTimeAsync(20_002);
            await view.settled();
            expect(need('table#e2e-code', HTMLTableElement).rows.length).toBe(2);
            expect(intel.terminated()).toBe(2);
        } finally {
            vi.useRealTimers();
        }
    }, 30_000);

    it('copies a block exactly from the decrypted text and keeps the key in in-document links', async () => {
        intel = scriptedWorkers([() => ({ type: 'document', json: JSON.stringify(mixed()) })]);
        const lines = Array.from({ length: 27 }, (_, index) => `line ${index + 1}`);
        lines[3] = 'def load(path):';
        lines[4] = '    return open(path)\r';
        const item = await sealed(`${lines.join('\n')}\n`, 'auto');
        page(item.armored, 'key');
        setHash(`#${item.fragment}`);
        const view = bind();
        await view.settled();
        const copy = need('figure.b-code button.b-copy', HTMLButtonElement);
        expect(copy.hidden).toBe(false);
        copy.click();
        await until(() => clipboard.length > 0);
        expect(clipboard[0]).toBe('def load(path):\n    return open(path)\r\nline 6');
        const anchor = document.createElement('a');
        anchor.setAttribute('href', '#L2');
        rendered().append(anchor);
        anchor.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 }));
        expect(location.hash).toBe(`#${item.fragment}&L2`);
        dispatchEvent(new Event('pagehide'));
        expect(rendered().querySelector('button')).toBeNull();
    }, 30_000);
});

describe('view of encrypted pastes', () => {
    it('says lines or reading time and offers the code view only where code was found', () => {
        const base = decodeDocument(engine.analyze_json(GERMAN, '', '', 'auto', false), 'auto');
        expect(metaText(base)).toBe('1 line');
        expect(metaText({ ...base, stats: { ...base.stats, reading_seconds: 60, lines: 40 } })).toBe('40 lines');
        expect(metaText({ ...base, stats: { ...base.stats, reading_seconds: 61, lines: 40 } })).toBe('2 min read');
        expect(metaText({ ...base, stats: { ...base.stats, reading_seconds: 121, lines: 40 } })).toBe('3 min read');
        expect(metaText({ ...base, kind: 'log', stats: { ...base.stats, reading_seconds: 600, lines: 40 } })).toBe('40 lines');
        expect(offersCodeView(base, 'auto')).toBe(false);
        expect(offersCodeView({ ...base, kind: 'mixed' }, 'auto')).toBe(true);
        expect(offersCodeView({ ...base, kind: 'code' }, 'auto')).toBe(true);
        expect(offersCodeView({ ...base, kind: 'code', view: 'code' }, 'auto')).toBe(false);
        expect(offersCodeView({ ...base, code_lang: 'python' }, 'text')).toBe(true);
        expect(offersCodeView({ ...base, kind: 'code', code_lang: 'text' }, 'text')).toBe(false);
    });

    it('reads the requested view from the data attribute before the path', () => {
        const node = document.createElement('div');
        expect(requestedView(node, null)).toBeNull();
        expect(requestedView(node, { id: PASTE_ID, revision: null, view: 'code' })).toBe('code');
        node.dataset['e2eAs'] = 'text';
        expect(requestedView(node, { id: PASTE_ID, revision: null, view: 'code' })).toBe('text');
        node.dataset['e2eAs'] = 'auto';
        expect(requestedView(node, null)).toBeNull();
    });
});

describe('encrypted comments', () => {
    it('seals the comment with the paste keys and submits only the envelope', async () => {
        const item = vector('key_unicode');
        page(
            item.armored ?? '',
            'key',
            '<form method="post" action="/p/Ab3dE5gH9jK1/comments" class="form comment-form" data-e2e-comment-form><input type="hidden" name="body" value="" data-e2e-sealed><textarea id="comment-body" data-e2e-plain></textarea><button type="submit">[ comment ]</button><span data-e2e-comment-status></span></form>',
        );
        setHash(`#${item.fragment}`);
        const view = bind();
        const form = need('form[data-e2e-comment-form]', HTMLFormElement);
        expect(bindEncryptedComments(document, view, workers.factory)).toHaveLength(1);
        await view.settled();
        const text = need('#comment-body', HTMLTextAreaElement);
        text.value = '  a sealed note  ';
        text.dispatchEvent(new Event('input'));
        const submitted: string[] = [];
        form.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                submitted.push(need('input[name=body]', HTMLInputElement).value);
                event.preventDefault();
            }
        });
        gateFor(form);
        form.requestSubmit();
        await until(() => submitted.length > 0);
        const sealed = submitted[0] ?? '';
        expect(sealed).toMatch(/^RFhFMgIC[A-Za-z0-9_-]+$/);
        expect([...new FormData(form).values()].join(' ')).not.toContain('a sealed note');
        const session = view.session();
        if (session === null) {
            throw new Error('no session');
        }
        expect((await openComment(crypto.subtle, session.current, sealed, session.keys)).text).toBe('a sealed note');
    }, 30_000);

    it('refuses to send before the paste was opened', async () => {
        page(armored('key_one_byte'), 'key', '<form class="comment-form" data-e2e-comment-form><input type="hidden" name="body" value="" data-e2e-sealed><textarea data-e2e-plain>x</textarea><span data-e2e-comment-status></span></form>');
        const view = bind();
        const [sealer] = bindEncryptedComments(document, view, workers.factory);
        expect(await sealer?.prepare()).toBe(false);
        expect(need('[data-e2e-comment-status]', HTMLElement).textContent).toContain('must be unlocked');
    });

    it('binds only a form whose plaintext box has no name', () => {
        page(armored('key_one_byte'), 'key', '<form data-e2e-comment-form><input type="hidden" name="body" data-e2e-sealed><textarea name="body" data-e2e-plain></textarea></form>');
        expect(bindEncryptedComments(document, bind(), workers.factory)).toEqual([]);
    });
});
