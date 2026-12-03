export const BANNER_KEY = 'doxland:banner:v1';
export const TITLE_KEY = 'doxland:term:title';
const MAX_BANNER_CHARS = 4096;
const MAX_TITLE_CHARS = 120;
const BANNER_TEXT = /^[\x20-\x7e\n]*$/;
const TITLE_TEXT = /^[^\p{Cc}\u202a-\u202e\u2066-\u2069]*$/u;

function take(key: string): string | null {
    try {
        if (typeof sessionStorage !== 'object') {
            return null;
        }
        const value = sessionStorage.getItem(key);
        sessionStorage.removeItem(key);
        return value;
    } catch {
        return null;
    }
}

export function insertAtTop(area: HTMLTextAreaElement, banner: string): void {
    const rest = area.value;
    area.value = rest === '' ? `${banner}\n` : `${banner}\n\n${rest}`;
    area.setSelectionRange(0, 0);
    area.dispatchEvent(new Event('input', { bubbles: true }));
}

export function takeBanner(area: HTMLTextAreaElement): boolean {
    const text = take(BANNER_KEY);
    if (text === null || text === '' || text.length > MAX_BANNER_CHARS || !BANNER_TEXT.test(text)) {
        return false;
    }
    insertAtTop(area, text);
    return true;
}

export const READY = 'doxland-handover-ready';
export const ART = 'doxland-handover-art';
export const MAX_ART_CHARS = 70_000;
export const HANDOVER_MS = 15_000;
const ART_TEXT = /^[^\u0000-\u0009\u000b-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]*$/u;
const NEW_PASTE = '/new';

export function validArt(value: unknown): value is string {
    return typeof value === 'string' && value !== '' && value.length <= MAX_ART_CHARS && ART_TEXT.test(value);
}

function message(value: unknown, type: string): Readonly<Record<string, unknown>> | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value) || Reflect.get(value, 'type') !== type) {
        return null;
    }
    return value as Readonly<Record<string, unknown>>;
}

export function handOverArt(art: string, opener: Window = window, timeoutMs = HANDOVER_MS): boolean {
    if (!validArt(art)) {
        return false;
    }
    const origin = opener.location.origin;
    const target = opener.open(NEW_PASTE, '_blank');
    if (target === null) {
        return false;
    }
    let done = false;
    const finish = (): void => {
        done = true;
        opener.removeEventListener('message', listen);
    };
    const listen = (event: MessageEvent): void => {
        if (done || event.source !== target || event.origin !== origin || message(event.data, READY) === null) {
            return;
        }
        target.postMessage({ type: ART, text: art }, origin);
        finish();
    };
    opener.addEventListener('message', listen);
    opener.setTimeout(finish, timeoutMs);
    return true;
}

export function receiveArt(area: HTMLTextAreaElement, self: Window = window, timeoutMs = HANDOVER_MS): boolean {
    const parent: unknown = self.opener;
    const origin = self.location.origin;
    if (parent === null || typeof parent !== 'object' || typeof Reflect.get(parent, 'postMessage') !== 'function' || self.location.pathname !== NEW_PASTE) {
        return false;
    }
    let done = false;
    const finish = (): void => {
        done = true;
        self.removeEventListener('message', listen);
    };
    const listen = (event: MessageEvent): void => {
        if (done || event.source !== parent || event.origin !== origin) {
            return;
        }
        const data = message(event.data, ART);
        finish();
        const text = data?.['text'];
        if (validArt(text)) {
            insertAtTop(area, text);
        }
    };
    self.addEventListener('message', listen);
    self.setTimeout(finish, timeoutMs);
    try {
        Reflect.apply(Reflect.get(parent, 'postMessage') as (message: unknown, targetOrigin: string) => void, parent, [{ type: READY }, origin]);
    } catch {
        finish();
        return false;
    }
    return true;
}

export function takeTitle(input: HTMLInputElement | null): boolean {
    const text = take(TITLE_KEY);
    if (input === null || text === null || text === '' || [...text].length > MAX_TITLE_CHARS || !TITLE_TEXT.test(text) || input.value !== '') {
        return false;
    }
    input.value = text;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    return true;
}
