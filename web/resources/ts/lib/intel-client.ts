import { runWorker, TaskCancelled, type WorkerFactory, type WorkerReply } from './e2e-client';
import type { TaskFailure } from './e2e-protocol';
import { parseDocument, type Detection, type IntelDocument, type View } from './intel-model';
import { inputFits, readIntelReply, type IntelReply, type IntelRequest } from './intel-protocol';

export const INTEL_TIMEOUT_MS = 10_000;

export interface AnalyzeInput {
    readonly text: string;
    readonly title: string;
    readonly syntax: string;
    readonly view: View;
}

export type Outcome<T> = { readonly kind: 'ok'; readonly value: T } | { readonly kind: 'failed' } | { readonly kind: 'cancelled' };

const FAILED: TaskFailure = { type: 'failed', error: 'unavailable', field: null, pin: false };

function attempt<T>(factory: WorkerFactory, request: IntelRequest, read: (reply: Exclude<IntelReply, { type: 'failed' }>) => T | null, timeoutMs: number): Promise<Outcome<T>> {
    let timedOut = false;
    const task = runWorker(factory, request, (data): WorkerReply<T> => {
        const reply = readIntelReply(data);
        if (reply === null) {
            return null;
        }
        if (reply.type === 'failed') {
            return { kind: 'failed', value: FAILED };
        }
        const value = read(reply);
        return value === null ? null : { kind: 'result', value };
    });
    const timer = setTimeout(() => {
        timedOut = true;
        task.cancel();
    }, timeoutMs);
    return task.result.then(
        (value): Outcome<T> => ({ kind: 'ok', value }),
        (error: unknown): Outcome<T> => (error instanceof TaskCancelled && !timedOut ? { kind: 'cancelled' } : { kind: 'failed' }),
    ).finally(() => {
        clearTimeout(timer);
    });
}

export async function analyzeDocument(factory: WorkerFactory, input: AnalyzeInput, timeoutMs = INTEL_TIMEOUT_MS): Promise<Outcome<IntelDocument>> {
    if (!inputFits(input.text, input.title)) {
        return { kind: 'failed' };
    }
    const read = (reply: Exclude<IntelReply, { type: 'failed' }>): IntelDocument | null => (reply.type === 'document' ? parseDocument(reply.json, input.view) : null);
    const first = await attempt(factory, { type: 'analyze', ...input, highlight: true }, read, timeoutMs);
    if (first.kind !== 'failed') {
        return first;
    }
    return attempt(factory, { type: 'analyze', ...input, highlight: false }, read, timeoutMs);
}

export async function detectSyntax(factory: WorkerFactory, text: string, title: string, timeoutMs = INTEL_TIMEOUT_MS): Promise<Outcome<Detection>> {
    if (!inputFits(text, title)) {
        return { kind: 'failed' };
    }
    return attempt(
        factory,
        { type: 'detect', text, title },
        (reply) => (reply.type === 'detection' ? { syntax: reply.syntax, confidence: reply.confidence, source: reply.source } : null),
        timeoutMs,
    );
}
