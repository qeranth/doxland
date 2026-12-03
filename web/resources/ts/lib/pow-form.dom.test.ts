import { describe, expect, it, vi } from 'vitest';

import vectors from '../../../../docs/vectors/pow.json';
import { click, flush, mount, need } from '../test/dom';
import { parseChallenge, type Challenge, type PowScope } from './pow-challenge';
import { bindPowForm, fetchChallenge, isValidNonce, MAX_REFRESHES, type PowEnvironment, type WorkerLike } from './pow-form';

const FIRST = vectors.valid[0]?.challenge ?? '';
const SECOND = 'v1.paste.17.1793427500.ERITFBUWFxgZGhscHR4fIA.0VTFwbhJl0DY_dX9H6uI74lGQJ7I-y1Z6_6jdyYy9bI';
const REGISTER = vectors.valid[2]?.challenge ?? '';

class FakeWorker extends EventTarget implements WorkerLike {
    readonly posted: unknown[] = [];
    terminated = false;

    postMessage(message: unknown): void {
        this.posted.push(message);
    }

    terminate(): void {
        this.terminated = true;
    }

    emit(data: unknown): void {
        this.dispatchEvent(new MessageEvent('message', { data }));
    }
}

interface Harness {
    readonly form: HTMLFormElement;
    readonly env: PowEnvironment;
    readonly workers: FakeWorker[];
    readonly fetches: PowScope[];
    readonly sent: { challenge: string; nonce: string }[];
    queue: (Challenge | null)[];
    advance(seconds: number): void;
    last(): FakeWorker;
    status(): string;
    field(name: string): string;
}

function harness(scope: PowScope, challenge: string, options: { failWorker?: boolean } = {}): Harness {
    mount(
        `<form method="post" action="/new" data-pow-scope="${scope}" data-pow-challenge="${challenge}" data-pow-worker="/build/assets/pow.worker-A.js"><input type="hidden" name="pow_challenge" value=""><input type="hidden" name="pow_nonce" value=""><span data-pow-status>not available</span><button type="submit">[ create paste ]</button></form>`,
    );
    const form = need('form', HTMLFormElement);
    let clock = 1_000_000;
    const workers: FakeWorker[] = [];
    const fetches: PowScope[] = [];
    const sent: { challenge: string; nonce: string }[] = [];
    const h: Harness = {
        form,
        workers,
        fetches,
        sent,
        queue: [],
        env: {
            now: () => clock,
            pageStartedAt: () => 1_000_000,
            createWorker: () => {
                if (options.failWorker === true) {
                    throw new TypeError('blocked');
                }
                const worker = new FakeWorker();
                workers.push(worker);
                return worker;
            },
            fetchChallenge: (requested) => {
                fetches.push(requested);
                return Promise.resolve(h.queue.shift() ?? null);
            },
        },
        advance: (seconds) => {
            clock += seconds * 1000;
        },
        last: () => {
            const worker = workers.at(-1);
            if (worker === undefined) {
                throw new Error('no worker');
            }
            return worker;
        },
        status: () => need('[data-pow-status]', HTMLElement).textContent,
        field: (name) => need(`input[name=${name}]`, HTMLInputElement).value,
    };
    return h;
}

function bind(h: Harness, start = true): ReturnType<typeof bindPowForm> {
    const controller = bindPowForm(h.form, h.env);
    if (start) {
        h.form.dispatchEvent(new Event('focusin', { bubbles: true }));
    }
    h.form.addEventListener('submit', (event) => {
        if (!event.defaultPrevented) {
            const data = new FormData(h.form);
            h.sent.push({ challenge: String(data.get('pow_challenge')), nonce: String(data.get('pow_nonce')) });
        }
        event.preventDefault();
    });
    return controller;
}

