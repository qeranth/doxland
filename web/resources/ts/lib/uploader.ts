import { readCapped, type Fetcher } from './http';
import { requestJson, type ApiOutcome } from './json-api';

export const CHUNK_MIN = 65_536;
export const CHUNK_MAX = 1_048_576;
export const DECLARED_MAX = 26_214_400;
export const RETRY_DELAYS_MS = [2_000, 4_000, 8_000, 16_000, 32_000] as const;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const TOKEN = /^[A-Za-z0-9_-]{43}$/;
const HEX_ATT = /^[0-9a-f]{32}$/;
const MAX_STATE_BYTES = 16_384;
const MAX_RANGES = 64;
const PUT_TIMEOUT_MS = 60_000;
const STATES = ['receiving', 'processing', 'complete', 'failed', 'expired'] as const;
export const PROCESSING_POLL_MS = [500, 1_000, 1_000, 2_000, 2_000, 3_000, 3_000, 5_000, 5_000, 5_000, 5_000, 5_000, 5_000] as const;
const FAILURES = ['format', 'too_large', 'pixels', 'decode', 'timeout', 'worker'] as const;

export type UploadState = (typeof STATES)[number];
export type UploadFailure = (typeof FAILURES)[number] | 'expired' | 'refused' | 'network' | 'cancelled';
export type UploadDbVariant = 1 | 2 | 3 | 4;

export interface UploadSpec {
    readonly purpose: 'paste_photo' | 'message_photo';
    readonly mode: 'e2e' | 'public';
    readonly bytes: Uint8Array;
    readonly att?: string;
    readonly variant?: UploadDbVariant;
    readonly orientation?: number;
}

export interface Staged {
    readonly id: string;
    readonly token: string;
    readonly chunk: number;
}

export interface Progress {
    readonly sent: number;
    readonly total: number;
}

export interface UploadStatus {
    readonly received: readonly (readonly [number, number])[];
    readonly total: number;
    readonly state: UploadState;
    readonly failure: string | null;
}

export const RETRY_AFTER_MAX_MS = 120_000;

export class UploadError extends Error {
    constructor(
        readonly failure: UploadFailure,
        readonly code: string | null = null,
        readonly afterMs: number | null = null,
    ) {
        super(failure);
        this.name = 'UploadError';
    }
}

export interface UploadEnvironment {
    readonly fetcher: Fetcher;
    readonly origin: string;
    readonly csrf: () => string | null;
    readonly wait: (ms: number, signal: AbortSignal) => Promise<void>;
    readonly online: () => boolean;
    readonly whenOnline: (signal: AbortSignal) => Promise<void>;
    readonly jitter: () => number;
}

export const browserUploadEnvironment = (csrf: () => string | null): UploadEnvironment => ({
    fetcher: (input, init) => fetch(input, init),
    origin: location.origin,
    csrf,
    wait: (ms, signal) =>
        new Promise<void>((resolve, reject) => {
            if (signal.aborted) {
                reject(new UploadError('cancelled'));
                return;
            }
            const timer = setTimeout(() => {
                signal.removeEventListener('abort', abort);
                resolve();
            }, ms);
            const abort = (): void => {
                clearTimeout(timer);
                reject(new UploadError('cancelled'));
            };
            signal.addEventListener('abort', abort, { once: true });
        }),
    online: () => typeof navigator !== 'object' || navigator.onLine !== false,
    whenOnline: (signal) =>
        new Promise<void>((resolve, reject) => {
            const done = (): void => {
                removeEventListener('online', done);
                signal.removeEventListener('abort', abort);
                resolve();
            };
            const abort = (): void => {
                removeEventListener('online', done);
                reject(new UploadError('cancelled'));
            };
            addEventListener('online', done, { once: true });
            signal.addEventListener('abort', abort, { once: true });
        }),
    jitter: () => 0.75 + (crypto.getRandomValues(new Uint8Array(1))[0] ?? 128) / 512,
});

function int(value: unknown, min: number, max: number): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max;
}

export function readStaged(body: unknown): Staged | null {
    if (typeof body !== 'object' || body === null) {
        return null;
    }
    const id: unknown = Reflect.get(body, 'id');
    const token: unknown = Reflect.get(body, 'token');
    const chunk: unknown = Reflect.get(body, 'chunk');
    if (typeof id !== 'string' || !UUID.test(id) || typeof token !== 'string' || !TOKEN.test(token) || !int(chunk, CHUNK_MIN, CHUNK_MAX)) {
        return null;
    }
    return { id, token, chunk };
}

