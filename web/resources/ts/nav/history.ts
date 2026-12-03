import { cacheable, type Envelope, type PageClass } from './protocol';

export interface EntryState {
    readonly dx: 1;
    readonly k: string;
    readonly i: number;
}

export interface CacheKeyParts {
    readonly path: string;
    readonly lang: string;
    readonly session: string;
    readonly assets: string;
}

interface Stored {
    readonly text: string;
    readonly pageClass: PageClass;
    readonly at: number;
}

const KEY = /^[0-9a-f]{8}$/;
const SCROLL_PREFIX = 'doxland-nav:';
const SCROLL = /^(-?[0-9]{1,7}),(-?[0-9]{1,7})$/;
export const MAX_CACHE_ENTRIES = 16;
export const CACHE_TTL_MS = 5 * 60_000;
export const MAX_INDEX = 1_000_000;

export function newKey(random: (bytes: Uint8Array<ArrayBuffer>) => Uint8Array = (bytes) => crypto.getRandomValues(bytes)): string {
    return Array.from(random(new Uint8Array(4)), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export function readEntry(state: unknown): EntryState | null {
    if (typeof state !== 'object' || state === null || Array.isArray(state)) {
        return null;
    }
    const keys = Object.keys(state);
    const dx: unknown = Reflect.get(state, 'dx');
    const k: unknown = Reflect.get(state, 'k');
    const i: unknown = Reflect.get(state, 'i');
    const overlay = keys.length === 4 && Reflect.get(state, 'viewer') === true;
    if ((keys.length !== 3 && !overlay) || dx !== 1 || typeof k !== 'string' || !KEY.test(k) || typeof i !== 'number' || !Number.isInteger(i) || i < 0 || i > MAX_INDEX) {
        return null;
    }
    return { dx: 1, k, i };
}

export function overlayEntry(state: unknown): boolean {
    return readEntry(state) !== null && typeof state === 'object' && state !== null && Reflect.get(state, 'viewer') === true;
}

export function withOverlay(entry: EntryState): EntryState & { readonly viewer: true } {
    return { dx: 1, k: entry.k, i: entry.i, viewer: true };
}

function session(): Storage | null {
    try {
        return typeof sessionStorage === 'object' ? sessionStorage : null;
    } catch {
        return null;
    }
}

export function saveScroll(key: string, x: number, y: number): void {
    if (!KEY.test(key)) {
        return;
    }
    try {
        session()?.setItem(`${SCROLL_PREFIX}${key}`, `${String(Math.round(x))},${String(Math.round(y))}`);
    } catch {
        return;
    }
}

export function loadScroll(key: string): { readonly x: number; readonly y: number } | null {
    if (!KEY.test(key)) {
        return null;
    }
    let value: string | null = null;
    try {
        value = session()?.getItem(`${SCROLL_PREFIX}${key}`) ?? null;
    } catch {
        return null;
    }
    const match = value === null ? null : SCROLL.exec(value);
    return match === null ? null : { x: Number(match[1]), y: Number(match[2]) };
}

export function cacheKey(parts: CacheKeyParts): string {
    return [parts.path, parts.lang, parts.session, parts.assets].join('\u0000');
}

export class MemoryCache {
    private readonly entries = new Map<string, Stored>();

    constructor(
        private readonly now: () => number = () => Date.now(),
        private readonly limit = MAX_CACHE_ENTRIES,
        private readonly ttl = CACHE_TTL_MS,
    ) {}

    put(parts: CacheKeyParts, text: string, envelope: Envelope): void {
        if (!cacheable(envelope.page.class) || envelope.status !== 200) {
            return;
        }
        const key = cacheKey(parts);
        this.entries.delete(key);
        this.entries.set(key, { text, pageClass: envelope.page.class, at: this.now() });
        while (this.entries.size > this.limit) {
            const oldest = this.entries.keys().next();
            if (oldest.done === true) {
                break;
            }
            this.entries.delete(oldest.value);
        }
    }

    get(parts: CacheKeyParts): string | null {
        const key = cacheKey(parts);
        const stored = this.entries.get(key);
        if (stored === undefined) {
            return null;
        }
        if (this.now() - stored.at > this.ttl || !cacheable(stored.pageClass)) {
            this.entries.delete(key);
            return null;
        }
        return stored.text;
    }

    drop(path: string): void {
        for (const key of [...this.entries.keys()]) {
            if (key.startsWith(`${path}\u0000`)) {
                this.entries.delete(key);
            }
        }
    }

    clear(): void {
        this.entries.clear();
    }

    size(): number {
        return this.entries.size;
    }
}
