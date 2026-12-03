import type { WorkerFactory, WorkerLike } from '../lib/e2e-client';

export type Responder = (request: unknown) => unknown;

export interface ScriptedWorkers {
    readonly factory: WorkerFactory;
    readonly requests: unknown[];
    readonly terminated: () => number;
}

export function scriptedWorkers(responders: readonly (Responder | null)[]): ScriptedWorkers {
    const requests: unknown[] = [];
    let terminated = 0;
    let index = 0;
    const factory: WorkerFactory = () => {
        const respond = responders[index] ?? null;
        index += 1;
        const listeners: ((event: Event) => void)[] = [];
        const worker: WorkerLike = {
            postMessage(message) {
                requests.push(structuredClone(message));
                if (respond !== null) {
                    queueMicrotask(() => {
                        for (const listener of listeners) {
                            listener(new MessageEvent('message', { data: respond(message) }));
                        }
                    });
                }
            },
            terminate() {
                terminated += 1;
            },
            addEventListener(type, listener) {
                if (type === 'message') {
                    listeners.push(listener);
                }
            },
        };
        return Promise.resolve(worker);
    };
    return { factory, requests, terminated: () => terminated };
}
