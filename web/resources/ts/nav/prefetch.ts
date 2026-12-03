import type { Answer } from './protocol';

export const HOVER_DELAY_MS = 80;
export const PREFETCH_TTL_MS = 10_000;
export const MAX_IN_FLIGHT = 4;
export const REFUSED_TTL_MS = 60_000;
const MAX_STORE = 16;
const SCOPES = '.site-head a, .site-foot a, nav.tabs a, nav.pager a, a[data-prefetch]';

export interface PrefetchHost {
    target(link: HTMLAnchorElement): string | null;
    request(path: string, signal: AbortSignal): Promise<Answer>;
    pending(): boolean;
}

interface Entry {
    readonly answer: Promise<Answer>;
    readonly at: number;
    readonly controller: AbortController;
}

interface ConnectionInfo {
    readonly saveData?: boolean;
    readonly effectiveType?: string;
}

export function constrained(nav: Navigator | null = typeof navigator === 'object' ? navigator : null): boolean {
    const connection: unknown = nav === null ? undefined : Reflect.get(nav, 'connection');
    if (typeof connection !== 'object' || connection === null) {
        return false;
    }
    const info = connection as ConnectionInfo;
    return info.saveData === true || info.effectiveType === 'slow-2g' || info.effectiveType === '2g';
}

export function prefetchLink(target: EventTarget | null): HTMLAnchorElement | null {
    if (!(target instanceof Element)) {
        return null;
    }
    const link = target.closest('a[href]');
    return link instanceof HTMLAnchorElement && link.matches(SCOPES) ? link : null;
}

export class Prefetcher {
    private readonly store = new Map<string, Entry>();
    private readonly refused = new Map<string, number>();
    private inFlight = 0;
    private hover: { readonly link: HTMLAnchorElement; readonly timer: ReturnType<typeof setTimeout> } | null = null;

    constructor(
        private readonly doc: Document,
        private readonly host: PrefetchHost,
        private readonly now: () => number = () => Date.now(),
        private readonly limited: () => boolean = () => constrained(),
    ) {}

    bind(signal: AbortSignal): void {
        const options = { signal, passive: true, capture: true };
        this.doc.addEventListener(
            'pointerover',
            (event) => {
                if (event.pointerType !== 'mouse') {
                    return;
                }
                const link = prefetchLink(event.target);
                if (link === null || this.hover?.link === link) {
                    return;
                }
                this.cancelHover();
                this.hover = {
                    link,
                    timer: setTimeout(() => {
                        this.hover = null;
                        this.intent(link);
                    }, HOVER_DELAY_MS),
                };
            },
            options,
        );
        this.doc.addEventListener(
            'pointerout',
            (event) => {
                const hovered = this.hover?.link ?? null;
                const next = event.relatedTarget;
                if (hovered !== null && prefetchLink(event.target) === hovered && !(next instanceof Node && hovered.contains(next))) {
                    this.cancelHover();
                }
            },
            options,
        );
        this.doc.addEventListener(
            'focusin',
            (event) => {
                const link = prefetchLink(event.target);
                if (link !== null && link.matches(':focus-visible')) {
                    this.intent(link);
                }
            },
            options,
        );
        for (const type of ['pointerdown', 'touchstart'] as const) {
            this.doc.addEventListener(
                type,
                (event) => {
                    const link = prefetchLink(event.target);
                    if (link !== null) {
                        this.intent(link);
                    }
                },
                options,
            );
        }
    }

    take(path: string): Promise<Answer> | null {
        const entry = this.store.get(path);
        if (entry === undefined) {
            return null;
        }
        this.store.delete(path);
        if (this.now() - entry.at > PREFETCH_TTL_MS) {
            entry.controller.abort();
            return null;
        }
        return entry.answer;
    }

    clear(): void {
        this.cancelHover();
        for (const entry of this.store.values()) {
            entry.controller.abort();
        }
        this.store.clear();
    }

    size(): number {
        return this.store.size;
    }

    private cancelHover(): void {
        if (this.hover !== null) {
            clearTimeout(this.hover.timer);
            this.hover = null;
        }
    }

    private intent(link: HTMLAnchorElement): void {
        const path = this.host.target(link);
        if (path === null || this.limited() || this.doc.visibilityState === 'hidden' || this.inFlight >= MAX_IN_FLIGHT || this.host.pending()) {
            return;
        }
        const at = this.now();
        const refusedAt = this.refused.get(path);
        if (refusedAt !== undefined && at - refusedAt < REFUSED_TTL_MS) {
            return;
        }
        const existing = this.store.get(path);
        if (existing !== undefined && at - existing.at <= PREFETCH_TTL_MS) {
            return;
        }
        existing?.controller.abort();
        while (this.store.size >= MAX_STORE) {
            const oldest = this.store.entries().next();
            if (oldest.done === true) {
                break;
            }
            oldest.value[1].controller.abort();
            this.store.delete(oldest.value[0]);
        }
        const controller = new AbortController();
        this.inFlight += 1;
        const answer = this.host.request(path, controller.signal).then(
            (result) => {
                this.inFlight -= 1;
                if (result.kind === 'refused' || (result.kind === 'envelope' && (result.envelope.page.class === 'protected' || result.envelope.page.class === 'secret' || result.envelope.status !== 200))) {
                    this.refused.set(path, this.now());
                    if (this.store.get(path)?.answer === answer) {
                        this.store.delete(path);
                    }
                    return { kind: 'refused' } as const;
                }
                return result;
            },
            () => {
                this.inFlight -= 1;
                return { kind: 'aborted' } as const;
            },
        );
        this.store.set(path, { answer, at, controller });
    }
}
