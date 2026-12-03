import { describe, expect, it } from 'vitest';

import { firstGap, readStatus, RETRY_AFTER_MAX_MS, Upload, UploadError, type UploadEnvironment } from './uploader';

const ORIGIN = 'https://doxland.test';
const ID = '0b0e7b3c-5d1f-4a7e-9c2d-3f4e5a6b7c8d';
const TOKEN = 'T'.repeat(43);
const CHUNK = 65_536;

interface FakeServer {
    readonly env: UploadEnvironment;
    readonly log: { readonly method: string; readonly url: string; readonly headers: Headers; readonly credentials: RequestCredentials | undefined; readonly body: string | null }[];
    received: Uint8Array;
    ranges: [number, number][];
    state: 'receiving' | 'complete' | 'failed' | 'expired';
    failure: string | null;
    dropNextPut: boolean;
    expireOnce: boolean;
    staged: number;
    waits: number[];
}

function json(body: unknown, status = 200): Response {
    return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } });
}

function server(total: number): FakeServer {
    const fake: FakeServer = {
        log: [],
        received: new Uint8Array(total),
        ranges: [],
        state: 'receiving',
        failure: null,
        dropNextPut: false,
        expireOnce: false,
        staged: 0,
        waits: [],
        env: {
            fetcher: async (url, init) => {
                const headers = new Headers(init.headers);
                const body = init.body instanceof Uint8Array ? init.body : typeof init.body === 'string' ? init.body : null;
                fake.log.push({ method: init.method ?? 'GET', url, headers, credentials: init.credentials, body: typeof body === 'string' ? body : null });
                if (url === '/uploads') {
                    fake.staged += 1;
                    return json({ id: ID, token: TOKEN, chunk: CHUNK, expires_at: '2026-11-09T00:00:00Z' }, 201);
                }
                if (url === `/uploads/${ID}/discard`) {
                    return new Response(null, { status: 204 });
                }
                if (url !== `/up/${ID}` || headers.get('authorization') !== `Bearer ${TOKEN}`) {
                    return json({ error: { code: 'not_found' } }, 404);
                }
                if (fake.expireOnce) {
                    fake.expireOnce = false;
                    return json({ error: { code: 'upload_expired' } }, 410);
                }
                if (init.method === 'PUT') {
                    if (fake.dropNextPut) {
                        fake.dropNextPut = false;
                        throw new TypeError('network');
                    }
                    const match = /^bytes ([0-9]+)-([0-9]+)\/([0-9]+)$/.exec(headers.get('content-range') ?? '');
                    if (match === null || !(body instanceof Uint8Array) || Number(match[3]) !== total) {
                        return json({ error: { code: 'upload_range' } }, 400);
                    }
                    const start = Number(match[1]);
                    fake.received.set(body, start);
                    fake.ranges.push([start, start + body.length]);
                    fake.ranges.sort((a, b) => a[0] - b[0]);
                    const merged: [number, number][] = [];
                    for (const range of fake.ranges) {
                        const last = merged.at(-1);
                        if (last !== undefined && range[0] <= last[1]) {
                            last[1] = Math.max(last[1], range[1]);
                        } else {
                            merged.push([range[0], range[1]]);
                        }
                    }
                    fake.ranges = merged;
                    if (firstGap(merged) === total && fake.state === 'receiving') {
                        fake.state = fake.failure === null ? 'complete' : 'failed';
                    }
                }
                return json({ received: fake.ranges, total, state: fake.state, failure: fake.failure });
            },
            origin: ORIGIN,
            csrf: () => 'masked-token',
            wait: (ms) => {
                fake.waits.push(ms);
                return Promise.resolve();
            },
            online: () => true,
            whenOnline: () => Promise.resolve(),
            jitter: () => 1,
        },
    };
    return fake;
}

function bytes(length: number): Uint8Array {
    return Uint8Array.from({ length }, (_, index) => (index * 31 + 7) % 256);
}

