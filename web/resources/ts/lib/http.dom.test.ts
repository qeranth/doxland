import { describe, expect, it } from 'vitest';

import { jsonResponse, scriptedFetch } from '../test/fetch';
import { getJson, MAX_RETRY_AFTER_MS, readCapped, retryAfterMs, sameOriginPath } from './http';

const ORIGIN = 'https://doxland.example';
const PATH = /^\/ranks\/orders\/[0-9a-z]{4}\/status$/;

function streamed(parts: readonly string[], headers: HeadersInit = { 'content-type': 'application/json' }): Response {
    const encoder = new TextEncoder();
    const stream = new ReadableStream<Uint8Array>({
        start(controller) {
            for (const part of parts) {
                controller.enqueue(encoder.encode(part));
            }
            controller.close();
        },
    });
    return new Response(stream, { status: 200, headers });
}

describe('same-origin paths', () => {
    it('accepts relative and absolute same-origin paths that match the route', () => {
        expect(sameOriginPath('/ranks/orders/ab12/status', PATH, ORIGIN)).toBe('/ranks/orders/ab12/status');
        expect(sameOriginPath('https://doxland.example/ranks/orders/ab12/status', PATH, ORIGIN)).toBe('/ranks/orders/ab12/status');
    });

    it('refuses every other origin, credential, query, fragment or path', () => {
        const hostile = [
            '',
            'https://evil.example/ranks/orders/ab12/status',
            '//evil.example/ranks/orders/ab12/status',
            'http://doxland.example/ranks/orders/ab12/status',
            'https://user:pw@doxland.example/ranks/orders/ab12/status',
            '/ranks/orders/ab12/status?x=1',
            '/ranks/orders/ab12/status?',
            '/ranks/orders/ab12/status#x',
            '/ranks/orders/ab12/status#',
            '/ranks/orders/ab12/../ab13/status',
            '/ranks/orders/%61b12/status',
            '/ranks/orders/AB12/status',
            '/ranks/orders/ab12/status/',
            '\\\\evil.example/ranks/orders/ab12/status',
            '/ranks/orders/ab12/status\n',
            ' /ranks/orders/ab12/status',
            'javascript:alert(1)',
            'data:application/json,{}',
            `/${'a'.repeat(600)}`,
        ];
        for (const raw of hostile) {
            expect(sameOriginPath(raw, PATH, ORIGIN), raw).toBeNull();
        }
    });
});

describe('retry-after', () => {
    it('reads delta seconds and clamps them', () => {
        expect(retryAfterMs('30')).toBe(30_000);
        expect(retryAfterMs(' 5 ')).toBe(5000);
        expect(retryAfterMs('9999999')).toBe(MAX_RETRY_AFTER_MS);
        expect(retryAfterMs(null)).toBeNull();
        expect(retryAfterMs('Wed, 21 Oct 2026 07:28:00 GMT')).toBeNull();
        expect(retryAfterMs('-1')).toBeNull();
        expect(retryAfterMs('1.5')).toBeNull();
    });
});

describe('capped bodies', () => {
    it('reads streamed bodies up to the cap and refuses longer or invalid ones', async () => {
        expect(await readCapped(streamed(['{"a":', '1}']), 16)).toEqual({ kind: 'text', text: '{"a":1}' });
        expect(await readCapped(streamed(['x'.repeat(10), 'x'.repeat(10)]), 16)).toEqual({ kind: 'too_large' });
        expect(await readCapped(new Response(new Uint8Array([0x7b, 0xff, 0x7d])), 16)).toEqual({ kind: 'encoding' });
        expect(await readCapped(new Response('{}', { headers: { 'content-length': '99' } }), 16)).toEqual({ kind: 'too_large' });
        expect(await readCapped(new Response('{}', { headers: { 'content-length': 'abc' } }), 16)).toEqual({ kind: 'too_large' });
        const broken = new Response(
            new ReadableStream<Uint8Array>({
                pull(controller) {
                    controller.error(new Error('reset'));
                },
            }),
        );
        expect(await readCapped(broken, 16)).toEqual({ kind: 'interrupted' });
    });
});

