import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { decodeDocument } from '../lib/intel-model';

type Listener = (event: MessageEvent<unknown>) => void;

const HERE = dirname(fileURLToPath(import.meta.url));
const WASM = readFileSync(resolve(HERE, '../../wasm/intel/doxland_intel_bg.wasm'));
const ASSET = { url: '/build/assets/intel-AAAAAAAAAAAA.wasm', integrity: `sha384-${'A'.repeat(64)}` };

async function loadWorker(fetcher: (url: string) => Promise<Response>): Promise<{ deliver: (data: unknown) => void; messages: unknown[]; next: () => Promise<unknown> }> {
    const messages: unknown[] = [];
    let listener: Listener | null = null;
    const waiting: ((message: unknown) => void)[] = [];
    vi.stubGlobal('__DOXLAND_WASM__', ASSET);
    vi.stubGlobal('location', { origin: 'https://doxland.test' });
    vi.stubGlobal('fetch', vi.fn(fetcher));
    vi.stubGlobal('postMessage', (message: unknown) => {
        messages.push(message);
        waiting.shift()?.(message);
    });
    vi.stubGlobal('addEventListener', (type: string, handler: Listener) => {
        if (type === 'message') {
            listener = handler;
        }
    });
    vi.resetModules();
    await import('./intel.worker');
    return {
        deliver: (data) => {
            const handler: Listener | null = listener;
            if (handler === null) {
                throw new Error('worker did not listen for messages');
            }
            handler(new MessageEvent('message', { data }));
        },
        messages,
        next: () =>
            new Promise((resolve) => {
                waiting.push(resolve);
            }),
    };
}

const serve = (url: string): Promise<Response> => Promise.resolve(url === `https://doxland.test${ASSET.url}` ? new Response(WASM) : new Response(null, { status: 404 }));

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('intel.worker', () => {
    it('analyzes one text with the pinned module and answers its document', async () => {
        const worker = await loadWorker(serve);
        const reply = worker.next();
        worker.deliver({ type: 'analyze', text: 'shopping list\n\n- bread\n- tea\n', title: 'list.txt', syntax: '', view: 'auto', highlight: true });
        const message = (await reply) as { type: string; json: string };
        expect(message.type).toBe('document');
        expect(decodeDocument(message.json, 'auto').stats.lines).toBe(4);
        expect(fetch).toHaveBeenCalledTimes(1);
        expect(vi.mocked(fetch).mock.calls[0]?.[1]).toMatchObject({ integrity: ASSET.integrity, credentials: 'same-origin', mode: 'same-origin', redirect: 'error' });
        worker.deliver({ type: 'analyze', text: 'x', title: '', syntax: '', view: 'auto', highlight: true });
        expect(worker.messages.at(-1)).toEqual({ type: 'failed', code: 'input' });
    });

    it('detects a syntax', async () => {
        const worker = await loadWorker(serve);
        const reply = worker.next();
        worker.deliver({ type: 'detect', text: '#!/usr/bin/env python3\nprint("hi")\n', title: '' });
        expect(await reply).toMatchObject({ type: 'detection', syntax: 'python', source: 'shebang' });
    });

    it('refuses malformed jobs and fails closed when the module cannot be loaded', async () => {
        const worker = await loadWorker(serve);
        worker.deliver({ type: 'analyze', text: 'x', title: '', syntax: 'cobol', view: 'auto', highlight: true });
        expect(worker.messages).toEqual([{ type: 'failed', code: 'input' }]);
        const broken = await loadWorker(() => Promise.resolve(new Response(null, { status: 500 })));
        const reply = broken.next();
        broken.deliver({ type: 'detect', text: 'x', title: '' });
        expect(await reply).toEqual({ type: 'failed', code: 'engine' });
        const corrupt = await loadWorker(() => Promise.resolve(new Response(new Uint8Array([0, 97, 115, 109, 9, 9, 9, 9]))));
        const failed = corrupt.next();
        corrupt.deliver({ type: 'detect', text: 'x', title: '' });
        expect(await failed).toEqual({ type: 'failed', code: 'engine' });
    });
});