export function readStatus(body: unknown, total: number): UploadStatus | null {
    if (typeof body !== 'object' || body === null) {
        return null;
    }
    const received: unknown = Reflect.get(body, 'received');
    const declared: unknown = Reflect.get(body, 'total');
    const state: unknown = Reflect.get(body, 'state');
    const failure: unknown = Reflect.get(body, 'failure') ?? null;
    if (declared !== total || typeof state !== 'string' || !(STATES as readonly string[]).includes(state) || !Array.isArray(received) || received.length > MAX_RANGES) {
        return null;
    }
    if (failure !== null && (typeof failure !== 'string' || !/^[a-z_]{1,32}$/.test(failure))) {
        return null;
    }
    const ranges: (readonly [number, number])[] = [];
    let previous = -1;
    for (const range of received) {
        if (!Array.isArray(range) || range.length !== 2) {
            return null;
        }
        const [start, end]: unknown[] = range;
        if (!int(start, 0, total) || !int(end, 0, total) || start >= end || start <= previous) {
            return null;
        }
        previous = end;
        ranges.push([start, end]);
    }
    return { received: ranges, total, state: state as UploadState, failure: failure as string | null };
}

export function firstGap(received: readonly (readonly [number, number])[]): number {
    let offset = 0;
    for (const [start, end] of received) {
        if (start > offset) {
            return offset;
        }
        offset = Math.max(offset, end);
    }
    return offset;
}

function failureOf(code: string | null): UploadFailure {
    return code !== null && (FAILURES as readonly string[]).includes(code) ? (code as UploadFailure) : 'refused';
}

export class Upload {
    private staged: Staged | null = null;
    private readonly controller = new AbortController();
    private discarded = false;
    private sent = 0;

    constructor(
        private readonly spec: UploadSpec,
        private readonly env: UploadEnvironment,
        private readonly onProgress: (progress: Progress) => void = () => undefined,
    ) {
        if (spec.bytes.length === 0 || spec.bytes.length > DECLARED_MAX || (spec.att !== undefined && !HEX_ATT.test(spec.att))) {
            throw new UploadError('refused');
        }
    }

    get id(): string | null {
        return this.staged?.id ?? null;
    }

    async run(): Promise<string> {
        let attempt = 0;
        let restaged = false;
        let progressAtFailure = -1;
        for (;;) {
            const signal = this.controller.signal;
            if (signal.aborted) {
                throw new UploadError('cancelled');
            }
            try {
                if (!this.env.online()) {
                    await this.env.whenOnline(signal);
                }
                const staged = this.staged ?? (await this.stage());
                this.staged = staged;
                await this.send(staged);
                this.forgetToken();
                return staged.id;
            } catch (error) {
                if (!(error instanceof UploadError)) {
                    throw new UploadError('network');
                }
                if (error.failure === 'expired' && !restaged) {
                    restaged = true;
                    this.staged = null;
                    continue;
                }
                if (this.sent > progressAtFailure) {
                    progressAtFailure = this.sent;
                    attempt = 0;
                }
                if (error.failure !== 'network' || attempt >= RETRY_DELAYS_MS.length) {
                    throw error;
                }
                const delay = Math.max(RETRY_DELAYS_MS[attempt] ?? 32_000, Math.min(error.afterMs ?? 0, RETRY_AFTER_MAX_MS));
                attempt += 1;
                await this.env.wait(Math.round(delay * this.env.jitter()), signal);
            }
        }
    }

    cancel(): void {
        this.controller.abort();
    }

    async discard(): Promise<void> {
        this.cancel();
        const staged = this.staged;
        if (staged === null || this.discarded) {
            return;
        }
        this.discarded = true;
        this.staged = null;
        await requestJson(this.env.fetcher, { method: 'POST', path: `/uploads/${staged.id}/discard`, body: {}, csrf: this.env.csrf(), maxBytes: 1024 }, this.env.origin).catch(() => undefined);
    }

    private forgetToken(): void {
        if (this.staged !== null) {
            this.staged = { id: this.staged.id, token: '', chunk: this.staged.chunk };
        }
    }

