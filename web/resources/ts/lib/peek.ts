import { el } from './dom';
import { browserFetch, getJson, type Fetcher } from './http';
import { t, tn } from './i18n';
import { USERNAME, type Rank } from './islands';
import { parseWhen, relativeText } from './when';

export interface PeekData {
    readonly id: string;
    readonly title: string;
    readonly author: string | null;
    readonly rank: Rank | null;
    readonly at: Date;
    readonly lines: number;
    readonly head: readonly string[];
}

export const PASTE_ID = /^[0-9A-Za-z]{12}$/;
const KEYS = ['id', 'title', 'author', 'rank', 'at', 'lines', 'head'];
const HOVER = '(hover: hover) and (pointer: fine)';
const SHOW_DELAY_MS = 400;
const HIDE_DELAY_MS = 100;
const TIMEOUT_MS = 5000;
const MAX_REPLY_BYTES = 8192;
const MAX_CACHED = 50;
const MAX_HEAD = 6;
const MAX_HEAD_CHARS = 80;
const MAX_TITLE_CHARS = 200;
const MAX_LINES = 10_000_000;
const CARD_ID = 'doxland-peek';
const GAP = 6;

function codePointLength(text: string): number {
    return [...text].length;
}

export function parsePeek(body: unknown, id: string): PeekData | null {
    if (typeof body !== 'object' || body === null || Array.isArray(body)) {
        return null;
    }
    const own = Object.keys(body);
    if (own.length !== KEYS.length || !KEYS.every((key) => own.includes(key))) {
        return null;
    }
    const data = body as Readonly<Record<string, unknown>>;
    const title = data['title'];
    const author = data['author'];
    const rank = data['rank'];
    const lines = data['lines'];
    const head = data['head'];
    const at = typeof data['at'] === 'string' ? parseWhen(data['at']) : null;
    if (
        data['id'] !== id ||
        typeof title !== 'string' ||
        codePointLength(title) > MAX_TITLE_CHARS ||
        (author !== null && (typeof author !== 'string' || !USERNAME.test(author))) ||
        (rank !== null && rank !== 'user' && rank !== 'rich' && rank !== 'elite') ||
        at === null ||
        typeof lines !== 'number' ||
        !Number.isSafeInteger(lines) ||
        lines < 0 ||
        lines > MAX_LINES ||
        !Array.isArray(head) ||
        head.length > MAX_HEAD ||
        !head.every((line) => typeof line === 'string' && codePointLength(line) <= MAX_HEAD_CHARS)
    ) {
        return null;
    }
    return { id, title, author, rank, at, lines, head: head.map(String) };
}

export function metaLine(data: Pick<PeekData, 'author' | 'rank' | 'at' | 'lines'>, now: Date = new Date()): string {
    const author = data.author === null ? t('metaAnonymous') : data.rank === 'rich' || data.rank === 'elite' ? `${data.author} [${data.rank}]` : data.author;
    return [author, relativeText(data.at, now, false), tn('lines', data.lines)].join(' · ');
}

export interface Peeker {
    show(link: HTMLAnchorElement): Promise<void>;
    hide(): void;
}

