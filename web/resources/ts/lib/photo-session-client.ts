import { TaskFailed, type WorkerFactory, type WorkerLike } from './e2e-client';
import type { TaskFailure, WireKeys } from './e2e-protocol';
import type { ContentType, VariantCode } from './photo-constants';
import { parseSessionReply, type SessionReply, type WireOrder, type WirePattern, type WirePhoto, type WirePlainVariant, type WireVariant } from './photo-protocol';

export const SESSION_START_MS = 30_000;
export const SESSION_STEP_MS = 120_000;

type Pending = {
    readonly resolve: (reply: SessionReply) => void;
    readonly reject: (error: unknown) => void;
    readonly timer: ReturnType<typeof setTimeout>;
};

const UNAVAILABLE: TaskFailure = { type: 'failed', error: 'unavailable', field: null, pin: false };

export interface SealedPhoto {
    readonly photo: WirePhoto;
    readonly envelopes: ReadonlyMap<VariantCode, ArrayBuffer>;
}

export interface PlainPhoto {
    readonly contentType: ContentType;
    readonly width: number;
    readonly height: number;
    readonly variants: readonly WirePlainVariant[];
}

export class PhotoSessionClient {
    private worker: WorkerLike | null = null;
    private readonly pending = new Map<number, Pending>();
    private next = 1;
    private closed = false;
    private started: Promise<readonly WirePhoto[]> | null = null;

    constructor(private readonly factory: WorkerFactory) {}

    start(edit: { readonly keys: WireKeys; readonly manifest: string; readonly envelopeId: string } | null): Promise<readonly WirePhoto[]> {
        this.started ??= this.open(edit);
        return this.started;
    }

    private async open(edit: { readonly keys: WireKeys; readonly manifest: string; readonly envelopeId: string } | null): Promise<readonly WirePhoto[]> {
        const worker = await this.factory();
        if (this.closed) {
            worker.terminate();
            throw new TaskFailed(UNAVAILABLE);
        }
        this.worker = worker;
        worker.addEventListener('message', (event) => {
            this.receive(event instanceof MessageEvent ? event.data : null);
        });
        for (const type of ['error', 'messageerror'] as const) {
            worker.addEventListener(type, () => {
                this.fail(new TaskFailed(UNAVAILABLE));
            });
        }
        const reply = await this.call(0, { type: 'session_start', edit }, [], SESSION_START_MS);
        if (reply.type !== 'session_ready') {
            throw new TaskFailed(UNAVAILABLE);
        }
        return reply.kept;
    }

    private receive(data: unknown): void {
        const reply = parseSessionReply(data);
        if (reply === null) {
            this.fail(new TaskFailed(UNAVAILABLE));
            return;
        }
        const ref = reply.type === 'session_ready' ? 0 : reply.ref;
        const waiting = this.pending.get(ref);
        if (waiting === undefined) {
            return;
        }
        this.pending.delete(ref);
        clearTimeout(waiting.timer);
        if (reply.type === 'session_failed') {
            waiting.reject(new TaskFailed({ type: 'failed', error: reply.error, field: reply.field, pin: false }));
            return;
        }
        waiting.resolve(reply);
    }

    private call(ref: number, message: unknown, transfer: Transferable[], timeoutMs: number): Promise<SessionReply> {
        const worker = this.worker;
        if (worker === null || this.closed) {
            return Promise.reject(new TaskFailed(UNAVAILABLE));
        }
        return new Promise<SessionReply>((resolve, reject) => {
            const timer = setTimeout(() => {
                this.pending.delete(ref);
                reject(new TaskFailed(UNAVAILABLE));
            }, timeoutMs);
            this.pending.set(ref, { resolve, reject, timer });
            try {
                worker.postMessage(message, transfer);
            } catch {
                this.pending.delete(ref);
                clearTimeout(timer);
                reject(new TaskFailed(UNAVAILABLE));
            }
        });
    }

    private async request(message: (ref: number) => unknown, transfer: Transferable[] = []): Promise<SessionReply> {
        await this.started;
        const ref = this.next;
        this.next += 1;
        return this.call(ref, message(ref), transfer, SESSION_STEP_MS);
    }

    async seal(photo: PlainPhoto): Promise<SealedPhoto> {
        const reply = await this.request((ref) => ({ type: 'session_seal', ref, contentType: photo.contentType, width: photo.width, height: photo.height, variants: photo.variants }), photo.variants.map((variant) => variant.bytes));
        if (reply.type !== 'session_sealed') {
            throw new TaskFailed(UNAVAILABLE);
        }
        const envelopes = new Map<VariantCode, ArrayBuffer>();
        reply.photo.variants.forEach((variant, index) => {
            const envelope = reply.envelopes[index];
            if (envelope !== undefined) {
                envelopes.set(variant.variant, envelope);
            }
        });
        return { photo: reply.photo, envelopes };
    }

    async openKept(att: Uint8Array<ArrayBuffer>, variant: WireVariant, envelope: ArrayBuffer): Promise<ArrayBuffer> {
        const reply = await this.request((ref) => ({ type: 'session_open', ref, att, variant, envelope }), [envelope]);
        if (reply.type !== 'session_opened') {
            throw new TaskFailed(UNAVAILABLE);
        }
        return reply.bytes;
    }

    async pad(pattern: readonly WirePattern[]): Promise<{ readonly att: Uint8Array<ArrayBuffer>; readonly envelopes: ReadonlyMap<VariantCode, ArrayBuffer> }> {
        const reply = await this.request((ref) => ({ type: 'session_pad', ref, pattern }));
        if (reply.type !== 'session_padded' || reply.envelopes.length !== pattern.length) {
            throw new TaskFailed(UNAVAILABLE);
        }
        const envelopes = new Map<VariantCode, ArrayBuffer>();
        pattern.forEach((item, index) => {
            const envelope = reply.envelopes[index];
            if (envelope !== undefined) {
                envelopes.set(item.variant, envelope);
            }
        });
        return { att: reply.att, envelopes };
    }

    async finish(keys: WireKeys, envelopeId: string, photos: readonly WireOrder[], maxCount: number): Promise<string> {
        const reply = await this.request((ref) => ({ type: 'session_finish', ref, keys, envelopeId, photos, maxCount }));
        if (reply.type !== 'session_manifest') {
            throw new TaskFailed(UNAVAILABLE);
        }
        return reply.manifest;
    }

    private fail(error: unknown): void {
        for (const [ref, waiting] of this.pending) {
            clearTimeout(waiting.timer);
            waiting.reject(error);
            this.pending.delete(ref);
        }
        this.close();
    }

    close(): void {
        this.closed = true;
        this.worker?.terminate();
        this.worker = null;
        for (const waiting of this.pending.values()) {
            clearTimeout(waiting.timer);
            waiting.reject(new TaskFailed(UNAVAILABLE));
        }
        this.pending.clear();
    }
}
