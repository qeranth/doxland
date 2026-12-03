import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { beforeAll, describe, expect, it } from 'vitest';

import type { WorkerFactory, WorkerLike } from './e2e-client';
import { createMediaClient, PhotoError } from './media-client';
import { parseResponse, ROLES, type MediaJob, type Op, type Role } from './media-frame';
import { instantiateMedia, runJob, type MediaExports } from './media-runtime';

interface MediaCase {
    readonly name: string;
    readonly op: number;
    readonly role: number;
    readonly orientation: number;
    readonly cols: number;
    readonly request: string;
    readonly expect: { readonly status: string; readonly response_len: number; readonly response_sha256: string; readonly result?: Readonly<Record<string, unknown>> };
}

interface MediaVectors {
    readonly cases: readonly MediaCase[];
    readonly refusals: readonly MediaCase[];
}

const HERE = dirname(fileURLToPath(import.meta.url));
const vectors = JSON.parse(readFileSync(resolve(HERE, '../../../../docs/vectors/media-v1.json'), 'utf8')) as MediaVectors;
let media: MediaExports;

function job(item: MediaCase): MediaJob {
    return { op: Number(item.op) as Op, role: Number(item.role) as Role, orientation: Number(item.orientation), cols: Number(item.cols) };
}

beforeAll(async () => {
    const bytes = readFileSync(resolve(HERE, '../../wasm/media/doxland_media.wasm'));
    media = await instantiateMedia(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
});

describe('media module through the client runtime (MEDIA §10)', () => {
    it('reproduces every response of media-v1.json byte for byte and parses it strictly', () => {
        for (const item of [...vectors.cases, ...vectors.refusals]) {
            const request = Uint8Array.from(Buffer.from(item.request, 'base64'));
            const response = runJob(media, request);
            expect(response.length, item.name).toBe(Number(item.expect.response_len));
            expect(createHash('sha256').update(response).digest('hex'), item.name).toBe(item.expect.response_sha256);
            const outcome = parseResponse(response, job(item));
            if (item.expect.status === 'ok') {
                expect(outcome.ok, item.name).toBe(true);
            } else {
                expect(outcome, item.name).toEqual({ ok: false, status: item.expect.status });
            }
            if (outcome.ok && outcome.result.op === 'probe' && item.expect.result !== undefined) {
                expect([outcome.result.width, outcome.result.height, outcome.result.format], item.name).toEqual([Number(item.expect.result['width']), Number(item.expect.result['height']), Number(item.expect.result['format'])]);
            }
        }
    });
});

interface InProcess {
    readonly factory: WorkerFactory;
    readonly peak: () => number;
}

function inProcess(silent = false): InProcess {
    let live = 0;
    let peak = 0;
    const factory: WorkerFactory = () => {
        const listeners: ((event: Event) => void)[] = [];
        let open = true;
        live += 1;
        peak = Math.max(peak, live);
        const worker: WorkerLike = {
            postMessage(message) {
                const frame: unknown = typeof message === 'object' && message !== null ? Reflect.get(message, 'frame') : null;
                if (silent || !(frame instanceof ArrayBuffer)) {
                    return;
                }
                setTimeout(() => {
                    if (!open) {
                        return;
                    }
                    const response = runJob(media, new Uint8Array(frame));
                    for (const listener of listeners) {
                        listener(new MessageEvent('message', { data: { type: 'result', frame: response.buffer } }));
                    }
                }, 5);
            },
            terminate() {
                if (open) {
                    open = false;
                    live -= 1;
                }
            },
            addEventListener(type, listener) {
                if (type === 'message') {
                    listeners.push(listener);
                }
            },
        };
        return Promise.resolve(worker);
    };
    return { factory, peak: () => peak };
}

function inputOf(name: string): Uint8Array {
    const item = vectors.cases.find((entry) => entry.name === name);
    if (item === undefined) {
        throw new Error(name);
    }
    return Uint8Array.from(Buffer.from(item.request, 'base64')).subarray(22);
}

describe('media client over a worker running the media module', () => {
    it('probes, strips, transcodes and draws ASCII with no more workers than allowed', async () => {
        const worker = inProcess();
        const client = createMediaClient(worker.factory, { maxWorkers: 2 });
        const input = inputOf('jpeg-baseline probe');
        const [probe, stripped, transcoded, ascii] = await Promise.all([client.probe(input), client.strip(input), client.transcode(input, ROLES.publicPaste), client.ascii(input, 9999)]);
        expect([probe.format, probe.containerLen]).toEqual([1, input.length]);
        expect(stripped.op).toBe('strip');
        expect(transcoded.variants.length).toBeGreaterThan(0);
        expect([ascii.cols, ascii.text.split('\n')[0]?.length]).toEqual([160, 160]);
        expect(worker.peak()).toBe(2);
        expect(client.running()).toBe(0);
    });

    it('refuses input over the limit before starting a worker and turns refusals into reasons', async () => {
        const worker = inProcess();
        const client = createMediaClient(worker.factory);
        await expect(client.probe(new Uint8Array(0))).rejects.toEqual(new PhotoError('too_large'));
        expect(worker.peak()).toBe(0);
        await expect(client.probe(Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8))).rejects.toBeInstanceOf(PhotoError);
    });

    it('stops a job on cancel and on timeout', async () => {
        const silent = inProcess(true);
        const client = createMediaClient(silent.factory, { timeoutMs: 30 });
        await expect(client.probe(inputOf('png-rgb probe'))).rejects.toEqual(new PhotoError('timeout'));
        const controller = new AbortController();
        const pending = createMediaClient(silent.factory).probe(inputOf('png-rgb probe'), controller.signal);
        setTimeout(() => {
            controller.abort();
        }, 5);
        await expect(pending).rejects.toEqual(new PhotoError('cancelled'));
        controller.abort();
        await expect(client.probe(inputOf('png-rgb probe'), controller.signal)).rejects.toEqual(new PhotoError('cancelled'));
    });
});
