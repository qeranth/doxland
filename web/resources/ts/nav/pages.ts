import { trustedScriptUrl } from '../lib/trusted-types';
import { whenDefined, type PageInit } from './registry';

export interface ChunkSpec {
    readonly entry: string;
    readonly deps: readonly string[];
}

export interface PageTable {
    readonly pages: ReadonlyMap<string, ChunkSpec>;
    readonly lazy: ReadonlyMap<string, ChunkSpec>;
    readonly sri: ReadonlyMap<string, string>;
}

export const LOAD_DEADLINE_MS = 15_000;
const NAME = /^[a-z][a-z0-9-]{0,31}$/;
const ASSET = /^\/build\/assets\/[A-Za-z0-9._-]{1,96}\.js$/;
const SRI = /^sha384-[A-Za-z0-9+/]{64}$/;
const MAX_CHUNKS = 512;

export const EMPTY_TABLE: PageTable = { pages: new Map(), lazy: new Map(), sri: new Map() };
const STALE_KEY = 'doxland-stale:';
const STALE_ASSET = /^\/build\/assets\/[A-Za-z0-9._-]{1,96}\.(?:wasm|js)$/;
const STALE_AGAIN_MS = 10 * 60_000;
let submitting = false;

export function setSubmitting(on: boolean): void {
    submitting = on;
}

export function staleAllowed(now: number, last: string | null): boolean {
    const at = last === null ? Number.NaN : Number(last);
    return !Number.isFinite(at) || now - at > STALE_AGAIN_MS || now < at;
}

export function recoverStale(win: Pick<Window, 'location' | 'sessionStorage'> = window): boolean {
    if (submitting) {
        return false;
    }
    const key = `${STALE_KEY}${win.location.pathname}`;
    try {
        const store = win.sessionStorage;
        if (!staleAllowed(Date.now(), store.getItem(key))) {
            return false;
        }
        store.setItem(key, String(Date.now()));
    } catch {
        return false;
    }
    win.location.reload();
    return true;
}

export async function assetGone(url: string): Promise<boolean> {
    if (!STALE_ASSET.test(url)) {
        return false;
    }
    try {
        const response = await fetch(url, { method: 'HEAD', cache: 'no-store', credentials: 'omit', mode: 'same-origin', redirect: 'error', referrerPolicy: 'no-referrer' });
        return response.status === 404;
    } catch {
        return false;
    }
}

export function checkStale(url: string): void {
    void assetGone(url).then((gone) => {
        if (gone) {
            recoverStale();
        }
    });
}

function record(value: unknown): Readonly<Record<string, unknown>> | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Readonly<Record<string, unknown>>) : null;
}

function specs(value: unknown, sri: ReadonlyMap<string, string>): Map<string, ChunkSpec> | null {
    const data = record(value);
    if (data === null) {
        return null;
    }
    const out = new Map<string, ChunkSpec>();
    for (const [name, raw] of Object.entries(data)) {
        const spec = record(raw);
        const entry = spec?.['entry'];
        const deps = spec?.['deps'];
        if (!NAME.test(name) || typeof entry !== 'string' || !sri.has(entry) || !Array.isArray(deps) || deps.length > MAX_CHUNKS || !deps.every((dep) => typeof dep === 'string' && sri.has(dep) && dep !== entry)) {
            return null;
        }
        out.set(name, { entry, deps: deps as readonly string[] });
    }
    return out;
}

export function parsePageTable(source: string): PageTable | null {
    let data: unknown;
    try {
        data = JSON.parse(source);
    } catch {
        return null;
    }
    const top = record(data);
    const rawSri = record(top?.['sri']);
    if (top === null || rawSri === null || Object.keys(top).length !== 3) {
        return null;
    }
    const sri = new Map<string, string>();
    for (const [url, value] of Object.entries(rawSri)) {
        if (!ASSET.test(url) || typeof value !== 'string' || !SRI.test(value) || sri.size >= MAX_CHUNKS) {
            return null;
        }
        sri.set(url, value);
    }
    const pages = specs(top['pages'], sri);
    const lazy = specs(top['lazy'], sri);
    return pages === null || lazy === null ? null : { pages, lazy, sri };
}

export class PinnedLoader {
    private readonly present = new Set<string>();
    private readonly warmed = new Set<string>();
    private readonly loading = new Map<string, Promise<void>>();

