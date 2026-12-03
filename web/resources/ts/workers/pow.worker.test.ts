import { afterEach, describe, expect, it, vi } from 'vitest';

import vectors from '../../../../docs/vectors/pow.json';

type Listener = (event: MessageEvent<unknown>) => void;

async function loadWorker(): Promise<{ deliver: (data: unknown) => void; messages: unknown[]; settled: () => Promise<void> }> {
    const messages: unknown[] = [];
    let listener: Listener | null = null;
    let notify: (() => void) | null = null;
    vi.stubGlobal('isSecureContext', true);
    vi.stubGlobal('postMessage', (message: unknown) => {
        messages.push(message);
        if (typeof message === 'object' && message !== null && Reflect.get(message, 'type') !== 'progress') {
            notify?.();
        }
    });
    vi.stubGlobal('addEventListener', (type: string, handler: Listener) => {
        if (type === 'message') {
            listener = handler;
        }
    });
    vi.resetModules();
    await import('./pow.worker');
    return {
        deliver: (data) => {
            const handler: Listener | null = listener;
            if (handler === null) {
                throw new Error('worker did not listen for messages');
            }
            handler(new MessageEvent('message', { data }));
        },
        messages,
        settled: () =>
            new Promise<void>((resolve) => {
                notify = resolve;
            }),
    };
}

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('pow.worker', () => {
    it('answers a solve message with the first valid nonce', async () => {
        const vector = vectors.valid[2];
        if (vector === undefined) {
            throw new Error('missing vector');
        }
        const worker = await loadWorker();
        const done = worker.settled();
        worker.deliver({ type: 'solve', challenge: vector.challenge, bits: vector.bits });
        await done;
        const final = worker.messages.at(-1);
        expect(final).toEqual({ type: 'solved', nonce: vector.solution_nonce });
        for (const message of worker.messages.slice(0, -1)) {
            expect(message).toMatchObject({ type: 'progress' });
        }
    });

    it('rejects a malformed message', async () => {
        const worker = await loadWorker();
        worker.deliver({ type: 'solve', challenge: 'x', bits: 99 });
        expect(worker.messages).toEqual([{ type: 'failed' }]);
    });

    it('refuses a second job instead of mixing two challenges', async () => {
        const vector = vectors.valid[0];
        if (vector === undefined) {
            throw new Error('missing vector');
        }
        const worker = await loadWorker();
        worker.deliver({ type: 'solve', challenge: vector.challenge, bits: vector.bits });
        worker.deliver({ type: 'solve', challenge: vector.challenge, bits: vector.bits });
        expect(worker.messages).toContainEqual({ type: 'failed' });
        await vi.waitFor(
            () => {
                expect(worker.messages).toContainEqual({ type: 'solved', nonce: vector.solution_nonce });
            },
            { timeout: 10_000 },
        );
    });
});
