import { MAX_ARMOR_CHARS } from './e2e-protocol';

const PASTE_ID = /^[0-9A-Za-z]{12}$/;
const ENVELOPE_ID = /^[A-Za-z0-9_-]{43}$/;
const ARMOR = /^[A-Za-z0-9_-]+$/;
const TIMEOUT_MS = 15_000;

export type JsonFetcher = (input: string, init: RequestInit) => Promise<Response>;

export async function fetchPinned(pasteId: string, pin: string, fetcher: JsonFetcher = fetch): Promise<string | null> {
    if (!PASTE_ID.test(pasteId) || !ENVELOPE_ID.test(pin)) {
        return null;
    }
    try {
        const response = await fetcher(`/api/v1/pastes/${pasteId}/e2e/${pin}`, {
            method: 'GET',
            credentials: 'omit',
            cache: 'no-store',
            redirect: 'error',
            referrerPolicy: 'no-referrer',
            headers: { Accept: 'application/json' },
            signal: AbortSignal.timeout(TIMEOUT_MS),
        });
        if (!response.ok || !(response.headers.get('content-type') ?? '').startsWith('application/json')) {
            return null;
        }
        const text = await response.text();
        if (text.length > MAX_ARMOR_CHARS + 65_536) {
            return null;
        }
        const body: unknown = JSON.parse(text);
        const content: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'content') : undefined;
        const revision: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'revision') : undefined;
        if (typeof content !== 'string' || content.length > MAX_ARMOR_CHARS || !ARMOR.test(content) || typeof revision !== 'number' || !Number.isSafeInteger(revision) || revision < 1 || revision > 100) {
            return null;
        }
        return content;
    } catch {
        return null;
    }
}
