import { el } from './dom';
import { browserFetch, getJson, type Fetcher } from './http';
import { bracketed, t } from './i18n';
import { AGAIN, browserClock, browserPage, Poller, type PageSignals, type PollClock, type PollStep } from './poller';
import { reveal, swapText } from './reveal';

export const LIVE_POLL_MS = 20_000;
export const LIVE_HIDDEN_MS = 600_000;
export const LIVE_MAX_ITEMS = 50;
export const LIVE_MAX_NEW = 999;
const MAX_REPLY_BYTES = 262_144;
const MAX_SEQ = Number.MAX_SAFE_INTEGER;
const FIRST_PAGE = '/live';

export interface LiveDelta {
    readonly seq: number;
    readonly fresh: number;
}

function seqOf(value: unknown): number | null {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 && value <= MAX_SEQ ? value : null;
}

export function readDelta(body: unknown, after: number): LiveDelta | null {
    if (typeof body !== 'object' || body === null || Array.isArray(body)) {
        return null;
    }
    const seq = seqOf(Reflect.get(body, 'seq'));
    const items: unknown = Reflect.get(body, 'items');
    if (seq === null || seq < after || !Array.isArray(items) || items.length > LIVE_MAX_ITEMS) {
        return null;
    }
    let previous = after;
    let fresh = 0;
    for (const item of items) {
        const itemSeq = typeof item === 'object' && item !== null ? seqOf(Reflect.get(item, 'seq')) : null;
        if (itemSeq === null || itemSeq > seq) {
            return null;
        }
        if (itemSeq > after && itemSeq !== previous) {
            fresh += 1;
            previous = Math.max(previous, itemSeq);
        }
    }
    return { seq, fresh };
}

export interface LiveOptions {
    readonly fetcher?: Fetcher;
    readonly clock?: PollClock;
    readonly page?: PageSignals;
    readonly navigate?: (path: string) => void;
}

export function bindLive(doc: Document, options: LiveOptions = {}): Poller | null {
    const root = doc.querySelector('[data-live][data-seq]');
    const list = root?.querySelector('ol.plist') ?? null;
    if (!(root instanceof HTMLElement) || location.pathname !== FIRST_PAGE) {
        return null;
    }
    let seq = seqOf(Number(root.dataset['seq']));
    if (seq === null || !/^[0-9]{1,16}$/.test(root.dataset['seq'] ?? '')) {
        return null;
    }
    const fetcher = options.fetcher ?? browserFetch;
    const navigate = options.navigate ?? ((path: string) => location.assign(path));
    let fresh = 0;
    const button = el('button', { className: 'linkish live-new', attrs: { type: 'button' } });
    button.hidden = true;
    button.addEventListener('click', () => {
        button.disabled = true;
        navigate(FIRST_PAGE);
    });
    const status = el('p', { className: 'sr-only', attrs: { role: 'status', 'aria-live': 'polite' } });
    if (list === null) {
        root.append(button, status);
    } else {
        list.before(button, status);
    }
    const signals = options.page ?? browserPage;
    const task = async (): Promise<PollStep> => {
        if (!signals.visible()) {
            return AGAIN;
        }
        const current = seq ?? 0;
        const outcome = await getJson(fetcher, `/j/live/after/${String(current)}`, MAX_REPLY_BYTES, location.origin);
        if (outcome.kind === 'gone') {
            return { kind: 'stop' };
        }
        if (outcome.kind !== 'ok') {
            return { kind: 'retry', afterMs: outcome.kind === 'retry' ? outcome.afterMs : null };
        }
        const delta = readDelta(outcome.body, current);
        if (delta === null) {
            return { kind: 'retry', afterMs: null };
        }
        seq = delta.seq;
        if (delta.fresh > 0) {
            fresh = Math.min(LIVE_MAX_NEW, fresh + delta.fresh);
            const text = bracketed(t('liveShowNew', { count: fresh }));
            if (button.hidden) {
                button.textContent = text;
                reveal(button);
            } else {
                swapText(button, text);
            }
            status.textContent = text;
        }
        return AGAIN;
    };
    const poller = new Poller(task, { visibleMs: LIVE_POLL_MS, hiddenMs: LIVE_HIDDEN_MS, failureMaxMs: 300_000, minGapMs: 5_000, lifetimeMs: null }, options.clock ?? browserClock, signals);
    poller.start();
    return poller;
}