describe('PoW form controller', () => {
    it('starts at once when the form already holds the focus when it is bound', () => {
        const h = harness('paste', FIRST);
        need('button', HTMLButtonElement).focus();
        const controller = bind(h, false);
        expect(controller?.state).toBe('solving');
        expect(h.last().posted).toEqual([{ type: 'solve', challenge: FIRST, bits: 16 }]);
    });

    it('waits for the first use of the form, then solves the embedded challenge in a worker', () => {
        const h = harness('paste', FIRST);
        const controller = bind(h, false);
        expect(controller?.state).toBe('idle');
        expect(h.workers).toEqual([]);
        expect(h.status()).toBe('');
        h.form.dispatchEvent(new Event('input', { bubbles: true }));
        expect(controller?.state).toBe('solving');
        expect(h.last().posted).toEqual([{ type: 'solve', challenge: FIRST, bits: 16 }]);
        expect(h.status()).toBe('checking your browser…');
        h.last().emit({ type: 'progress', hashes: 32768 });
        expect(h.status()).toBe('checking your browser…');
        expect(h.field('pow_challenge')).toBe('');
        h.form.dispatchEvent(new Event('focusin', { bubbles: true }));
        expect(h.workers.length).toBe(1);
    });

    it('starts at once when the form is sent before it was used', async () => {
        const h = harness('paste', FIRST);
        const controller = bind(h, false);
        h.form.requestSubmit();
        await flush();
        expect(controller?.state).toBe('solving');
        expect(h.sent).toEqual([]);
        h.last().emit({ type: 'solved', nonce: '11376' });
        await flush();
        expect(h.sent).toEqual([{ challenge: FIRST, nonce: '11376' }]);
    });

    it('fills the hidden fields once solved and submits them', () => {
        const h = harness('paste', FIRST);
        const controller = bind(h);
        expect(need('[data-pow-status]', HTMLElement).getAttribute('aria-busy')).toBe('true');
        h.last().emit({ type: 'solved', nonce: '11376' });
        expect(controller?.state).toBe('solved');
        expect(need('[data-pow-status]', HTMLElement).getAttribute('aria-busy')).toBe('false');
        expect(h.last().terminated).toBe(true);
        expect(h.field('pow_challenge')).toBe(FIRST);
        expect(h.field('pow_nonce')).toBe('11376');
        expect(h.status()).toBe('ready');
        h.form.requestSubmit();
        expect(h.sent).toEqual([{ challenge: FIRST, nonce: '11376' }]);
    });

    it('rejects a malformed nonce from the worker', () => {
        const h = harness('paste', FIRST);
        const controller = bind(h);
        h.last().emit({ type: 'solved', nonce: '007' });
        expect(controller?.state).toBe('failed');
        expect(h.field('pow_nonce')).toBe('');
        expect(h.status()).toContain("the browser check couldn't run");
        expect(isValidNonce('18446744073709551615')).toBe(true);
        expect(isValidNonce('18446744073709551616')).toBe(false);
    });

    it('waits for the solution when submitted early, then submits once', async () => {
        const h = harness('paste', FIRST);
        bind(h);
        h.form.requestSubmit();
        await flush();
        expect(h.sent).toEqual([]);
        expect(h.status()).toBe('checking your browser… the form is sent when it is done. [ send it now ]');
        h.last().emit({ type: 'solved', nonce: '11376' });
        await flush();
        expect(h.sent).toEqual([{ challenge: FIRST, nonce: '11376' }]);
    });

    it('lets a waiting user send without the check, and try again', async () => {
        const h = harness('paste', FIRST);
        const controller = bind(h);
        h.form.requestSubmit();
        click(need('[data-pow-status] button', HTMLButtonElement));
        await flush();
        expect(controller?.state).toBe('stopped');
        expect(h.last().terminated).toBe(true);
        expect(h.sent).toEqual([{ challenge: '', nonce: '' }]);
        expect(h.status()).toBe("the browser check couldn't run. you can still send the form, with lower limits. [ try again ]");
        h.last().emit({ type: 'solved', nonce: '11376' });
        expect(h.field('pow_nonce')).toBe('');
        click(need('[data-pow-status] button', HTMLButtonElement));
        expect(h.workers.length).toBe(2);
        expect(controller?.state).toBe('solving');
    });

    it('fetches a fresh challenge when the solved one is about to expire', async () => {
        const h = harness('paste', FIRST);
        bind(h);
        h.last().emit({ type: 'solved', nonce: '11376' });
        h.advance(595);
        h.queue.push(parseChallenge(SECOND));
        h.form.requestSubmit();
        await flush();
        expect(h.fetches).toEqual(['paste']);
        expect(h.sent).toEqual([]);
        expect(h.last().posted).toEqual([{ type: 'solve', challenge: SECOND, bits: 17 }]);
        h.last().emit({ type: 'solved', nonce: '42' });
        await flush();
        expect(h.sent).toEqual([{ challenge: SECOND, nonce: '42' }]);
    });

    it('refreshes on activity shortly before expiry', async () => {
        const h = harness('paste', FIRST);
        bind(h);
        h.last().emit({ type: 'solved', nonce: '11376' });
        h.advance(545);
        h.queue.push(parseChallenge(SECOND));
        h.form.dispatchEvent(new Event('input', { bubbles: true }));
        await flush();
        expect(h.fetches).toEqual(['paste']);
        h.form.dispatchEvent(new Event('input', { bubbles: true }));
        await flush();
        expect(h.fetches).toEqual(['paste']);
    });

    it('fetches a challenge when the embedded one is missing or malformed', async () => {
        const h = harness('report', 'v1.report.garbage');
        h.queue.push(null);
        const controller = bind(h);
        await flush();
        expect(h.fetches).toEqual(['report']);
        expect(controller?.state).toBe('unavailable');
        expect(h.status()).toBe("the browser check couldn't run. you can still send the form, with lower limits. [ try again ]");
        h.form.requestSubmit();
        expect(h.sent).toEqual([{ challenge: '', nonce: '' }]);
    });

    it('refreshes register challenges like paste and report ones', async () => {
        const h = harness('register', REGISTER);
        const controller = bind(h);
        h.last().emit({ type: 'solved', nonce: '87360' });
        h.advance(595);
        const fresh = 'v1.register.17.1793427500.ERITFBUWFxgZGhscHR4fIA.0VTFwbhJl0DY_dX9H6uI74lGQJ7I-y1Z6_6jdyYy9bI';
        h.queue.push(parseChallenge(fresh));
        h.form.requestSubmit();
        await flush();
        expect(h.fetches).toEqual(['register']);
        expect(h.last().posted).toEqual([{ type: 'solve', challenge: fresh, bits: 17 }]);
        h.last().emit({ type: 'solved', nonce: '7' });
        await flush();
        expect(controller?.state).toBe('solved');
        expect(h.sent).toEqual([{ challenge: fresh, nonce: '7' }]);
    });

    it('ignores a challenge of another scope', async () => {
        const h = harness('report', FIRST);
        bind(h);
        await flush();
        expect(h.fetches).toEqual(['report']);
    });

    it('becomes unavailable when the worker cannot start', () => {
        const h = harness('paste', FIRST, { failWorker: true });
        const controller = bind(h);
        expect(controller?.state).toBe('unavailable');
        h.form.requestSubmit();
        expect(h.sent).toEqual([{ challenge: '', nonce: '' }]);
    });

    it('treats worker errors as failure', () => {
        const h = harness('paste', FIRST);
        const controller = bind(h);
        h.last().dispatchEvent(new Event('error'));
        expect(controller?.state).toBe('failed');
    });

    it('caps automatic refreshes', async () => {
        const h = harness('paste', FIRST);
        bind(h);
        for (let i = 0; i < MAX_REFRESHES + 5; i += 1) {
            h.last().emit({ type: 'solved', nonce: '1' });
            h.advance(600);
            h.queue.push(parseChallenge(SECOND));
            h.form.dispatchEvent(new Event('input', { bubbles: true }));
            h.advance(20);
            await flush();
        }
        expect(h.fetches.length).toBe(MAX_REFRESHES);
    });

    it('ignores forms without the SPEC fields', () => {
        mount('<form data-pow-scope="paste" data-pow-challenge="" data-pow-worker="/build/assets/a.js"></form><form data-pow-scope="comment"></form>');
        for (const form of document.querySelectorAll('form')) {
            expect(bindPowForm(form, harness('paste', FIRST).env)).toBeNull();
        }
    });
});

