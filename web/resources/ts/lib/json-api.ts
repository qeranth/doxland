import { readCapped, retryAfterMs, type Fetcher } from './http';

export type JsonMethod = 'GET' | 'POST' | 'PUT' | 'DELETE';

export type ApiOutcome =
    | { readonly kind: 'ok'; readonly status: number; readonly body: unknown }
    | { readonly kind: 'refused'; readonly status: number; readonly code: string }
    | { readonly kind: 'retry'; readonly afterMs: number | null }
    | { readonly kind: 'failed' };

export const API_TIMEOUT_MS = 20_000;
const MAX_PATH_CHARS = 512;
const JSON_TYPE = /^application\/json[ \t]*(?:;|$)/i;
const CODE = /^[a-z][a-z0-9_]{0,63}$/;
const RETRY: ApiOutcome = { kind: 'retry', afterMs: null };
const FAILED: ApiOutcome = { kind: 'failed' };

export interface ApiRequest {
    readonly method: JsonMethod;
    readonly path: string;
    readonly body?: unknown;
    readonly csrf: string | null;
    readonly maxBytes: number;
    readonly timeoutMs?: number;
    readonly signal?: AbortSignal;
}

function safePath(path: string): boolean {
    return path.startsWith('/') && !path.startsWith('//') && path.length <= MAX_PATH_CHARS && !/[?#\\\s\p{Cc}]/u.test(path);
}

export function errorCode(body: unknown): string | null {
    if (typeof body !== 'object' || body === null) {
        return null;
    }
    const error: unknown = Reflect.get(body, 'error');
    const code: unknown = typeof error === 'object' && error !== null ? Reflect.get(error, 'code') : null;
    return typeof code === 'string' && CODE.test(code) ? code : null;
}

function timeoutSignal(ms: number, outer: AbortSignal | undefined): AbortSignal {
    const timer = AbortSignal.timeout(ms);
    return outer === undefined ? timer : AbortSignal.any([timer, outer]);
}

export async function requestJson(fetcher: Fetcher, request: ApiRequest, origin: string): Promise<ApiOutcome> {
    if (!safePath(request.path) || (request.method !== 'GET' && request.csrf === null)) {
        return FAILED;
    }
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (request.csrf !== null && request.method !== 'GET') {
        headers['X-CSRF-Token'] = request.csrf;
    }
    let payload: string | undefined;
    if (request.body !== undefined) {
        headers['Content-Type'] = 'application/json';
        payload = JSON.stringify(request.body);
    }
    let response: Response;
    try {
        response = await fetcher(request.path, {
            method: request.method,
            mode: 'same-origin',
            credentials: 'same-origin',
            cache: 'no-store',
            redirect: 'error',
            referrerPolicy: 'no-referrer',
            headers,
            ...(payload === undefined ? {} : { body: payload }),
            signal: timeoutSignal(request.timeoutMs ?? API_TIMEOUT_MS, request.signal),
        });
    } catch {
        return request.signal?.aborted === true ? FAILED : RETRY;
    }
    if (response.type === 'error') {
        return RETRY;
    }
    if (response.url !== '' && new URL(response.url).origin !== origin) {
        return FAILED;
    }
    if (response.status === 204) {
        return { kind: 'ok', status: 204, body: null };
    }
    const typed = JSON_TYPE.test(response.headers.get('content-type') ?? '');
    const read = typed ? await readCapped(response, request.maxBytes) : null;
    let body: unknown = null;
    if (read !== null && read.kind === 'text' && read.text !== '') {
        try {
            body = JSON.parse(read.text);
        } catch {
            body = null;
        }
    }
    if (response.status === 429 || response.status === 408 || response.status >= 500) {
        const code = errorCode(body);
        const final = code !== null && code !== 'rate_limited' && code !== 'unavailable' && code !== 'internal';
        return final ? { kind: 'refused', status: response.status, code } : { kind: 'retry', afterMs: retryAfterMs(response.headers.get('retry-after')) };
    }
    if (response.status >= 400) {
        return { kind: 'refused', status: response.status, code: errorCode(body) ?? 'failed' };
    }
    if (response.status < 200 || response.status > 299 || !typed || read === null || read.kind !== 'text') {
        return FAILED;
    }
    return { kind: 'ok', status: response.status, body };
}
