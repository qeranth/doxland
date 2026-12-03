import { TaskCancelled, type WorkerFactory, type WorkerLike } from './e2e-client';
import { readCapped, type Fetcher } from './http';
import { trackTask } from './page-tasks';
import { MAX_NET_BODY, MAX_REPLY_BYTES, NET_PATH, parseFromWorker, type DmResult, type DmTask, type DmVault, type NetMethod } from './dm-protocol';

export const DM_TASK_MS = 180_000;
const NET_TIMEOUT_MS = 30_000;

export type DmScope = 'page' | 'shell';
const JSON_TYPE = /^application\/json[ \t]*(?:;|$)/i;

export class DmError extends Error {
    constructor(readonly code: string) {
        super(code);
        this.name = 'DmError';
    }
}

export interface DmEnvironment {
    readonly factory: WorkerFactory;
    readonly fetcher: Fetcher;
    readonly csrf: () => string | null;
    readonly vault: () => DmVault | null;
    readonly me: string;
}

export async function relay(fetcher: Fetcher, csrf: string | null, method: NetMethod, path: string, body: unknown): Promise<{ readonly status: number; readonly body: unknown }> {
    if (!NET_PATH.test(path) || path.includes('//') || path.includes('..')) {
        return { status: 400, body: null };
    }
    const headers: Record<string, string> = { Accept: 'application/json' };
    let payload: string | undefined;
    if (method !== 'GET' && method !== 'DELETE') {
        payload = JSON.stringify(body ?? {});
        if (payload.length > MAX_NET_BODY) {
            return { status: 413, body: null };
        }
        headers['Content-Type'] = 'application/json';
    }
    if (method !== 'GET') {
        if (csrf === null) {
            return { status: 419, body: null };
        }
        headers['X-CSRF-Token'] = csrf;
    }
    let response: Response;
    try {
        response = await fetcher(path, { method, mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer', headers, ...(payload === undefined ? {} : { body: payload }), signal: AbortSignal.timeout(NET_TIMEOUT_MS) });
    } catch {
        return { status: 0, body: null };
    }
    if (!JSON_TYPE.test(response.headers.get('content-type') ?? '')) {
        await response.body?.cancel().catch(() => undefined);
        return { status: response.status, body: null };
    }
    const read = await readCapped(response, MAX_REPLY_BYTES);
    if (read.kind !== 'text') {
        return { status: read.kind === 'interrupted' ? 0 : response.status, body: null };
    }
    try {
        return { status: response.status, body: read.text === '' ? null : JSON.parse(read.text) };
    } catch {
        return { status: response.status, body: null };
    }
}

export function runDm(env: DmEnvironment, task: DmTask, timeoutMs = DM_TASK_MS, scope: DmScope = 'page'): Promise<DmResult> {
    const vault = env.vault();
    if (vault === null) {
        return Promise.reject(new DmError('dm_locked'));
    }
    return new Promise<DmResult>((resolve, reject) => {
        let worker: WorkerLike | null = null;
        let settled = false;
        const finish = (outcome: { readonly ok: DmResult } | { readonly error: DmError }): void => {
            if (settled) {
                return;
            }
            settled = true;
            clearTimeout(timer);
            untrack();
            removeEventListener('pagehide', stop);
            worker?.terminate();
            worker = null;
            if ('ok' in outcome) {
                resolve(outcome.ok);
            } else {
                reject(outcome.error);
            }
        };
        const stop = (): void => {
            finish({ error: new DmError('cancelled') });
        };
        const timer = setTimeout(() => {
            finish({ error: new DmError('timeout') });
        }, timeoutMs);
        addEventListener('pagehide', stop);
        const untrack = scope === 'page' ? trackTask(stop, task.kind === 'send' || task.kind === 'resend' ? 'send' : 'page') : () => undefined;
        env.factory().then(
            (created) => {
                if (settled) {
                    created.terminate();
                    return;
                }
                worker = created;
                created.addEventListener('message', (event) => {
                    const message = parseFromWorker(event instanceof MessageEvent ? event.data : null);
                    if (message === null) {
                        finish({ error: new DmError('unsupported') });
                        return;
                    }
                    if (message.type === 'result') {
                        finish({ ok: message.result });
                        return;
                    }
                    if (message.type === 'failed') {
                        finish({ error: new DmError(message.code) });
                        return;
                    }
                    void relay(env.fetcher, env.csrf(), message.method, message.path, message.body).then((reply) => {
                        if (!settled) {
                            created.postMessage({ type: 'net_reply', id: message.id, status: reply.status, body: reply.body });
                        }
                    });
                });
                for (const type of ['error', 'messageerror'] as const) {
                    created.addEventListener(type, () => {
                        finish({ error: new DmError('unsupported') });
                    });
                }
                created.postMessage({ type: 'task', vault, me: env.me, task });
            },
            (error: unknown) => {
                finish({ error: new DmError(error instanceof TaskCancelled ? 'cancelled' : 'unsupported') });
            },
        );
    });
}

