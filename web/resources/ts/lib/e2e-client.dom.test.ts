import { afterEach, describe, expect, it, vi } from 'vitest';

import { memoryKeyStore } from '../test/keystore';
import { loadE2eWasm, loadVectors } from '../test/vectors';
import { cryptoAvailable, failureOfTask, liveTasks, pinnedWorkerFactory, startTask, TaskCancelled, TaskFailed, terminateAll, type WorkerFactory, type WorkerLike } from './e2e-client';
import { E2eFailure, publicClass, PUBLIC_CLASSES, STRUCTURE_CODES } from './e2e-codes';
import { parseRequest, parseWorkerMessage, type TaskRequest } from './e2e-protocol';
import { failureMessage, runTask } from './e2e-tasks';
import { freshRandom, openPaste } from './e2e-v2';
import { allowWorkerBlob, validateScriptUrl } from './trusted-types';
import { loadPinnedWasm, pinnedWasmUrl } from './wasm-loader';

const SRI = `sha384-${'A'.repeat(64)}`;
const OPEN: TaskRequest = { type: 'open', envelopes: ['x'], revisions: [null], fragment: '', passphrase: null, now: 0, comments: [], history: null, keep: false, vault: null };

interface FakeWorker extends WorkerLike {
    readonly posted: unknown[];
    reply(data: unknown): void;
    fail(): void;
    readonly terminated: () => boolean;
}

function fakeWorker(): FakeWorker {
    const listeners = new Map<string, ((event: Event) => void)[]>();
    const posted: unknown[] = [];
    let terminated = false;
    return {
        posted,
        postMessage(message) {
            posted.push(message);
        },
        terminate() {
            terminated = true;
        },
        addEventListener(type, listener) {
            listeners.set(type, [...(listeners.get(type) ?? []), listener]);
        },
        reply(data) {
            for (const listener of listeners.get('message') ?? []) {
                listener(new MessageEvent('message', { data }));
            }
        },
        fail() {
            for (const listener of listeners.get('error') ?? []) {
                listener(new Event('error'));
            }
        },
        terminated: () => terminated,
    };
}

function factoryOf(worker: FakeWorker): WorkerFactory {
    return () => Promise.resolve(worker);
}

async function settle(): Promise<void> {
    await new Promise((resolve) => {
        setTimeout(resolve, 0);
    });
}

afterEach(() => {
    terminateAll();
});

describe('task runner', () => {
    it('delivers progress and the expected result, then terminates the worker', async () => {
        const worker = fakeWorker();
        const progress: unknown[] = [];
        const task = startTask(factoryOf(worker), OPEN, 'opened', (message) => progress.push(message));
        await settle();
        expect(worker.posted).toEqual([OPEN]);
        worker.reply({ type: 'progress', phase: 'kdf', done: 0, total: 1, memory: 65_536, passes: 3 });
        worker.reply({ type: 'opened', version: 1, mode: 0, documents: [{ content: 'x', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false, revision: 0, id: '' }], keys: null, comments: [], history: null, entry: null });
        const result = await task.result;
        expect(result.documents[0]?.content).toBe('x');
        expect(progress).toHaveLength(1);
        expect(worker.terminated()).toBe(true);
        expect(liveTasks()).toBe(0);
    });

    it('fails closed on a malformed, unexpected or error message', async () => {
        for (const send of [(w: FakeWorker) => w.reply({ type: 'opened' }), (w: FakeWorker) => w.reply({ type: 'token', token: 'x'.repeat(178) }), (w: FakeWorker) => w.fail(), (w: FakeWorker) => w.reply('raw')]) {
            const worker = fakeWorker();
            const task = startTask(factoryOf(worker), OPEN, 'opened');
            await settle();
            send(worker);
            const error = await task.result.then(
                () => null,
                (reason: unknown) => reason,
            );
            expect(error).toBeInstanceOf(TaskFailed);
            expect(failureOfTask(error)?.error).toBe('unavailable');
            expect(worker.terminated()).toBe(true);
        }
    });

    it('passes the worker failure class through and ignores messages after the end', async () => {
        const worker = fakeWorker();
        const task = startTask(factoryOf(worker), OPEN, 'opened');
        await settle();
        worker.reply({ type: 'failed', error: 'need_passphrase', field: null, pin: false });
        worker.reply({ type: 'failed', error: 'failed', field: null, pin: false });
        expect(failureOfTask(await task.result.catch((error: unknown) => error))).toEqual({ type: 'failed', error: 'need_passphrase', field: null, pin: false });
    });

    it('cancels and terminates every live worker on pagehide', async () => {
        const worker = fakeWorker();
        const task = startTask(factoryOf(worker), OPEN, 'opened');
        await settle();
        expect(liveTasks()).toBe(1);
        dispatchEvent(new Event('pagehide'));
        const error = await task.result.catch((reason: unknown) => reason);
        expect(error).toBeInstanceOf(TaskCancelled);
        expect(failureOfTask(error)).toBeNull();
        expect(worker.terminated()).toBe(true);
        const late = fakeWorker();
        let release: (worker: WorkerLike) => void = () => undefined;
        const pending = startTask(() => new Promise<WorkerLike>((resolve) => (release = resolve)), OPEN, 'opened');
        const cancelled = pending.result.catch((reason: unknown) => reason);
        pending.cancel();
        expect(await cancelled).toBeInstanceOf(TaskCancelled);
        release(late);
        await settle();
        expect(late.terminated()).toBe(true);
        expect(late.posted).toEqual([]);
    });
});

