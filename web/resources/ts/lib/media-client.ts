import { runWorker, TaskCancelled, type WorkerFactory, type WorkerReply } from './e2e-client';
import type { TaskFailure } from './e2e-protocol';
import { ASCII_MAX_COLS, ASCII_MIN_COLS, failureOfStatus, MediaFrameError, OPS, parseResponse, requestFrame, ROLES, type Ascii, type MediaJob, type MediaResult, type PhotoFailure, type Probe, type Role, type Stripped, type Transcoded } from './media-frame';
import { parseMediaReply } from './media-protocol';

export const MEDIA_TIMEOUT_MS = 60_000;
export const MEDIA_MAX_WORKERS = 2;

export class PhotoError extends Error {
    constructor(readonly failure: PhotoFailure | 'cancelled') {
        super(failure);
        this.name = 'PhotoError';
    }
}

export interface MediaClient {
    probe(input: Uint8Array, signal?: AbortSignal): Promise<Probe>;
    strip(input: Uint8Array, signal?: AbortSignal): Promise<Stripped>;
    transcode(input: Uint8Array, role: Exclude<Role, 0>, orientation?: number, signal?: AbortSignal): Promise<Transcoded>;
    ascii(input: Uint8Array, cols: number, signal?: AbortSignal): Promise<Ascii>;
    readonly running: () => number;
}

export interface MediaClientOptions {
    readonly maxWorkers?: number;
    readonly timeoutMs?: number;
}

const WORKER_FAILED: TaskFailure = { type: 'failed', error: 'unavailable', field: null, pin: false };

class Gate {
    private active = 0;
    private readonly queue: (() => void)[] = [];

    constructor(private readonly limit: number) {}

    count(): number {
        return this.active;
    }

    async enter(signal: AbortSignal | undefined): Promise<() => void> {
        if (signal?.aborted === true) {
            throw new PhotoError('cancelled');
        }
        if (this.active >= this.limit) {
            await new Promise<void>((resolve, reject) => {
                const go = (): void => {
                    signal?.removeEventListener('abort', abort);
                    resolve();
                };
                const abort = (): void => {
                    const index = this.queue.indexOf(go);
                    if (index !== -1) {
                        this.queue.splice(index, 1);
                    }
                    reject(new PhotoError('cancelled'));
                };
                signal?.addEventListener('abort', abort, { once: true });
                this.queue.push(go);
            });
        }
        this.active += 1;
        let released = false;
        return () => {
            if (released) {
                return;
            }
            released = true;
            this.active -= 1;
            this.queue.shift()?.();
        };
    }
}

export function createMediaClient(factory: WorkerFactory, options: MediaClientOptions = {}): MediaClient {
    const gate = new Gate(options.maxWorkers ?? MEDIA_MAX_WORKERS);
    const timeoutMs = options.timeoutMs ?? MEDIA_TIMEOUT_MS;

    async function run(job: MediaJob, input: Uint8Array, signal: AbortSignal | undefined): Promise<MediaResult> {
        let frame: Uint8Array<ArrayBuffer>;
        try {
            frame = requestFrame(job, input);
        } catch (error) {
            throw error instanceof MediaFrameError && error.reason === 'input' ? new PhotoError('too_large') : new PhotoError('worker');
        }
        const release = await gate.enter(signal);
        let timedOut = false;
        const task = runWorker(
            factory,
            { type: 'job', frame: frame.buffer },
            (data): WorkerReply<ArrayBuffer> => {
                const reply = parseMediaReply(data);
                if (reply === null) {
                    return null;
                }
                return reply.type === 'result' ? { kind: 'result', value: reply.frame } : { kind: 'failed', value: WORKER_FAILED };
            },
            () => undefined,
            [frame.buffer],
        );
        const timer = setTimeout(() => {
            timedOut = true;
            task.cancel();
        }, timeoutMs);
        const abort = (): void => {
            task.cancel();
        };
        signal?.addEventListener('abort', abort, { once: true });
        try {
            const response = await task.result;
            const outcome = parseResponse(new Uint8Array(response), job);
            if (!outcome.ok) {
                throw new PhotoError(failureOfStatus(outcome.status));
            }
            return outcome.result;
        } catch (error) {
            if (error instanceof PhotoError) {
                throw error;
            }
            if (error instanceof TaskCancelled) {
                throw new PhotoError(timedOut ? 'timeout' : 'cancelled');
            }
            throw new PhotoError('worker');
        } finally {
            clearTimeout(timer);
            signal?.removeEventListener('abort', abort);
            release();
        }
    }

    return {
        running: () => gate.count(),
        async probe(input, signal) {
            const result = await run({ op: OPS.probe, role: ROLES.none, orientation: 0, cols: 0 }, input, signal);
            return result.op === 'probe' ? result : Promise.reject(new PhotoError('worker'));
        },
        async strip(input, signal) {
            const result = await run({ op: OPS.strip, role: ROLES.none, orientation: 0, cols: 0 }, input, signal);
            return result.op === 'strip' ? result : Promise.reject(new PhotoError('worker'));
        },
        async transcode(input, role, orientation = 0, signal = undefined) {
            const result = await run({ op: OPS.transcode, role, orientation: role === ROLES.publicPaste ? orientation : 0, cols: 0 }, input, signal);
            return result.op === 'transcode' ? result : Promise.reject(new PhotoError('worker'));
        },
        async ascii(input, cols, signal) {
            const fitted = Math.min(ASCII_MAX_COLS, Math.max(ASCII_MIN_COLS, Math.floor(cols)));
            const result = await run({ op: OPS.ascii, role: ROLES.none, orientation: 0, cols: fitted }, input, signal);
            return result.op === 'ascii' ? result : Promise.reject(new PhotoError('worker'));
        },
    };
}
