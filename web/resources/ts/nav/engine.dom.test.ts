import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { linkFragment, rememberLink } from '../lib/fragment';
import { flush } from '../test/dom';
import { envelopeObject } from '../test/nav';
import { Engine, machinePath, sectionOf } from './engine';
import { PinnedLoader, type PageTable } from './pages';
import { definePage } from './registry';

const ASSETS = 'a'.repeat(64);
const NAV = { 'content-type': 'application/vnd.doxland.nav+json; charset=utf-8', 'x-doxland-nav': '1' };
const events: string[] = [];

definePage('probe', (ctx) => {
    events.push(`init:${ctx.pageClass}`);
    return {
        destroy: () => {
            events.push(`destroy:${ctx.root.querySelector('h1')?.textContent ?? ''}`);
        },
    };
});

function shellDocument(): void {
    document.documentElement.lang = 'en';
    document.documentElement.dir = 'ltr';
    document.documentElement.dataset['theme'] = 'classic';
    document.documentElement.dataset['nav'] = 'off';
    document.head.replaceChildren();
    const meta = document.createElement('meta');
    meta.name = 'doxland-assets';
    meta.content = ASSETS;
    document.head.append(meta);
    document.title = 'home - doxland';
    document.body.innerHTML = [
        '<header class="site-head compact"><nav class="nav-main" data-box="new"><ul>',
        '<li><a class="primary" data-nav="new" href="/new">new paste</a></li>',
        '<li><a data-nav="browse" href="/browse">browse</a></li>',
        '<li><a data-nav="search" href="/search">search</a></li>',
        '</ul></nav><nav class="nav-acct"><ul><li><a href="/login">log in</a></li></ul></nav></header>',
        '<main id="main" tabindex="-1" data-modules="probe" data-class="protected"><h1>secret page</h1><a id="go" href="/browse#k2=leak">go</a><div data-user-content><a id="user" href="/browse">user link</a></div></main>',
        '<footer class="site-foot"><a href="/tos">terms</a></footer>',
    ].join('');
}

const table: PageTable = { pages: new Map([['probe', { entry: '/build/assets/probe-abcdefgh.js', deps: [] }]]), lazy: new Map(), sri: new Map([['/build/assets/probe-abcdefgh.js', `sha384-${'A'.repeat(64)}`]]) };

function respond(body: Record<string, unknown>): Response {
    return new Response(JSON.stringify(body), { status: 200, headers: NAV });
}

const realAnimate = Element.prototype.animate;

beforeEach(() => {
    Element.prototype.animate = function animate(): Animation {
        return { finished: Promise.resolve(), cancel: () => undefined, addEventListener: () => undefined } as unknown as Animation;
    };
    events.length = 0;
    shellDocument();
    const script = document.createElement('script');
    script.type = 'module';
    script.setAttribute('src', '/build/assets/probe-abcdefgh.js');
    document.head.append(script);
    history.replaceState(null, '', '/');
});

afterEach(() => {
    Element.prototype.animate = realAnimate;
    vi.restoreAllMocks();
});