    private async stage(): Promise<Staged> {
        const body: Record<string, unknown> = { purpose: this.spec.purpose, mode: this.spec.mode, declared_bytes: this.spec.bytes.length };
        if (this.spec.att !== undefined) {
            body['att_id'] = this.spec.att;
        }
        if (this.spec.variant !== undefined) {
            body['variant'] = this.spec.variant;
        }
        if (this.spec.orientation !== undefined) {
            body['orientation'] = this.spec.orientation;
        }
        const outcome = await requestJson(this.env.fetcher, { method: 'POST', path: '/uploads', body, csrf: this.env.csrf(), maxBytes: 4096, signal: this.controller.signal }, this.env.origin);
        return this.stagedFrom(outcome);
    }

    private stagedFrom(outcome: ApiOutcome): Staged {
        if (outcome.kind === 'retry') {
            throw new UploadError('network', null, outcome.afterMs);
        }
        if (outcome.kind === 'refused') {
            throw new UploadError('refused', outcome.code);
        }
        const staged = outcome.kind === 'ok' ? readStaged(outcome.body) : null;
        if (staged === null) {
            throw new UploadError('refused');
        }
        return staged;
    }

    private async exchange(staged: Staged, init: RequestInit): Promise<UploadStatus> {
        let response: Response;
        try {
            response = await this.env.fetcher(`/up/${staged.id}`, {
                ...init,
                mode: 'same-origin',
                credentials: 'omit',
                cache: 'no-store',
                redirect: 'error',
                referrerPolicy: 'no-referrer',
                signal: AbortSignal.any([AbortSignal.timeout(PUT_TIMEOUT_MS), this.controller.signal]),
            });
        } catch {
            throw new UploadError(this.controller.signal.aborted ? 'cancelled' : 'network');
        }
        if (response.status === 410) {
            throw new UploadError('expired');
        }
        if (response.status === 429 || response.status >= 500 || response.status === 408) {
            const seconds = Number(response.headers.get('retry-after'));
            throw new UploadError('network', null, Number.isInteger(seconds) && seconds > 0 ? seconds * 1000 : null);
        }
        const read = await readCapped(response, MAX_STATE_BYTES);
        if (read.kind === 'interrupted') {
            throw new UploadError('network');
        }
        let body: unknown = null;
        try {
            body = read.kind === 'text' ? JSON.parse(read.text) : null;
        } catch {
            body = null;
        }
        if (response.status === 409) {
            return this.status(staged);
        }
        const status = response.ok ? readStatus(body, this.spec.bytes.length) : null;
        if (status === null) {
            throw new UploadError('refused');
        }
        if (status.state === 'expired') {
            throw new UploadError('expired');
        }
        if (status.state === 'failed') {
            throw new UploadError(failureOf(status.failure), status.failure);
        }
        return status;
    }

    private status(staged: Staged): Promise<UploadStatus> {
        return this.exchange(staged, { method: 'GET', headers: { Authorization: `Bearer ${staged.token}`, Accept: 'application/json' } });
    }

    private report(offset: number, total: number): void {
        this.sent = Math.max(this.sent, offset);
        this.onProgress({ sent: Math.min(offset, total), total });
    }

    private async send(staged: Staged): Promise<void> {
        const total = this.spec.bytes.length;
        let status = await this.status(staged);
        let offset = firstGap(status.received);
        this.report(offset, total);
        while (status.state !== 'complete' && offset < total) {
            const end = Math.min(total, offset + staged.chunk);
            status = await this.exchange(staged, {
                method: 'PUT',
                headers: { Authorization: `Bearer ${staged.token}`, 'Content-Range': `bytes ${String(offset)}-${String(end - 1)}/${String(total)}`, 'Content-Type': 'application/octet-stream', Accept: 'application/json' },
                body: this.spec.bytes.slice(offset, end),
            });
            const next = firstGap(status.received);
            if (next <= offset && status.state !== 'complete') {
                throw new UploadError('network');
            }
            offset = next;
            this.report(offset, total);
        }
        if (status.state !== 'complete') {
            status = await this.status(staged);
        }
        for (const delay of PROCESSING_POLL_MS) {
            if (status.state !== 'processing') {
                break;
            }
            await this.env.wait(delay, this.controller.signal);
            status = await this.status(staged);
        }
        if (status.state !== 'complete') {
            throw new UploadError('network');
        }
    }
}