describe('fetchChallenge', () => {
    function respond(body: string, init: ResponseInit = {}): Response {
        return new Response(body, { status: 200, headers: { 'content-type': 'application/json' }, ...init });
    }

    it('requests the public endpoint without credentials or caching', async () => {
        const calls: [string, RequestInit | undefined][] = [];
        vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
            calls.push([url, init]);
            return respond(JSON.stringify({ challenge: SECOND, bits: 17, expires_at: '2026-10-31T09:10:00Z' }));
        });
        const challenge = await fetchChallenge('paste');
        expect(challenge?.raw).toBe(SECOND);
        expect(calls[0]?.[0]).toBe('/api/v1/pow/challenge?scope=paste');
        expect(calls[0]?.[1]).toMatchObject({ method: 'GET', credentials: 'omit', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer' });
    });

    it('rejects bad responses', async () => {
        const bodies: Response[] = [
            respond(JSON.stringify({ challenge: SECOND, bits: 18 })),
            respond(JSON.stringify({ challenge: FIRST.replace('.paste.', '.report.'), bits: 16 })),
            respond(JSON.stringify({ challenge: 'nope' })),
            respond('[]'),
            respond('not json'),
            respond(JSON.stringify({ challenge: SECOND, pad: 'x'.repeat(5000) })),
            respond(JSON.stringify({ challenge: SECOND }), { headers: { 'content-type': 'text/html' } }),
            respond(JSON.stringify({ error: { code: 'rate_limited' } }), { status: 429 }),
        ];
        for (const body of bodies) {
            vi.stubGlobal('fetch', async () => body);
            expect(await fetchChallenge('paste')).toBeNull();
        }
        vi.stubGlobal('fetch', async () => {
            throw new TypeError('network');
        });
        expect(await fetchChallenge('paste')).toBeNull();
    });
});