export function createPeeker(doc: Document, fetcher: Fetcher = browserFetch): Peeker {
    const cache = new Map<string, PeekData | null>();
    let card: HTMLElement | null = null;
    let owner: HTMLAnchorElement | null = null;
    let generation = 0;

    const remember = (id: string, data: PeekData | null): void => {
        cache.delete(id);
        cache.set(id, data);
        while (cache.size > MAX_CACHED) {
            const oldest = cache.keys().next().value;
            if (oldest === undefined) {
                break;
            }
            cache.delete(oldest);
        }
    };

    const load = async (id: string): Promise<PeekData | null> => {
        if (cache.has(id)) {
            return cache.get(id) ?? null;
        }
        const outcome = await getJson(fetcher, `/j/peek/${id}`, MAX_REPLY_BYTES, location.origin, { credentials: 'omit', timeoutMs: TIMEOUT_MS });
        if (outcome.kind === 'ok' || outcome.kind === 'gone') {
            const data = outcome.kind === 'ok' ? parsePeek(outcome.body, id) : null;
            remember(id, data);
            return data;
        }
        return null;
    };

    const hide = (): void => {
        generation += 1;
        if (owner !== null) {
            owner.removeAttribute('aria-describedby');
        }
        owner = null;
        card?.remove();
        card = null;
    };

    const place = (node: HTMLElement, link: HTMLAnchorElement): void => {
        const anchor = link.getBoundingClientRect();
        const box = node.getBoundingClientRect();
        const width = doc.documentElement.clientWidth || innerWidth;
        const below = anchor.bottom + GAP + box.height <= innerHeight || anchor.top - GAP - box.height < 0;
        node.classList.toggle('peek-above', !below);
        const top = (below ? anchor.bottom + GAP : anchor.top - GAP - box.height) + scrollY;
        const left = Math.max(GAP, Math.min(anchor.left, width - box.width - GAP)) + scrollX;
        node.style.top = `${String(Math.round(top))}px`;
        node.style.left = `${String(Math.round(left))}px`;
    };

    const show = async (link: HTMLAnchorElement): Promise<void> => {
        const id = link.dataset['peek'] ?? '';
        if (!PASTE_ID.test(id)) {
            return;
        }
        hide();
        const mine = generation;
        const data = await load(id);
        if (data === null || mine !== generation || !link.isConnected) {
            return;
        }
        const node = el('div', { className: 'peek', attrs: { id: CARD_ID, role: 'tooltip' } }, [
            el('p', { className: 'peek-title', text: data.title === '' ? t('e2eUntitled') : data.title }),
            el('p', { className: 'peek-meta', text: metaLine(data) }),
            el('pre', { className: 'peek-head', text: data.head.join('\n'), attrs: { dir: 'auto' } }),
        ]);
        node.addEventListener('pointerenter', () => {
            cancelHide();
        });
        node.addEventListener('pointerleave', () => {
            scheduleHide();
        });
        doc.body.append(node);
        card = node;
        owner = link;
        link.setAttribute('aria-describedby', CARD_ID);
        place(node, link);
    };

    let showTimer: ReturnType<typeof setTimeout> | null = null;
    let hideTimer: ReturnType<typeof setTimeout> | null = null;
    const cancelHide = (): void => {
        if (hideTimer !== null) {
            clearTimeout(hideTimer);
            hideTimer = null;
        }
    };
    const cancelShow = (): void => {
        if (showTimer !== null) {
            clearTimeout(showTimer);
            showTimer = null;
        }
    };
    const scheduleHide = (): void => {
        cancelShow();
        cancelHide();
        hideTimer = setTimeout(() => {
            hideTimer = null;
            hide();
        }, HIDE_DELAY_MS);
    };

    const linkOf = (target: EventTarget | null): HTMLAnchorElement | null => {
        const found = target instanceof Element ? target.closest('a[data-peek]') : null;
        return found instanceof HTMLAnchorElement ? found : null;
    };

    if (typeof matchMedia === 'function' && matchMedia(HOVER).matches) {
        doc.addEventListener('pointerover', (event) => {
            const link = linkOf(event.target);
            if (link === null || event.pointerType !== 'mouse') {
                return;
            }
            cancelHide();
            if (link === owner) {
                return;
            }
            cancelShow();
            showTimer = setTimeout(() => {
                showTimer = null;
                void show(link);
            }, SHOW_DELAY_MS);
        });
        doc.addEventListener('pointerout', (event) => {
            const link = linkOf(event.target);
            const next = event.relatedTarget;
            if (link !== null && !(next instanceof Node && (link.contains(next) || card?.contains(next) === true))) {
                scheduleHide();
            }
        });
    }
    doc.addEventListener('keydown', (event) => {
        if (event.key === 'Escape' && card !== null) {
            hide();
        }
    });
    doc.addEventListener('focusout', (event) => {
        if (owner !== null && event.target === owner) {
            hide();
        }
    });
    return { show, hide };
}