describe('in-place navigation', () => {
    it('swaps main under the shell, pushes an exact entry, wipes the protected page and never sends the fragment', async () => {
        const requests: { url: string; headers: unknown }[] = [];
        const fetcher = vi.fn((url: string, init: RequestInit) => {
            requests.push({ url, headers: init.headers });
            return Promise.resolve(respond(envelopeObject({ main: '<div class="page"><h1>browse</h1></div>', page: { modules: ['probe'], class: 'public', tabs: null, focus: null } })));
        });
        const engine = new Engine({ doc: document, loader: new PinnedLoader(table, document), fetcher, me: null, prefs: { theme: 'classic', themes: ['classic'], shortcuts: true } });
        expect(await engine.start()).toBe(true);
        await flush();
        expect(document.documentElement.dataset['nav']).toBe('idle');
        expect(events).toEqual(['init:protected']);
        history.replaceState(history.state, '', '/p/Ab3dE5gH9jK1#k2=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA');
        rememberLink(location.hash);
        const keyed = document.createElement('a');
        keyed.href = '/p/Ab3dE5gH9jK1/qr#k2=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
        const shown = document.createElement('code');
        shown.dataset['fragmentUrl'] = '/p/Ab3dE5gH9jK1';
        shown.textContent = 'http://localhost/p/Ab3dE5gH9jK1#k2=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
        document.querySelector('main')?.append(keyed, shown);
        expect(linkFragment()).toContain('k2=');
        document.getElementById('go')?.click();
        for (let index = 0; index < 40 && (document.querySelector('main h1')?.textContent !== 'browse' || events.length < 3); index += 1) {
            await flush();
        }
        expect(document.querySelector('main h1')?.textContent).toBe('browse');
        expect(document.title).toBe('browse - doxland');
        expect(events).toEqual(['init:protected', 'destroy:secret page', 'init:public']);
        expect(requests).toHaveLength(1);
        expect(requests[0]?.url).toBe(`${location.origin}/browse`);
        expect(JSON.stringify(requests)).not.toContain('k2');
        expect(location.pathname).toBe('/browse');
        expect(linkFragment()).not.toContain('AAAAAAAAAAAA');
        expect(keyed.isConnected).toBe(false);
        expect(keyed.getAttribute('href')).toBe('/p/Ab3dE5gH9jK1/qr');
        expect(shown.textContent).toBe('');
        expect(Object.keys(history.state as object).sort()).toEqual(['dx', 'i', 'k']);
        expect(document.querySelector('main')?.hasAttribute('aria-busy')).toBe(false);
        expect(document.querySelector('nav.nav-main a[data-nav="browse"]')?.getAttribute('aria-current')).toBe('page');
    });

    it('repeats a form after 419 only for the same session and loads fully when the session changed', async () => {
        const replace = vi.spyOn(location, 'replace').mockImplementation(() => undefined);
        const form = '<form method="post" action="/browse"><input type="hidden" name="_token" value="fresh-token"><button id="send">send</button></form>';
        const run = async (session: string, role: string): Promise<{ method: string; body: string }[]> => {
            history.replaceState(null, '', '/retired');
            dispatchEvent(new PopStateEvent('popstate', { state: null }));
            history.replaceState(null, '', '/');
            replace.mockClear();
            shellDocument();
            const main = document.getElementById('main');
            main?.insertAdjacentHTML('beforeend', '<form id="f" method="post" action="/browse"><input type="hidden" name="_token" value="stale-token"><input name="note" value="hello"><button id="send">send</button></form>');
            const calls: { method: string; body: string }[] = [];
            const fetcher = vi.fn((_url: string, init: RequestInit) => {
                calls.push({ method: String(init.method), body: init.body instanceof URLSearchParams ? init.body.toString() : '' });
                if (init.method === 'POST' && calls.length === 1) {
                    return Promise.resolve(respond(envelopeObject({ status: 419, main: '<div class="page"><h1>expired</h1></div>' })));
                }
                if (init.method === 'GET') {
                    const shell = { head: 'compact', section: 'browse', account: null, session, role, rank: null, unread: 0, crew: null, theme: 'classic', assets: ASSETS };
                    return Promise.resolve(respond(envelopeObject({ shell, main: `<div class="page"><h1>browse</h1>${form}</div>` })));
                }
                return Promise.resolve(respond(envelopeObject()));
            });
            const engine = new Engine({ doc: document, loader: new PinnedLoader(table, document), fetcher, me: null, prefs: { theme: 'classic', themes: ['classic'], shortcuts: true } });
            expect(await engine.start()).toBe(true);
            const target = document.getElementById('f');
            const button = document.getElementById('send');
            if (target instanceof HTMLFormElement && button instanceof HTMLButtonElement) {
                target.requestSubmit(button);
            }
            for (let index = 0; index < 30; index += 1) {
                await flush();
            }
            return calls;
        };
        const same = await run('guest', 'guest');
        expect(same.map((call) => call.method)).toEqual(['POST', 'GET', 'POST']);
        expect(same[2]?.body).toContain('_token=fresh-token');
        expect(same[2]?.body).toContain('note=hello');
        replace.mockClear();
        const changed = await run('B'.repeat(22), 'user');
        expect(changed.map((call) => call.method)).toEqual(['POST', 'GET']);
        expect(replace).toHaveBeenCalledTimes(1);
    });

    it('keeps the fragment of a form action across the redirect of an in-place post and never sends it', async () => {
        const main = document.getElementById('main');
        main?.insertAdjacentHTML('beforeend', '<form id="made" method="post" action="/new#k2=only-here"><input type="hidden" name="_token" value="t"><button id="make">make</button></form>');
        const calls: { url: string; body: string }[] = [];
        const fetcher = vi.fn((url: string, init: RequestInit) => {
            calls.push({ url, body: init.body instanceof URLSearchParams ? init.body.toString() : '' });
            const response = respond(envelopeObject({ url: '/p/abcdefghijkl/token', title: 'ready - doxland', main: '<div class="page"><h1>ready</h1></div>' }));
            Object.defineProperty(response, 'redirected', { value: init.method === 'POST' });
            return Promise.resolve(response);
        });
        const engine = new Engine({ doc: document, loader: new PinnedLoader(table, document), fetcher, me: null, prefs: { theme: 'classic', themes: ['classic'], shortcuts: true } });
        expect(await engine.start()).toBe(true);
        const form = document.getElementById('made');
        if (form instanceof HTMLFormElement) {
            form.requestSubmit();
        }
        for (let index = 0; index < 30 && document.querySelector('main h1')?.textContent !== 'ready'; index += 1) {
            await flush();
        }
        expect(document.querySelector('main h1')?.textContent).toBe('ready');
        expect(location.pathname).toBe('/p/abcdefghijkl/token');
        expect(location.hash).toBe('#k2=only-here');
        expect(JSON.stringify(calls)).not.toContain('k2');
    });

    it('leaves user content, modified clicks and machine paths to the browser', async () => {
        const fetcher = vi.fn(() => Promise.resolve(respond(envelopeObject())));
        const engine = new Engine({ doc: document, loader: new PinnedLoader(table, document), fetcher, me: null, prefs: { theme: 'classic', themes: ['classic'], shortcuts: true } });
        await engine.start();
        const user = document.getElementById('user');
        const event = new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 });
        user?.dispatchEvent(event);
        user?.addEventListener('click', (click) => click.preventDefault(), { once: true });
        document.getElementById('go')?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0, ctrlKey: true }));
        await flush();
        expect(fetcher).not.toHaveBeenCalled();
        expect(machinePath('/raw/Ab3dE5gH9jK1')).toBe(true);
        expect(machinePath('/account/keyring/wrap')).toBe(true);
        expect(machinePath('/admin/crews')).toBe(true);
        expect(machinePath('/p/Ab3dE5gH9jK1/qr.svg')).toBe(true);
        expect(machinePath('/u/zoe_writes')).toBe(false);
        expect(sectionOf('/trending')).toBe('browse');
        expect(sectionOf('/search/q/x')).toBe('search');
        expect(sectionOf('/u/zoe_writes')).toBe('new');
    });

    it('keeps a persistent tab row with its ink layer out of the swap and moves the current tab', async () => {
        vi.spyOn(location, 'replace').mockImplementation(() => undefined);
        history.replaceState(null, '', '/retired');
        dispatchEvent(new PopStateEvent('popstate', { state: null }));
        history.replaceState(null, '', '/');
        shellDocument();
        const tabs = (current: string): string => [
            '<nav class="tabs" aria-label="browse" data-tabs="browse"><ul>',
            ...['browse', 'trending'].map((name) => `<li><a href="/${name}" ${name === current ? 'aria-current="page"' : ''}>[ ${name} ]</a></li>`),
            '</ul></nav>',
        ].join('');
        const main = document.getElementById('main');
        if (main === null) {
            throw new Error('missing main');
        }
        main.dataset['tabs'] = 'browse';
        main.dataset['class'] = 'public';
        main.innerHTML = `${tabs('browse')}<h1>newest</h1>`;
        const fetcher = vi.fn(() => Promise.resolve(respond(envelopeObject({ url: '/trending', title: 'trending - doxland', main: `${tabs('trending')}<h1>trending</h1>` }))));
        const engine = new Engine({ doc: document, loader: new PinnedLoader(table, document), fetcher, me: null, prefs: { theme: 'classic', themes: ['classic'], shortcuts: true } });
        expect(await engine.start()).toBe(true);
        await flush();
        const row = document.querySelector('main nav.tabs');
        document.querySelector('main nav.tabs a[href="/trending"]')?.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 }));
        for (let index = 0; index < 20 && document.querySelector('main h1')?.textContent !== 'trending'; index += 1) {
            await flush();
        }
        await flush();
        expect(document.querySelector('main h1')?.textContent).toBe('trending');
        expect(document.querySelector('main nav.tabs')).toBe(row);
        expect(document.querySelectorAll('main nav.tabs > ul:not(.tabs-ink) a[aria-current="page"]')).toHaveLength(1);
        expect(document.querySelector('main nav.tabs > ul:not(.tabs-ink) a[aria-current="page"]')?.getAttribute('href')).toBe('/trending');
    });
});
