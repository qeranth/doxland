import { MEDIA_MAX_INPUT, REQUEST_HEAD } from './media-frame';
import { MAX_RESPONSE_BYTES } from './media-runtime';

export type MediaWorkerRequest = { readonly type: 'job'; readonly frame: ArrayBuffer };
export type MediaWorkerReply = { readonly type: 'result'; readonly frame: ArrayBuffer } | { readonly type: 'error'; readonly status: 'memory' | 'worker' };

function fields(value: unknown, keys: readonly string[]): Readonly<Record<string, unknown>> | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const own = Object.keys(value);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(value, key)) ? (value as Readonly<Record<string, unknown>>) : null;
}

export function parseMediaRequest(value: unknown): MediaWorkerRequest | null {
    const data = fields(value, ['type', 'frame']);
    const frame = data?.['frame'];
    if (data === null || data['type'] !== 'job' || !(frame instanceof ArrayBuffer) || frame.byteLength < REQUEST_HEAD || frame.byteLength > REQUEST_HEAD + MEDIA_MAX_INPUT) {
        return null;
    }
    return { type: 'job', frame };
}

export function parseMediaReply(value: unknown): MediaWorkerReply | null {
    const result = fields(value, ['type', 'frame']);
    if (result !== null && result['type'] === 'result') {
        const frame = result['frame'];
        return frame instanceof ArrayBuffer && frame.byteLength > 0 && frame.byteLength <= MAX_RESPONSE_BYTES ? { type: 'result', frame } : null;
    }
    const error = fields(value, ['type', 'status']);
    if (error !== null && error['type'] === 'error' && (error['status'] === 'memory' || error['status'] === 'worker')) {
        return { type: 'error', status: error['status'] };
    }
    return null;
}