describe('pinned worker factory', () => {
    it('fetches the script with its integrity, starts it from a revoked Blob URL and allows nothing else', async () => {
        const calls: [string, RequestInit][] = [];
        vi.stubGlobal('fetch', (input: string, init: RequestInit) => {
            calls.push([input, init]);
            return Promise.resolve(new Response('postMessage(1)', { status: 200 }));
        });
        const constructed: unknown[][] = [];
        class StubWorker {
            constructor(...args: unknown[]) {
                constructed.push(args);
            }
        }
        vi.stubGlobal('Worker', StubWorker);
        const revoked: string[] = [];
        vi.spyOn(URL, 'createObjectURL').mockReturnValue(`blob:${location.origin}/1234`);
        vi.spyOn(URL, 'revokeObjectURL').mockImplementation((url) => void revoked.push(url));
        expect(await pinnedWorkerFactory({ url: '/build/assets/e2e.worker-abc.js', integrity: SRI }, 'doxland-e2e')()).toBeInstanceOf(StubWorker);
        expect(calls[0]?.[0]).toBe(`${location.origin}/build/assets/e2e.worker-abc.js`);
        expect(calls[0]?.[1]).toMatchObject({ integrity: SRI, credentials: 'same-origin', mode: 'same-origin', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer' });
        expect(constructed[0]?.[0]).toBe(`blob:${location.origin}/1234`);
        expect(constructed[0]?.[1]).toEqual({ type: 'module', name: 'doxland-e2e' });
        expect(revoked).toEqual([`blob:${location.origin}/1234`]);
        expect(() => validateScriptUrl(`blob:${location.origin}/1234`, location.origin)).toThrow(TypeError);
    });

    it('refuses unpinned or foreign scripts before fetching', async () => {
        const fetchSpy = vi.fn();
        vi.stubGlobal('fetch', fetchSpy);
        for (const script of [
            { url: 'https://evil.example/build/assets/x.js', integrity: SRI },
            { url: '/build/assets/x.js?v=1', integrity: SRI },
            { url: '/build/assets/x.js', integrity: 'sha256-abc' },
            { url: '/other/x.js', integrity: SRI },
        ]) {
            await expect(pinnedWorkerFactory(script, 'x')()).rejects.toBeInstanceOf(TaskFailed);
        }
        expect(fetchSpy).not.toHaveBeenCalled();
    });

    it('accepts only registered Blob URLs of this origin in the Trusted Types policy', () => {
        const url = `blob:${location.origin}/abcd`;
        expect(() => validateScriptUrl(url, location.origin)).toThrow(TypeError);
        const release = allowWorkerBlob(url);
        expect(validateScriptUrl(url, location.origin)).toBe(url);
        expect(() => validateScriptUrl(url, 'https://other.example')).toThrow(TypeError);
        release();
        expect(() => validateScriptUrl(url, location.origin)).toThrow(TypeError);
    });

    it('requires every capability', () => {
        vi.stubGlobal('Worker', class {});
        vi.stubGlobal('isSecureContext', true);
        expect(cryptoAvailable()).toBe(true);
        vi.stubGlobal('isSecureContext', false);
        expect(cryptoAvailable()).toBe(false);
        vi.stubGlobal('isSecureContext', true);
        vi.stubGlobal('WebAssembly', undefined);
        expect(cryptoAvailable()).toBe(false);
    });
});

describe('wasm loader', () => {
    it('pins the module URL and integrity', async () => {
        expect(pinnedWasmUrl({ url: '/build/assets/e2e-x.wasm', integrity: SRI }, 'https://doxland.test')).toBe('https://doxland.test/build/assets/e2e-x.wasm');
        for (const asset of [
            { url: 'https://evil.example/build/assets/e2e.wasm', integrity: SRI },
            { url: '/build/assets/e2e.js', integrity: SRI },
            { url: '/build/assets/e2e.wasm#x', integrity: SRI },
            { url: '/build/assets/e2e.wasm', integrity: 'sha384-short' },
        ]) {
            expect(() => pinnedWasmUrl(asset, 'https://doxland.test')).toThrow(E2eFailure);
        }
        const seen: RequestInit[] = [];
        const bytes = await loadPinnedWasm({ url: '/build/assets/e2e-x.wasm', integrity: SRI }, 'https://doxland.test', (_, init) => {
            seen.push(init);
            return Promise.resolve(new Response(new Uint8Array([0, 97, 115, 109])));
        });
        expect(bytes.byteLength).toBe(4);
        expect(seen[0]).toMatchObject({ integrity: SRI, mode: 'same-origin', redirect: 'error' });
        await expect(loadPinnedWasm({ url: '/build/assets/e2e-x.wasm', integrity: SRI }, 'https://doxland.test', () => Promise.reject(new TypeError('integrity')))).rejects.toBeInstanceOf(E2eFailure);
        await expect(loadPinnedWasm({ url: '/build/assets/e2e-x.wasm', integrity: SRI }, 'https://doxland.test', () => Promise.resolve(new Response('', { status: 404 })))).rejects.toBeInstanceOf(E2eFailure);
    });
});

describe('protocol', () => {
    it('accepts exactly the request shapes and bounds', () => {
        expect(parseRequest(OPEN)).toEqual(OPEN);
        const bad: unknown[] = [
            { ...OPEN, extra: 1 },
            { ...OPEN, envelopes: [] },
            { ...OPEN, envelopes: ['a', 'b', 'c'] },
            { ...OPEN, revisions: [] },
            { ...OPEN, revisions: [100] },
            { ...OPEN, fragment: 'x'.repeat(8193) },
            { ...OPEN, passphrase: 'x'.repeat(4097) },
            { ...OPEN, now: -1 },
            { ...OPEN, history: [] },
            { ...OPEN, keep: 'yes' },
            { type: 'seal_first', input: { content: '', title: '', syntax: 'Rust', expiresAt: 0, burnAfterRead: false }, mode: 1, passphrase: null, cost: null },
            { type: 'seal_first', input: { content: '', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 2, passphrase: 'p', cost: { m: 65_537, t: 3 } },
            { type: 'seal_first', input: { content: '', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 2, passphrase: 'p', cost: { m: 1_048_576, t: 5 } },
            { type: 'seal_first', input: { content: '', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 4, passphrase: null, cost: null },
            { type: 'seal_next', input: { content: '', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, previous: 'x', keys: { base: 'k', salt: new Uint8Array(32), context: new Uint8Array(45) } },
            { type: 'review_open', token: 'x', envelope: 'a', comment: 'b' },
            { type: 'review_open', token: 'x', envelope: null, comment: null },
            { type: 'review_open', token: 'x', envelope: 'a', comment: null, now: 0 },
            { type: 'unknown' },
            null,
            'open',
        ];
        for (const value of bad) {
            expect(parseRequest(value), JSON.stringify(value)?.slice(0, 100)).toBeNull();
        }
    });

    it('accepts only result shapes the page expects', () => {
        expect(parseWorkerMessage({ type: 'failed', error: 'bad_input', field: 'title', pin: false })).not.toBeNull();
        const bad: unknown[] = [
            { type: 'failed', error: 'decrypt', field: null, pin: false },
            { type: 'failed', error: 'failed', field: 'decrypt', pin: false },
            { type: 'progress', phase: 'other', done: 0, total: 0, memory: 0, passes: 0 },
            { type: 'sealed', armored: 'a b', id: 'x', revision: 0, fragment: '', keys: null },
            { type: 'token', token: 'short' },
            { type: 'comment_sealed', armored: 'short', text: '' },
            { type: 'opened', version: 2, mode: 1, documents: [], keys: null, comments: [], history: null },
            { type: 'opened', version: 1, mode: 0, documents: [{ content: 'x', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false, revision: 0, id: '' }], keys: { base: null, salt: null, context: null }, comments: [], history: null },
            { type: 'reviewed', document: null, comment: null },
        ];
        for (const value of bad) {
            expect(parseWorkerMessage(value), JSON.stringify(value)).toBeNull();
        }
    });
});

describe('tasks', () => {
    it('never lets an internal code or detail leave the worker', () => {
        for (const code of [...STRUCTURE_CODES, 'decrypt', 'history', 'link', 'memory', 'entropy'] as const) {
            const message = failureMessage(new E2eFailure(code));
            expect(PUBLIC_CLASSES).toContain(message.error);
            expect(message.error).toBe(publicClass(code));
            expect(message.field).toBeNull();
        }
        expect(failureMessage(new E2eFailure('title'))).toEqual({ type: 'failed', error: 'bad_input', field: 'title', pin: false });
        expect(failureMessage(new Error('secret detail'))).toEqual({ type: 'failed', error: 'failed', field: null, pin: false });
    });

    it('refuses creation costs outside the offered presets', async () => {
        loadE2eWasm();
        const error = await runTask(
            { subtle: crypto.subtle, random: freshRandom, progress: () => undefined, keys: memoryKeyStore() },
            { type: 'seal_first', input: { content: 'x', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, mode: 2, passphrase: 'pass', cost: { m: 32_768, t: 2 }, vault: null },
        ).catch((reason: unknown) => reason);
        expect(failureMessage(error)).toEqual({ type: 'failed', error: 'bad_input', field: 'params', pin: false });
    });

    it('flags a pin mismatch so the page can fetch the pinned revision, before any key work', async () => {
        loadE2eWasm();
        const { main } = loadVectors();
        const item = main.pastes.find((entry) => entry.name === 'key_passphrase_min');
        const progress: unknown[] = [];
        const error = await runTask(
            { subtle: crypto.subtle, random: freshRandom, progress: (message) => progress.push(message), keys: memoryKeyStore() },
            { ...OPEN, envelopes: [item?.armored ?? ''], fragment: `${item?.fragment ?? ''}&h2=qq3xTVQndg992FjDceNV13t4K3UI_nAMG-MBuStfgT0`, passphrase: 'wrong' },
        ).catch((reason: unknown) => reason);
        expect(failureMessage(error)).toEqual({ type: 'failed', error: 'failed', field: null, pin: true });
        expect(progress).toEqual([]);
        const opened = await openPaste(crypto.subtle, item?.armored ?? '', item?.fragment ?? '', item?.passphrase ?? null, 0);
        expect(opened.version).toBe(2);
    });
});
