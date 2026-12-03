import { checkStale } from '../nav/pages';
import { parseWorkerMessage, type TaskFailure, type TaskProgress, type TaskRequest, type TaskResult } from './e2e-protocol';
import { trackTask } from './page-tasks';
import { allowWorkerBlob, trustedScriptUrl } from './trusted-types';

export interface PinnedScript {
    readonly url: string;
    readonly integrity: string;
}

export interface WorkerLike {
    postMessage(message: unknown, transfer?: Transferable[]): void;
    terminate(): void;
    addEventListener(type: 'message' | 'error' | 'messageerror', listener: (event: Event) => void): void;
}

export type WorkerFactory = () => Promise<WorkerLike>;

export class TaskCancelled extends Error {
    constructor() {
        super('cancelled');
        this.name = 'TaskCancelled';
    }
}

export class TaskFailed extends Error {
    constructor(readonly failure: TaskFailure) {
        super(failure.error);
        this.name = 'TaskFailed';
    }
}

export type RunningTask<T extends TaskResult['type']> = RunningWorker<Extract<TaskResult, { type: T }>>;

const SCRIPT_PATH = /^\/build\/assets\/[A-Za-z0-9._-]+\.js$/;
const SRI = /^sha384-[A-Za-z0-9+/]{64}$/;
const MAX_WORKER_BYTES = 4_194_304;
const UNAVAILABLE: TaskFailure = { type: 'failed', error: 'unavailable', field: null, pin: false };
const live = new Set<() => void>();
let pagehideBound = false;

function bindPagehide(): void {
    if (pagehideBound || typeof addEventListener !== 'function') {
        return;
    }
    pagehideBound = true;
    addEventListener('pagehide', () => {
        terminateAll();
    });
}

export function terminateAll(): void {
    for (const stop of [...live]) {
        stop();
    }
}

export function liveTasks(): number {
    return live.size;
}

export function cryptoAvailable(): boolean {
    return (
        typeof Worker === 'function' &&
        typeof WebAssembly === 'object' &&
        typeof Blob === 'function' &&
        typeof URL.createObjectURL === 'function' &&
        typeof globalThis.isSecureContext === 'boolean' &&
        globalThis.isSecureContext &&
        typeof crypto === 'object' &&
        typeof crypto.subtle === 'object'
    );
}

function checkedScript(script: PinnedScript, origin: string): string {
    const url = new URL(script.url, origin);
    if (url.origin !== origin || !SCRIPT_PATH.test(url.pathname) || url.search !== '' || url.hash !== '' || !SRI.test(script.integrity)) {
        throw new TaskFailed(UNAVAILABLE);
    }
    return url.href;
}

export function pinnedWorkerFactory(script: PinnedScript, name: string): WorkerFactory {
    return async () => {
        let source: ArrayBuffer;
        try {
            const response = await fetch(checkedScript(script, location.origin), {
                integrity: script.integrity,
                credentials: 'same-origin',
                mode: 'same-origin',
                cache: 'no-store',
                redirect: 'error',
                referrerPolicy: 'no-referrer',
            });
            if (!response.ok) {
                if (response.status === 404) {
                    checkStale(new URL(response.url || script.url, location.origin).pathname);
                }
                throw new TaskFailed(UNAVAILABLE);
            }
            source = await response.arrayBuffer();
        } catch {
            throw new TaskFailed(UNAVAILABLE);
        }
        if (source.byteLength === 0 || source.byteLength > MAX_WORKER_BYTES) {
            throw new TaskFailed(UNAVAILABLE);
        }
        const url = URL.createObjectURL(new Blob([source], { type: 'text/javascript' }));
        const release = allowWorkerBlob(url);
        try {
            const created: unknown = Reflect.construct(Worker, [trustedScriptUrl(url), { type: 'module', name }]);
            if (!(created instanceof Worker)) {
                throw new TaskFailed(UNAVAILABLE);
            }
            return created;
        } catch {
            throw new TaskFailed(UNAVAILABLE);
        } finally {
            release();
            URL.revokeObjectURL(url);
        }
    };
}

export interface RunningWorker<R> {
    readonly result: Promise<R>;
    cancel(): void;
}

export type WorkerReply<R> = { readonly kind: 'result'; readonly value: R } | { readonly kind: 'progress'; readonly value: TaskProgress } | { readonly kind: 'failed'; readonly value: TaskFailure } | null;

export function runWorker<R>(factory: WorkerFactory, request: unknown, read: (data: unknown) => WorkerReply<R>, onProgress: (progress: TaskProgress) => void = () => undefined, transfer: Transferable[] = []): RunningWorker<R> {
    bindPagehide();
    let worker: WorkerLike | null = null;
    let settled = false;
    let resolveResult: (value: R) => void = () => undefined;
    let rejectResult: (reason: unknown) => void = () => undefined;
    const result = new Promise<R>((resolve, reject) => {
        resolveResult = resolve;
        rejectResult = reject;
    });
    const finish = (outcome: { readonly ok: R } | { readonly error: unknown }): void => {
        if (settled) {
            return;
        }
        settled = true;
        live.delete(stop);
        untrack();
        worker?.terminate();
        worker = null;
        if ('ok' in outcome) {
            resolveResult(outcome.ok);
        } else {
            rejectResult(outcome.error);
        }
    };
    const stop = (): void => {
        finish({ error: new TaskCancelled() });
    };
    live.add(stop);
    const untrack = trackTask(stop, 'page');
    factory().then(
        (created) => {
            if (settled) {
                created.terminate();
                return;
            }
            worker = created;
            created.addEventListener('message', (event) => {
                const reply = event instanceof MessageEvent ? read(event.data) : null;
                if (reply === null) {
                    finish({ error: new TaskFailed(UNAVAILABLE) });
                } else if (reply.kind === 'progress') {
                    if (!settled) {
                        onProgress(reply.value);
                    }
                } else if (reply.kind === 'failed') {
                    finish({ error: new TaskFailed(reply.value) });
                } else {
                    finish({ ok: reply.value });
                }
            });
            created.addEventListener('error', () => {
                finish({ error: new TaskFailed(UNAVAILABLE) });
            });
            created.addEventListener('messageerror', () => {
                finish({ error: new TaskFailed(UNAVAILABLE) });
            });
            try {
                created.postMessage(request, transfer);
            } catch {
                finish({ error: new TaskFailed(UNAVAILABLE) });
            }
        },
        (error: unknown) => {
            finish({ error: error instanceof TaskFailed ? error : new TaskFailed(UNAVAILABLE) });
        },
    );
    return { result, cancel: stop };
}

export function startTask<T extends TaskResult['type']>(factory: WorkerFactory, request: TaskRequest, expected: T, onProgress: (progress: TaskProgress) => void = () => undefined): RunningTask<T> {
    const isExpected = (message: TaskResult): message is Extract<TaskResult, { type: T }> => message.type === expected;
    return runWorker(
        factory,
        request,
        (data): WorkerReply<Extract<TaskResult, { type: T }>> => {
            const message = parseWorkerMessage(data);
            if (message === null) {
                return null;
            }
            if (message.type === 'progress') {
                return { kind: 'progress', value: message };
            }
            if (message.type === 'failed') {
                return { kind: 'failed', value: message };
            }
            return isExpected(message) ? { kind: 'result', value: message } : null;
        },
        onProgress,
    );
}

export function failureOfTask(error: unknown): TaskFailure | null {
    if (error instanceof TaskCancelled) {
        return null;
    }
    return error instanceof TaskFailed ? error.failure : UNAVAILABLE;
}
