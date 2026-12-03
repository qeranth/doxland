import { describe, expect, it } from 'vitest';

import { envelopeObject } from '../test/nav';
import { exchange, MAX_MAIN_BYTES, parseEnvelope, raiseClass, requestInit, requestUrl, utf8Length, type NavRequest } from './protocol';

const text = (value: unknown): string => JSON.stringify(value);

describe('the version 1 envelope', () => {
    it('accepts the exact members in order and keeps every value', () => {
        const parsed = parseEnvelope(text(envelopeObject()));
        expect(parsed?.shell.section).toBe('browse');
        expect(parsed?.page.class).toBe('public');
        expect(parsed?.main).toContain('<h1>browse</h1>');
    });

    it('refuses missing, extra, reordered and mistyped members at every level', () => {
        const base = envelopeObject();
        const { main: _main, ...missing } = base;
        expect(parseEnvelope(text(missing))).toBeNull();
        expect(parseEnvelope(text({ ...base, extra: 1 }))).toBeNull();
        const { v, ...rest } = base;
        expect(parseEnvelope(text({ ...rest, v }))).toBeNull();
        for (const change of [
            { v: 2 },
            { v: '1' },
            { status: 302 },
            { status: 500 },
            { url: 'browse' },
            { url: '/browse?x=1' },
            { url: '/browse#k2=abc' },
            { url: '/a b' },
            { url: '//other.test/x' },
            { url: '/\\other.test/x' },
            { title: '' },
            { title: 'x'.repeat(301) },
            { lang: 'xx' },
            { dir: 'auto' },
            { head: { robots: 'index', canonical: null, og: null } },
            { head: { robots: null, canonical: 'javascript:alert(1)', og: null } },
            { head: { robots: null, canonical: null, og: { title: 't', description: null } } },
            { shell: { ...(base['shell'] as object), session: 'short' } },
            { shell: { ...(base['shell'] as object), role: 'user' } },
            { shell: { ...(base['shell'] as object), unread: 100_000 } },
            { shell: { ...(base['shell'] as object), unread: 1.5 } },
            { shell: { ...(base['shell'] as object), crew: 'TOOLONG' } },
            { shell: { ...(base['shell'] as object), theme: 'pink' } },
            { shell: { ...(base['shell'] as object), assets: 'xyz' } },
            { page: { modules: ['a', 'b', 'c', 'd'], class: 'public', tabs: null, focus: null } },
            { page: { modules: ['a', 'a'], class: 'public', tabs: null, focus: null } },
            { page: { modules: ['../x'], class: 'public', tabs: null, focus: null } },
            { page: { modules: [], class: 'open', tabs: null, focus: null } },
            { page: { modules: [], class: 'public', tabs: 'Bad-Set', focus: null } },
            { page: { modules: [], class: 'public', tabs: null, focus: '1x' } },
            { main: 7 },
        ]) {
            expect(parseEnvelope(text(envelopeObject(change))), JSON.stringify(change).slice(0, 80)).toBeNull();
        }
        expect(parseEnvelope('not json')).toBeNull();
        expect(parseEnvelope('[]')).toBeNull();
    });

    it('accepts a signed-in shell and refuses an oversized main', () => {
        const shell = { ...(envelopeObject()['shell'] as object), session: 'A'.repeat(22), role: 'user', rank: 'elite', unread: 3, crew: 'ndl' };
        expect(parseEnvelope(text(envelopeObject({ shell })))?.shell.rank).toBe('elite');
        expect(parseEnvelope(text(envelopeObject({ main: 'é'.repeat(MAX_MAIN_BYTES / 2 + 1) })))).toBeNull();
        expect(utf8Length('aé€𝄞')).toBe(1 + 2 + 3 + 4);
    });

    it('lets the client raise a class but never lower it', () => {
        expect(raiseClass('public', 'protected')).toBe('protected');
        expect(raiseClass('secret', 'public')).toBe('secret');
    });
});