describe('getJson', () => {
    it('asks only its own origin, without caching or following redirects', async () => {
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ ok: true }));
        expect(await getJson(fetch.fetcher, '/a', 1024, ORIGIN)).toEqual({ kind: 'ok', body: { ok: true } });
        const [call] = fetch.calls;
        expect(call?.url).toBe('/a');
        expect(call?.init).toMatchObject({ method: 'GET', mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer' });
        expect(new Headers(call?.init.headers).get('accept')).toBe('application/json');
        expect(call?.init.signal).toBeInstanceOf(AbortSignal);
    });

    it('never fetches anything but a rooted path', async () => {
        const fetch = scriptedFetch();
        for (const path of ['https://evil.example/a', '//evil.example/a', 'a', '']) {
            expect(await getJson(fetch.fetcher, path, 1024, ORIGIN)).toEqual({ kind: 'malformed' });
        }
        expect(fetch.calls).toEqual([]);
    });

    it('maps transport failures and statuses to retry, gone and malformed', async () => {
        const fetch = scriptedFetch();
        fetch.reply(
            new TypeError('network'),
            Response.error(),
            new Response('', { status: 429, headers: { 'retry-after': '20' } }),
            new Response('', { status: 503 }),
            new Response('', { status: 408 }),
            new Response('', { status: 404 }),
            new Response('', { status: 401 }),
            new Response('', { status: 403 }),
            new Response('', { status: 410 }),
            new Response('', { status: 400 }),
            new Response(null, { status: 204 }),
            new Response('', { status: 302 }),
        );
        const outcomes = [];
        for (let i = 0; i < 12; i += 1) {
            outcomes.push(await getJson(fetch.fetcher, '/a', 1024, ORIGIN));
        }
        expect(outcomes).toEqual([
            { kind: 'retry', afterMs: null },
            { kind: 'retry', afterMs: null },
            { kind: 'retry', afterMs: 20_000 },
            { kind: 'retry', afterMs: null },
            { kind: 'retry', afterMs: null },
            { kind: 'gone' },
            { kind: 'gone' },
            { kind: 'gone' },
            { kind: 'gone' },
            { kind: 'malformed' },
            { kind: 'malformed' },
            { kind: 'malformed' },
        ]);
    });

    it('refuses hostile bodies, types and response origins', async () => {
        const redirected = jsonResponse({});
        Object.defineProperty(redirected, 'redirected', { value: true });
        const foreign = jsonResponse({});
        Object.defineProperty(foreign, 'url', { value: 'https://evil.example/a' });
        const opaque = jsonResponse({});
        Object.defineProperty(opaque, 'type', { value: 'opaque' });
        const fetch = scriptedFetch();
        fetch.reply(
            jsonResponse('{"a":'),
            jsonResponse({ a: 'x'.repeat(2000) }),
            new Response('{}', { headers: { 'content-type': 'text/html' } }),
            new Response('{}', { headers: { 'content-type': 'application/jsonp' } }),
            new Response('{}'),
            redirected,
            foreign,
            opaque,
            new Response(new Uint8Array([0x22, 0xc3, 0x22]), { headers: { 'content-type': 'application/json' } }),
        );
        for (let i = 0; i < 9; i += 1) {
            expect(await getJson(fetch.fetcher, '/a', 1024, ORIGIN), String(i)).toEqual({ kind: 'malformed' });
        }
        fetch.reply(jsonResponse({ b: 1 }, { headers: { 'content-type': 'application/json; charset=utf-8' } }));
        expect(await getJson(fetch.fetcher, '/a', 1024, ORIGIN)).toEqual({ kind: 'ok', body: { b: 1 } });
    });
});
