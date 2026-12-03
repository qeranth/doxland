export type Fetcher = (input: string, init: RequestInit) => Promise<Response>;

export type JsonOutcome =
    | { readonly kind: 'ok'; readonly body: unknown }
    | { readonly kind: 'retry'; readonly afterMs: number | null }
    | { readonly kind: 'gone' }
    | { readonly kind: 'malformed' };

export const REQUEST_TIMEOUT_MS = 10_000;
export const MAX_RETRY_AFTER_MS = 3_600_000;
const MAX_URL_CHARS = 512;
const JSON_TYPE = /^application\/json[ \t]*(?:;|$)/i;
const DELTA_SECONDS = /^[0-9]{1,7}$/;
const CONTENT_LENGTH = /^[0-9]{1,15}$/;
const URL_FORBIDDEN = /[?#\\\s\p{Cc}]/u;
const RETRY_STATUSES: ReadonlySet<number> = new Set([408, 425, 429]);
const GONE_STATUSES: ReadonlySet<number> = new Set([401, 403, 404, 410]);

const RETRY: JsonOutcome = { kind: 'retry', afterMs: null };
const GONE: JsonOutcome = { kind: 'gone' };
const MALFORMED: JsonOutcome = { kind: 'malformed' };

export function sameOriginPath(raw: string, pattern: RegExp, origin: string): string | null {
    if (raw === '' || raw.length > MAX_URL_CHARS || URL_FORBIDDEN.test(raw)) {
        return null;
    }
    let url: URL;
    try {
        url = new URL(raw, origin);
    } catch {
        return null;
    }
    if (url.origin !== origin || url.username !== '' || url.password !== '' || url.search !== '' || url.hash !== '' || (raw !== url.pathname && raw !== `${origin}${url.pathname}`)) {
        return null;
    }
    return pattern.test(url.pathname) ? url.pathname : null;
}

export function retryAfterMs(header: string | null): number | null {
    if (header === null || !DELTA_SECONDS.test(header.trim())) {
        return null;
    }
    return Math.min(Number(header.trim()) * 1000, MAX_RETRY_AFTER_MS);
}

function discard(response: Response): void {
    if (response.body !== null && !response.bodyUsed) {
        response.body.cancel().catch(() => undefined);
    }
}

export type BodyText = { readonly kind: 'text'; readonly text: string } | { readonly kind: 'too_large' } | { readonly kind: 'encoding' } | { readonly kind: 'interrupted' };

export async function readCapped(response: Response, maxBytes: number): Promise<BodyText> {
    const declared = response.headers.get('content-length');
    if (declared !== null && (!CONTENT_LENGTH.test(declared.trim()) || Number(declared.trim()) > maxBytes)) {
        discard(response);
        return { kind: 'too_large' };
    }
    const body = response.body;
    if (body === null) {
        return { kind: 'text', text: '' };
    }
    const reader = body.getReader();
    const chunks: Uint8Array[] = [];
    let total = 0;
    try {
        for (;;) {
            const { done, value } = await reader.read();
            if (done) {
                break;
            }
            total += value.byteLength;
            if (total > maxBytes) {
                await reader.cancel().catch(() => undefined);
                return { kind: 'too_large' };
            }
            chunks.push(value);
        }
    } catch {
        return { kind: 'interrupted' };
    }
    const bytes = new Uint8Array(total);
    let offset = 0;
    for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.byteLength;
    }
    try {
        return { kind: 'text', text: new TextDecoder('utf-8', { fatal: true }).decode(bytes) };
    } catch {
        return { kind: 'encoding' };
    }
}

function sameOriginResponse(response: Response, origin: string): boolean {
    if (response.url === '') {
        return true;
    }
    try {
        return new URL(response.url).origin === origin;
    } catch {
        return false;
    }
}

export interface GetOptions {
    readonly credentials?: 'same-origin' | 'omit';
    readonly timeoutMs?: number;
}

function localPath(path: string): boolean {
    return path.startsWith('/') && !path.startsWith('//') && !path.startsWith('/\\') && path.length <= MAX_URL_CHARS;
}

export async function getJson(fetcher: Fetcher, path: string, maxBytes: number, origin: string, options: GetOptions = {}): Promise<JsonOutcome> {
    if (!localPath(path)) {
        return MALFORMED;
    }
    let response: Response;
    try {
        response = await fetcher(path, {
            method: 'GET',
            mode: 'same-origin',
            credentials: options.credentials ?? 'same-origin',
            cache: 'no-store',
            redirect: 'error',
            referrerPolicy: 'no-referrer',
            headers: { Accept: 'application/json' },
            signal: AbortSignal.timeout(options.timeoutMs ?? REQUEST_TIMEOUT_MS),
        });
    } catch {
        return RETRY;
    }
    if (response.type === 'error') {
        return RETRY;
    }
    if (response.redirected || response.type === 'opaque' || response.type === 'opaqueredirect' || !sameOriginResponse(response, origin)) {
        discard(response);
        return MALFORMED;
    }
    if (RETRY_STATUSES.has(response.status) || response.status >= 500) {
        discard(response);
        return { kind: 'retry', afterMs: retryAfterMs(response.headers.get('retry-after')) };
    }
    if (GONE_STATUSES.has(response.status)) {
        discard(response);
        return GONE;
    }
    if (response.status !== 200 || !JSON_TYPE.test(response.headers.get('content-type') ?? '')) {
        discard(response);
        return MALFORMED;
    }
    const read = await readCapped(response, maxBytes);
    if (read.kind === 'interrupted') {
        return RETRY;
    }
    if (read.kind !== 'text') {
        return MALFORMED;
    }
    try {
        return { kind: 'ok', body: JSON.parse(read.text) };
    } catch {
        return MALFORMED;
    }
}

export type PostOutcome = { readonly kind: 'ok'; readonly body: unknown } | { readonly kind: 'redirected' } | { readonly kind: 'failed'; readonly status: number };

const MAX_POST_REPLY_BYTES = 16_384;

export async function postForm(fetcher: Fetcher, path: string, fields: Readonly<Record<string, string>>, token: string | null, origin: string): Promise<PostOutcome> {
    if (!localPath(path) || token === null) {
        return { kind: 'failed', status: 0 };
    }
    const body = new URLSearchParams();
    for (const [name, value] of Object.entries(fields)) {
        if (name !== '_token') {
            body.set(name, value);
        }
    }
    let response: Response;
    try {
        response = await fetcher(path, {
            method: 'POST',
            mode: 'same-origin',
            credentials: 'same-origin',
            cache: 'no-store',
            redirect: 'manual',
            referrerPolicy: 'no-referrer',
            headers: { Accept: 'application/json', 'X-CSRF-Token': token },
            body,
            signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
        });
    } catch {
        return { kind: 'failed', status: 0 };
    }
    if (response.type === 'opaqueredirect' || (response.status >= 300 && response.status <= 399)) {
        discard(response);
        return { kind: 'redirected' };
    }
    if (!sameOriginResponse(response, origin) || response.status !== 200 || !JSON_TYPE.test(response.headers.get('content-type') ?? '')) {
        discard(response);
        return { kind: 'failed', status: response.status };
    }
    const read = await readCapped(response, MAX_POST_REPLY_BYTES);
    if (read.kind !== 'text') {
        return { kind: 'failed', status: response.status };
    }
    try {
        return { kind: 'ok', body: JSON.parse(read.text) };
    } catch {
        return { kind: 'failed', status: response.status };
    }
}

export const browserFetch: Fetcher = (input, init) => fetch(input, init);