describe('fragment requests', () => {
    const request: NavRequest = { method: 'GET', path: '/p/Ab3dE5gH9jK1', query: '', purpose: 'navigate', signedIn: false, body: null };

    it('builds the URL from the origin and the path only, never a fragment or another origin', () => {
        expect(requestUrl('https://doxland.test', '/p/Ab3dE5gH9jK1#k2=secret')).toBe('https://doxland.test/p/Ab3dE5gH9jK1');
        expect(requestUrl('https://doxland.test', '/search?q=x')).toBe('https://doxland.test/search');
        expect(requestUrl('https://doxland.test', 'https://other.test/x')).toBeNull();
        expect(requestUrl('https://doxland.test', '/search', 'q=x')).toBe('https://doxland.test/search?q=x');
        expect(requestUrl('https://doxland.test', '//other.test/x')).toBeNull();
        expect(requestUrl('https://doxland.test', '/\\other.test/x')).toBeNull();
    });

    it('sends only the marker, the purpose and the accept header, without credentials across origins or a referrer', () => {
        const init = requestInit(request, new AbortController().signal);
        expect(init.headers).toEqual({ 'X-Doxland-Nav': '1', 'X-Doxland-Nav-Purpose': 'navigate', Accept: 'application/vnd.doxland.nav+json' });
        expect(init.mode).toBe('same-origin');
        expect(init.credentials).toBe('same-origin');
        expect(init.referrerPolicy).toBe('no-referrer');
        expect(init.cache).toBe('no-cache');
        expect(requestInit({ ...request, signedIn: true }, new AbortController().signal).cache).toBe('no-store');
    });

    it('turns answers into envelopes, refusals, full loads and offline states', async () => {
        const origin = 'https://doxland.test';
        const answer = (body: string | null, init: ResponseInit & { headers?: Record<string, string> }) => () => Promise.resolve(new Response(body, init));
        const nav = { 'content-type': 'application/vnd.doxland.nav+json; charset=utf-8', 'x-doxland-nav': '1' };
        const seen: string[] = [];
        const ok = await exchange(
            (url, init) => {
                seen.push(url, JSON.stringify(init.headers));
                return Promise.resolve(new Response(text(envelopeObject()), { status: 200, headers: nav }));
            },
            { ...request, path: '/browse#k2=leak' },
            origin,
            new AbortController().signal,
        );
        expect(ok.kind).toBe('envelope');
        expect(seen.join('\n')).not.toContain('#');
        expect(seen.join('\n')).not.toContain('k2');
        expect((await exchange(answer(null, { status: 204 }), { ...request, purpose: 'prefetch' }, origin, new AbortController().signal)).kind).toBe('refused');
        expect((await exchange(answer('<html>', { status: 200, headers: { 'content-type': 'text/html' } }), request, origin, new AbortController().signal)).kind).toBe('full');
        expect((await exchange(answer('{"v":1}', { status: 200, headers: nav }), request, origin, new AbortController().signal)).kind).toBe('full');
        expect((await exchange(answer('x', { status: 500, headers: nav }), request, origin, new AbortController().signal)).kind).toBe('full');
        const landed = (path: string) => () => {
            const response = new Response('x', { status: 400, headers: { 'content-type': 'text/html' } });
            Object.defineProperty(response, 'url', { value: `${origin}${path}` });
            Object.defineProperty(response, 'redirected', { value: true });
            return Promise.resolve(response);
        };
        expect(await exchange(landed('/login'), request, origin, new AbortController().signal)).toEqual({ kind: 'full', url: '/login' });
        expect(await exchange(landed('//other.test/x'), request, origin, new AbortController().signal)).toEqual({ kind: 'full', url: null });
        const aborted = new AbortController();
        aborted.abort();
        expect((await exchange(() => Promise.reject(new TypeError('aborted')), request, origin, aborted.signal)).kind).toBe('aborted');
    });
});
