import type { Me, Prefs } from '../lib/islands';
import type { PageClass } from './protocol';

export interface NavigateOptions {
    readonly replace?: boolean;
    readonly keepScroll?: boolean;
}

export interface PageContext {
    readonly root: HTMLElement;
    readonly signal: AbortSignal;
    readonly me: Me | null;
    readonly prefs: Prefs;
    readonly pageClass: PageClass;
    navigate(path: string, options?: NavigateOptions): void;
    announce(text: string): void;
    submit(form: HTMLFormElement, submitter: HTMLButtonElement | HTMLInputElement | null): void;
}

export interface PageHandle {
    destroy(): void;
    leaving?(): 'stay' | 'leave';
    settled?(): void;
}

export type PageInit = (ctx: PageContext) => PageHandle | Promise<PageHandle>;

export interface PageHost {
    defined(name: string, init: PageInit): void;
}

const NAME = /^[a-z][a-z0-9-]{0,31}$/;
const defined = new Map<string, PageInit>();
const waiters = new Map<string, ((init: PageInit) => void)[]>();
let host: PageHost | null = null;

export function definePage(name: string, init: PageInit): void {
    if (!NAME.test(name) || defined.has(name)) {
        return;
    }
    defined.set(name, init);
    for (const resolve of waiters.get(name) ?? []) {
        resolve(init);
    }
    waiters.delete(name);
    host?.defined(name, init);
}

export function definedPage(name: string): PageInit | undefined {
    return defined.get(name);
}

export function whenDefined(name: string): Promise<PageInit> {
    const known = defined.get(name);
    if (known !== undefined) {
        return Promise.resolve(known);
    }
    return new Promise((resolve) => {
        const list = waiters.get(name) ?? [];
        list.push(resolve);
        waiters.set(name, list);
    });
}

export function setPageHost(next: PageHost): void {
    host = next;
    for (const [name, init] of defined) {
        next.defined(name, init);
    }
}

export const NOOP_HANDLE: PageHandle = Object.freeze({
    destroy: () => undefined,
});

export function onAbort(signal: AbortSignal, task: () => void): void {
    if (signal.aborted) {
        task();
        return;
    }
    signal.addEventListener('abort', task, { once: true });
}
