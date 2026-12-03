import { roll } from '../motion/label';
import { browserFetch, getJson, sameOriginPath, type Fetcher } from './http';
import { formatNumber, t, tn } from './i18n';
import { browserClock, browserPage, type PageSignals, type PollClock } from './poller';

const COUNT_PATH = /^\/inbox\/count$/;
const POLL_MS = 60_000;
const MAX_FAILURES = 3;
const MAX_REPLY_BYTES = 256;
const CAP = 99;

export function readUnread(body: unknown): number | null {
    if (typeof body !== 'object' || body === null || Array.isArray(body)) {
        return null;
    }
    const keys = Object.keys(body);
    const unread: unknown = Reflect.get(body, 'unread');
    return keys.length === 1 && typeof unread === 'number' && Number.isSafeInteger(unread) && unread >= 0 ? unread : null;
}

export function unreadText(unread: number): string {
    return unread === 0 ? '' : unread > CAP ? `${formatNumber(CAP)}+` : formatNumber(unread);
}

function shownNumber(node: HTMLElement): number {
    const digits = node.textContent.replace(/[^0-9]/g, '');
    return node.hidden || digits === '' ? 0 : Number(digits);
}

export function renderUnread(node: HTMLElement, unread: number): void {
    const text = unreadText(unread);
    const before = shownNumber(node);
    if (unread === 0 || node.hidden || node.textContent === '') {
        node.hidden = unread === 0;
        node.textContent = text;
    } else {
        roll(node, text, unread >= before ? 1 : -1);
    }
    const summary = node.closest('summary');
    if (summary !== null) {
        if (unread === 0) {
            summary.removeAttribute('aria-label');
        } else {
            summary.setAttribute('aria-label', t('meUnread', { count: unread > CAP ? `${formatNumber(CAP)}+` : formatNumber(unread) }));
        }
        return;
    }
    const link = node.closest('a');
    if (link === null || link.closest('.menu-list') !== null) {
        return;
    }
    if (unread === 0) {
        link.removeAttribute('aria-label');
    } else {
        link.setAttribute('aria-label', tn('inboxUnread', Math.min(unread, CAP)));
    }
}

export function renderAllUnread(doc: Document, unread: number): void {
    for (const node of Array.from(doc.querySelectorAll('[data-inbox-count]'))) {
        if (node instanceof HTMLElement) {
            renderUnread(node, unread);
        }
    }
}

export function bindInboxCount(doc: Document, fetcher: Fetcher = browserFetch, clock: PollClock = browserClock, page: PageSignals = browserPage): boolean {
    const node = doc.querySelector('[data-inbox-count][data-count-url]');
    if (!(node instanceof HTMLElement)) {
        return false;
    }
    const path = sameOriginPath(node.dataset['countUrl'] ?? '', COUNT_PATH, location.origin);
    if (path === null) {
        return false;
    }
    let failures = 0;
    let stopped = false;
    let cancel: (() => void) | null = null;
    let lastAt = clock.now();
    let unsubscribe: (() => void) | null = null;
    const stop = (): void => {
        stopped = true;
        cancel?.();
        cancel = null;
        unsubscribe?.();
        unsubscribe = null;
    };
    const schedule = (ms: number): void => {
        cancel?.();
        cancel = stopped ? null : clock.later(() => {
            cancel = null;
            void tick();
        }, ms);
    };
    const refresh = async (): Promise<void> => {
        lastAt = clock.now();
        const outcome = await getJson(fetcher, path, MAX_REPLY_BYTES, location.origin);
        const unread = outcome.kind === 'ok' ? readUnread(outcome.body) : null;
        if (unread === null) {
            failures += 1;
            if (failures >= MAX_FAILURES || outcome.kind === 'gone') {
                stop();
            }
            return;
        }
        failures = 0;
        renderAllUnread(doc, unread);
    };
    const tick = async (): Promise<void> => {
        if (stopped) {
            return;
        }
        if (page.visible()) {
            await refresh();
        }
        schedule(POLL_MS);
    };
    unsubscribe = page.onReturn(() => {
        if (!stopped && clock.now() - lastAt >= POLL_MS) {
            schedule(0);
        }
    });
    schedule(POLL_MS);
    return true;
}
