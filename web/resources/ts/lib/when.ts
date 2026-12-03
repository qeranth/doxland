import { currentLocale, t, tn } from './i18n';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const REFRESH_MS = 60_000;
const DATETIME = /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}(?::[0-9]{2}(?:\.[0-9]{1,9})?)?(?:Z|[+-][0-9]{2}:[0-9]{2})$/;
export const TIP_TEXT = 'tipText';

const formats = new Map<string, Intl.DateTimeFormat>();
let timer: ReturnType<typeof setInterval> | null = null;

function format(key: string, options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
    const locale = currentLocale();
    const id = `${locale}|${key}`;
    let found = formats.get(id);
    if (found === undefined) {
        try {
            found = new Intl.DateTimeFormat(locale, options);
        } catch {
            found = new Intl.DateTimeFormat('en', options);
        }
        formats.set(id, found);
    }
    return found;
}

export function parseWhen(value: string | null): Date | null {
    if (value === null || !DATETIME.test(value)) {
        return null;
    }
    const date = new Date(value);
    return Number.isNaN(date.getTime()) ? null : date;
}

export function exactText(at: Date): string {
    return format('exact', { dateStyle: 'medium', timeStyle: 'short' }).format(at);
}

export function fullDateText(at: Date): string {
    return format('date', { year: 'numeric', month: 'short', day: 'numeric' }).format(at);
}

export function dateText(at: Date, now: Date): string {
    return at.getFullYear() === now.getFullYear() ? format('day', { month: 'short', day: 'numeric' }).format(at) : fullDateText(at);
}

export function relativeText(at: Date, now: Date, future: boolean): string {
    const delta = at.getTime() - now.getTime();
    if (future) {
        const ahead = Math.max(delta, 0);
        if (ahead < 45 * MINUTE) {
            return tn('whenInMinutes', Math.max(1, Math.ceil(ahead / MINUTE)));
        }
        if (ahead < 22 * HOUR) {
            return tn('whenInHours', Math.round(ahead / HOUR));
        }
        if (ahead <= 30 * DAY) {
            return tn('whenInDays', Math.max(1, Math.round(ahead / DAY)));
        }
        return dateText(at, now);
    }
    const ago = Math.max(-delta, 0);
    if (ago < 45_000) {
        return t('whenJustNow');
    }
    if (ago < 45 * MINUTE) {
        return tn('whenMinutesAgo', Math.max(1, Math.floor(ago / MINUTE)));
    }
    if (ago < 22 * HOUR) {
        return tn('whenHoursAgo', Math.max(1, Math.floor(ago / HOUR)));
    }
    if (ago < 48 * HOUR) {
        return t('whenYesterday');
    }
    if (ago < 7 * DAY) {
        return tn('whenDaysAgo', Math.floor(ago / DAY));
    }
    return dateText(at, now);
}

export function setExact(node: HTMLElement, text: string): void {
    if (node.dataset[TIP_TEXT] !== undefined) {
        node.dataset[TIP_TEXT] = text;
        return;
    }
    node.title = text;
}

function textHolder(node: HTMLElement): HTMLElement {
    const inner = node.querySelector(':scope > span.when');
    return inner instanceof HTMLElement ? inner : node;
}

export function renderWhen(root: ParentNode, now: Date = new Date()): void {
    for (const node of root.querySelectorAll('time[data-when]')) {
        if (!(node instanceof HTMLElement)) {
            continue;
        }
        const at = parseWhen(node.getAttribute('datetime'));
        if (at === null) {
            continue;
        }
        setExact(node, exactText(at));
        const holder = textHolder(node);
        const text = relativeText(at, now, node.dataset['when'] === 'future');
        if (holder.textContent !== text) {
            holder.textContent = text;
        }
    }
}

export function bindWhen(doc: Document): void {
    renderWhen(doc);
    if (timer !== null) {
        return;
    }
    timer = setInterval(() => {
        if (doc.visibilityState === 'visible') {
            renderWhen(doc);
        }
    }, REFRESH_MS);
    doc.addEventListener('visibilitychange', () => {
        if (doc.visibilityState === 'visible') {
            renderWhen(doc);
        }
    });
}