    constructor(
        private readonly table: PageTable,
        private readonly doc: Document,
    ) {
        for (const node of Array.from(doc.querySelectorAll('script[type="module"][src], link[rel="modulepreload"][href]'))) {
            const url = node.getAttribute(node instanceof HTMLScriptElement ? 'src' : 'href') ?? '';
            try {
                this.present.add(new URL(url, location.origin).pathname);
            } catch {
                continue;
            }
        }
    }

    knows(name: string): boolean {
        return this.table.pages.has(name);
    }

    warm(name: string): void {
        const spec = this.table.pages.get(name);
        if (spec === undefined || this.present.has(spec.entry)) {
            return;
        }
        for (const dep of spec.deps) {
            void this.preload(dep).catch(() => undefined);
        }
        if (this.warmed.has(spec.entry)) {
            return;
        }
        const integrity = this.table.sri.get(spec.entry);
        if (integrity === undefined) {
            return;
        }
        this.warmed.add(spec.entry);
        const link = this.doc.createElement('link');
        link.rel = 'modulepreload';
        link.integrity = integrity;
        link.crossOrigin = 'anonymous';
        link.addEventListener('error', () => {
            this.warmed.delete(spec.entry);
            link.remove();
        }, { once: true });
        link.href = String(trustedScriptUrl(spec.entry));
        this.doc.head.append(link);
    }

    async page(name: string): Promise<PageInit> {
        const spec = this.table.pages.get(name);
        if (spec === undefined) {
            throw new Error('unknown page module');
        }
        if (this.present.has(spec.entry)) {
            return await this.deadline(whenDefined(name));
        }
        await Promise.all(spec.deps.map((dep) => this.preload(dep)));
        await this.script(spec.entry);
        return await this.deadline(whenDefined(name));
    }

    async lazy(name: string): Promise<void> {
        const spec = this.table.lazy.get(name);
        if (spec !== undefined) {
            await Promise.all([spec.entry, ...spec.deps].map((url) => this.preload(url)));
        }
    }

    private deadline<T>(work: Promise<T>): Promise<T> {
        return new Promise<T>((resolve, reject) => {
            const timer = setTimeout(() => {
                reject(new Error('page module did not load'));
            }, LOAD_DEADLINE_MS);
            work.then(
                (value) => {
                    clearTimeout(timer);
                    resolve(value);
                },
                (error: unknown) => {
                    clearTimeout(timer);
                    reject(error instanceof Error ? error : new Error('page module did not load'));
                },
            );
        });
    }

    private preload(url: string): Promise<void> {
        if (this.present.has(url)) {
            return Promise.resolve();
        }
        const existing = this.loading.get(url);
        if (existing !== undefined) {
            return existing;
        }
        const integrity = this.table.sri.get(url);
        if (integrity === undefined) {
            return Promise.reject(new Error('chunk is not pinned'));
        }
        const link = this.doc.createElement('link');
        link.rel = 'modulepreload';
        link.integrity = integrity;
        link.crossOrigin = 'anonymous';
        const done = this.settle(link, url);
        link.href = String(trustedScriptUrl(url));
        this.doc.head.append(link);
        return done;
    }

    private script(url: string): Promise<void> {
        if (this.present.has(url)) {
            return Promise.resolve();
        }
        const integrity = this.table.sri.get(url);
        if (integrity === undefined) {
            return Promise.reject(new Error('chunk is not pinned'));
        }
        const script = this.doc.createElement('script');
        script.type = 'module';
        script.integrity = integrity;
        script.crossOrigin = 'anonymous';
        const done = this.settle(script, url);
        script.setAttribute('src', trustedScriptUrl(url) as string);
        this.doc.head.append(script);
        return done;
    }

    private settle(node: HTMLElement, url: string): Promise<void> {
        const done = new Promise<void>((resolve, reject) => {
            node.addEventListener(
                'load',
                () => {
                    this.present.add(url);
                    this.loading.delete(url);
                    resolve();
                },
                { once: true },
            );
            node.addEventListener(
                'error',
                () => {
                    this.loading.delete(url);
                    node.remove();
                    checkStale(url);
                    reject(new Error('chunk failed its integrity check or did not load'));
                },
                { once: true },
            );
        });
        this.loading.set(url, done);
        return done;
    }
}

let shared: PinnedLoader | null = null;

export function setLoader(loader: PinnedLoader): void {
    shared = loader;
}

export async function pinned<T>(name: string, load: () => Promise<T>): Promise<T> {
    await shared?.lazy(name);
    return await load();
}