describe('staged uploads', () => {
    it('stages, sends every chunk with its range and finishes with the server state', async () => {
        const data = bytes(CHUNK * 2 + 100);
        const fake = server(data.length);
        const progress: number[] = [];
        const id = await new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: data, att: 'ab'.repeat(16), variant: 3 }, fake.env, (step) => progress.push(step.sent)).run();
        expect(id).toBe(ID);
        expect([...fake.received]).toEqual([...data]);
        const stage = fake.log[0];
        expect(stage?.url).toBe('/uploads');
        expect(JSON.parse(stage?.body ?? '{}')).toEqual({ purpose: 'paste_photo', mode: 'e2e', declared_bytes: data.length, att_id: 'ab'.repeat(16), variant: 3 });
        expect(stage?.headers.get('x-csrf-token')).toBe('masked-token');
        expect(stage?.headers.has('authorization')).toBe(false);
        const puts = fake.log.filter((call) => call.method === 'PUT');
        expect(puts.map((call) => call.headers.get('content-range'))).toEqual([`bytes 0-65535/${String(data.length)}`, `bytes 65536-131071/${String(data.length)}`, `bytes 131072-131171/${String(data.length)}`]);
        expect(fake.log.filter((call) => call.url.startsWith('/up/')).every((call) => call.credentials === 'omit' && !call.headers.has('cookie'))).toBe(true);
        expect(progress.at(-1)).toBe(data.length);
        expect(progress).toEqual([...progress].sort((a, b) => a - b));
    });

    it('asks the server what it holds after a dropped chunk and resumes from there', async () => {
        const data = bytes(CHUNK * 3);
        const fake = server(data.length);
        const upload = new Upload({ purpose: 'paste_photo', mode: 'public', bytes: data, orientation: 1 }, fake.env);
        let puts = 0;
        const original = fake.env.fetcher;
        const env: UploadEnvironment = {
            ...fake.env,
            fetcher: (url, init) => {
                if (init.method === 'PUT') {
                    puts += 1;
                    fake.dropNextPut = puts === 2;
                }
                return original(url, init);
            },
        };
        const resumed = new Upload({ purpose: 'paste_photo', mode: 'public', bytes: data, orientation: 1 }, env);
        expect(upload.id).toBeNull();
        await resumed.run();
        expect([...fake.received]).toEqual([...data]);
        expect(fake.waits).toEqual([2_000]);
        expect(fake.staged).toBe(1);
        const ranges = fake.log.filter((call) => call.method === 'PUT').map((call) => call.headers.get('content-range'));
        expect(ranges.filter((range) => range === `bytes 65536-131071/${String(data.length)}`)).toHaveLength(2);
    });

    it('stops with the failure class the server recorded, and restages an expired upload once', async () => {
        const failing = server(10);
        failing.failure = 'format';
        await expect(new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(10), att: 'cd'.repeat(16), variant: 1 }, failing.env).run()).rejects.toMatchObject({ failure: 'format' });
        const expiring = server(10);
        expiring.expireOnce = true;
        await new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(10), att: 'cd'.repeat(16), variant: 1 }, expiring.env).run();
        expect(expiring.staged).toBe(2);
    });

    it('gives up after the back-off steps on a network that never answers', async () => {
        const fake = server(10);
        const env: UploadEnvironment = { ...fake.env, fetcher: (url, init) => (url === '/uploads' ? fake.env.fetcher(url, init) : Promise.reject(new TypeError('offline'))) };
        await expect(new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(10), att: 'ef'.repeat(16), variant: 1 }, env).run()).rejects.toMatchObject({ failure: 'network' });
        expect(fake.waits).toEqual([2_000, 4_000, 8_000, 16_000, 32_000]);
    });

    it('polls a public upload while the server processes it and reports the processing failure', async () => {
        const data = bytes(100);
        const fake = server(data.length);
        let polls = 0;
        const env: UploadEnvironment = {
            ...fake.env,
            fetcher: async (url, init) => {
                const response = await fake.env.fetcher(url, init);
                if (url !== `/up/${ID}` || fake.state !== 'complete') {
                    return response;
                }
                polls += 1;
                return polls < 4 ? json({ received: fake.ranges, total: data.length, state: 'processing', failure: null }) : response;
            },
        };
        await new Upload({ purpose: 'paste_photo', mode: 'public', bytes: data, orientation: 1 }, env).run();
        expect(polls).toBe(4);
        expect(fake.waits).toEqual([500, 1_000]);
        const failing = server(data.length);
        failing.failure = 'pixels';
        await expect(new Upload({ purpose: 'paste_photo', mode: 'public', bytes: data, orientation: 1 }, failing.env).run()).rejects.toMatchObject({ failure: 'pixels' });
    });

    it('waits for the Retry-After of a rate limit before staging again, within a cap', async () => {
        const fake = server(10);
        let refusals = 2;
        const env: UploadEnvironment = {
            ...fake.env,
            fetcher: (url, init) => {
                if (url === '/uploads' && refusals > 0) {
                    refusals -= 1;
                    const seconds = refusals === 1 ? '45' : '900';
                    return Promise.resolve(new Response(JSON.stringify({ error: { code: 'rate_limited' } }), { status: 429, headers: { 'content-type': 'application/json', 'retry-after': seconds } }));
                }
                return fake.env.fetcher(url, init);
            },
        };
        await new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(10), att: '0f'.repeat(16), variant: 1 }, env).run();
        expect(fake.waits).toEqual([45_000, RETRY_AFTER_MAX_MS]);
        expect(fake.staged).toBe(1);
    });

    it('discards a staged upload and refuses inputs outside the limits', async () => {
        const fake = server(10);
        const upload = new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(10), att: '01'.repeat(16), variant: 1 }, fake.env);
        await upload.run();
        await upload.discard();
        expect(fake.log.at(-1)?.url).toBe(`/uploads/${ID}/discard`);
        expect(() => new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: new Uint8Array(0) }, fake.env)).toThrow(UploadError);
        expect(() => new Upload({ purpose: 'paste_photo', mode: 'e2e', bytes: bytes(1), att: 'XYZ' }, fake.env)).toThrow(UploadError);
    });

    it('reads only well-formed upload states', () => {
        expect(readStatus({ received: [[0, 5]], total: 10, state: 'receiving', failure: null }, 10)).toEqual({ received: [[0, 5]], total: 10, state: 'receiving', failure: null });
        expect(readStatus({ received: [[0, 11]], total: 10, state: 'receiving' }, 10)).toBeNull();
        expect(readStatus({ received: [[5, 3]], total: 10, state: 'receiving' }, 10)).toBeNull();
        expect(readStatus({ received: [[0, 5], [4, 8]], total: 10, state: 'receiving' }, 10)).toBeNull();
        expect(readStatus({ received: [], total: 9, state: 'receiving' }, 10)).toBeNull();
        expect(readStatus({ received: [], total: 10, state: 'done' }, 10)).toBeNull();
        expect(firstGap([[0, 5], [7, 9]])).toBe(5);
        expect(firstGap([[2, 5]])).toBe(0);
        expect(firstGap([])).toBe(0);
    });
});
