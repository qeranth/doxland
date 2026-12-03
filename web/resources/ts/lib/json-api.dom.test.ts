import { describe, expect, it } from 'vitest';

import { jsonResponse, scriptedFetch } from '../test/fetch';
import { errorCode, requestJson } from './json-api';
import { parseVaultIsland, storeEntry } from './keyring-readback';

const ORIGIN = 'http://localhost:3000';
const ROOT = 'R'.repeat(43);
const ENTRY = 'E'.repeat(842);

describe('json requests', () => {
    it('refuses unsafe paths and writes without a CSRF token before any request', async () => {
        const scripted = scriptedFetch();
        for (const path of ['//elsewhere/x', 'relative', '/a?b=1', '/a#b', '/a\\b', '/a b', `/${'x'.repeat(600)}`]) {
            expect(await requestJson(scripted.fetcher, { method: 'GET', path, csrf: null, maxBytes: 100 }, ORIGIN)).toEqual({ kind: 'failed' });
        }
        expect(await requestJson(scripted.fetcher, { method: 'POST', path: '/j/x', csrf: null, maxBytes: 100 }, ORIGIN)).toEqual({ kind: 'failed' });
        expect(scripted.calls).toHaveLength(0);
    });

    it('sends JSON with the token, no cookies across origins and no redirects', async () => {
        const scripted = scriptedFetch();
        scripted.reply(jsonResponse({ version: 3 }, { status: 201 }));
        const outcome = await requestJson(scripted.fetcher, { method: 'PUT', path: '/p/Fixture00001/vault-entry', body: { a: 1 }, csrf: 'token', maxBytes: 100 }, ORIGIN);
        expect(outcome).toEqual({ kind: 'ok', status: 201, body: { version: 3 } });
        const init = scripted.calls[0]?.init;
        expect(init?.redirect).toBe('error');
        expect(init?.credentials).toBe('same-origin');
        expect(init?.headers).toMatchObject({ 'X-CSRF-Token': 'token', 'Content-Type': 'application/json' });
        expect(init?.body).toBe('{"a":1}');
    });

    it('tells a refusal from a retryable failure and caps the body', async () => {
        const scripted = scriptedFetch();
        scripted.reply(
            jsonResponse({ error: { code: 'version_conflict' } }, { status: 409 }),
            jsonResponse({ error: { code: 'rate_limited' } }, { status: 429, headers: { 'retry-after': '7' } }),
            jsonResponse({ error: { code: 'photos_quota' } }, { status: 503 }),
            jsonResponse({ big: 'x'.repeat(500) }),
            new Response('<html>', { status: 200, headers: { 'content-type': 'text/html' } }),
            new Error('offline'),
        );
        const request = { method: 'GET', path: '/j/x', csrf: null, maxBytes: 100 } as const;
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'refused', status: 409, code: 'version_conflict' });
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'retry', afterMs: 7000 });
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'refused', status: 503, code: 'photos_quota' });
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'failed' });
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'failed' });
        expect(await requestJson(scripted.fetcher, request, ORIGIN)).toEqual({ kind: 'retry', afterMs: null });
    });

    it('reads only well-formed error codes', () => {
        expect(errorCode({ error: { code: 'dm_paused' } })).toBe('dm_paused');
        expect(errorCode({ error: { code: 'Not A Code' } })).toBeNull();
        expect(errorCode({ error: 'x' })).toBeNull();
        expect(errorCode(null)).toBeNull();
    });
});

describe('keyring read-back', () => {
    it('reads the vault island strictly', () => {
        expect(parseVaultIsland({ root: ROOT, entry: null, version: 0, paste: 'Fixture00001' })).toEqual({ root: ROOT, entry: null, version: 0, paste: 'Fixture00001' });
        expect(parseVaultIsland({ root: ROOT, entry: ENTRY, version: 2, paste: 'Fixture00001' })?.entry).toBe(ENTRY);
        expect(parseVaultIsland({ root: ROOT, entry: 'short', version: 0, paste: 'Fixture00001' })).toBeNull();
        expect(parseVaultIsland({ root: ROOT, entry: null, version: -1, paste: 'Fixture00001' })).toBeNull();
        expect(parseVaultIsland({ root: ROOT, entry: null, version: 0, paste: '../x' })).toBeNull();
        expect(parseVaultIsland([ROOT])).toBeNull();
    });

    it('stores an entry with the version it read and reports a lost race as nothing stored', async () => {
        const meta = document.createElement('meta');
        meta.name = 'csrf-token';
        meta.content = 'c'.repeat(40);
        document.head.append(meta);
        const scripted = scriptedFetch();
        scripted.reply(jsonResponse({ version: 5 }), jsonResponse({ error: { code: 'version_conflict' } }, { status: 409 }));
        const island = { root: ROOT, entry: null, version: 4, paste: 'Fixture00001' };
        expect(await storeEntry(scripted.fetcher, island, ENTRY, 4)).toBe(5);
        expect(scripted.calls[0]?.url).toBe('/p/Fixture00001/vault-entry');
        expect(JSON.parse(String(scripted.calls[0]?.init.body))).toEqual({ entry: ENTRY, version: 4 });
        expect(await storeEntry(scripted.fetcher, island, ENTRY, 4)).toBeNull();
        meta.remove();
    });
});
