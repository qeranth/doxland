import type { WorkerFactory, WorkerLike } from '../lib/e2e-client';
import { E2eFailure } from '../lib/e2e-codes';
import { parseRequest } from '../lib/e2e-protocol';
import { failureMessage, runTask } from '../lib/e2e-tasks';
import { freshRandom } from '../lib/e2e-v2';
import { memoryKeyStore, type MemoryKeyStore } from './keystore';
import { loadE2eWasm } from './vectors';

export interface InProcessWorkers {
    readonly factory: WorkerFactory;
    readonly requests: unknown[];
    readonly terminated: () => number;
    readonly live: () => number;
    readonly keys: MemoryKeyStore;
}

type Listener = (event: Event) => void;

export function inProcessWorkers(transform: (request: unknown) => unknown = (request) => request, keys: MemoryKeyStore = memoryKeyStore()): InProcessWorkers {
    loadE2eWasm();
    const requests: unknown[] = [];
    let terminated = 0;
    let live = 0;
    const factory: WorkerFactory = async () => {
        const listeners = new Map<string, Listener[]>();
        let stopped = false;
        live += 1;
        const emit = (type: string, data: unknown): void => {
            if (stopped) {
                return;
            }
            for (const listener of listeners.get(type) ?? []) {
                listener(new MessageEvent(type, { data: structuredClone(data) }));
            }
        };
        const worker: WorkerLike = {
            postMessage(message) {
                const cloned: unknown = structuredClone(message);
                requests.push(cloned);
                const request = parseRequest(transform(cloned));
                setTimeout(() => {
                    if (request === null) {
                        emit('message', failureMessage(new E2eFailure('unsupported')));
                        return;
                    }
                    runTask({ subtle: crypto.subtle, random: freshRandom, progress: (progress) => emit('message', progress), keys }, request).then(
                        (result) => emit('message', result),
                        (error: unknown) => emit('message', failureMessage(error)),
                    );
                }, 0);
            },
            terminate() {
                if (!stopped) {
                    stopped = true;
                    terminated += 1;
                    live -= 1;
                }
            },
            addEventListener(type, listener) {
                listeners.set(type, [...(listeners.get(type) ?? []), listener]);
            },
        };
        return worker;
    };
    return { factory, requests, terminated: () => terminated, live: () => live, keys };
}

export async function until(check: () => boolean, timeoutMs = 60_000): Promise<void> {
    const started = Date.now();
    while (!check()) {
        if (Date.now() - started > timeoutMs) {
            throw new Error('condition not reached');
        }
        await new Promise((resolve) => {
            setTimeout(resolve, 5);
        });
    }
}
