import { flip } from '../motion/flip';
import { flash } from '../motion/ink';
import { roll } from '../motion/label';
import { popIn, popOut } from '../motion/pop';
import { closeDisclosure } from './disclose';
import { el, queryAll } from './dom';
import { browserFetch, postForm, type Fetcher } from './http';
import { formatNumber, t, tn } from './i18n';
import { csrfToken } from './islands';
import { toast } from './toast';
import { TIP_TEXT } from './when';

export const REACTIONS = ['plus', 'lol', 'heart', 'wow', 'hmm', 'thanks', 'cheer', 'confused', 'approve', 'ugh', 'happy', 'starry'] as const;
export type Reaction = (typeof REACTIONS)[number];

export interface ReactionState {
    readonly counts: ReadonlyMap<Reaction, number>;
    readonly mine: ReadonlySet<Reaction>;
}

const REACT_PATH = /^\/(?:p\/[0-9A-Za-z]{12}|comments\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/react$/;
const MAX_COUNT = 1_000_000_000;
const MAX_GLYPH_CHARS = 8;
const MAX_NAME_CHARS = 80;
const bound = new WeakSet<HTMLElement>();
const boundDocuments = new WeakSet<Document>();

export function isReaction(value: unknown): value is Reaction {
    return typeof value === 'string' && (REACTIONS as readonly string[]).includes(value);
}

export function parseReactionState(body: unknown): ReactionState | null {
    if (typeof body !== 'object' || body === null || Array.isArray(body)) {
        return null;
    }
    const countsRaw: unknown = Reflect.get(body, 'counts');
    const mineRaw: unknown = Reflect.get(body, 'mine');
    if (typeof countsRaw !== 'object' || countsRaw === null || Array.isArray(countsRaw) || !Array.isArray(mineRaw) || mineRaw.length > REACTIONS.length) {
        return null;
    }
    const counts = new Map<Reaction, number>();
    for (const [code, value] of Object.entries(countsRaw)) {
        if (!isReaction(code) || typeof value !== 'number' || !Number.isSafeInteger(value) || value < 0 || value > MAX_COUNT) {
            return null;
        }
        if (value > 0) {
            counts.set(code, value);
        }
    }
    const mine = new Set<Reaction>();
    for (const code of mineRaw) {
        if (!isReaction(code)) {
            return null;
        }
        mine.add(code);
    }
    return { counts, mine };
}

function reactPath(bar: HTMLElement): string | null {
    const raw = bar.dataset['reactUrl'] ?? '';
    try {
        const url = new URL(raw, location.href);
        return url.origin === location.origin && url.search === '' && url.hash === '' && REACT_PATH.test(url.pathname) ? url.pathname : null;
    } catch {
        return null;
    }
}

interface Bar {
    readonly root: HTMLElement;
    readonly picker: HTMLDetailsElement | null;
}

function chipButtons(bar: Bar): HTMLButtonElement[] {
    return queryAll(bar.root, 'button[data-reaction]', HTMLButtonElement).filter((button) => button.closest('details') === null);
}

function pickerButtons(bar: Bar): HTMLButtonElement[] {
    return bar.picker === null ? [] : queryAll(bar.picker, 'button[data-reaction]', HTMLButtonElement);
}

function countOf(button: HTMLButtonElement): number {
    const value = Number(button.dataset['count'] ?? '0');
    return Number.isSafeInteger(value) && value >= 0 ? value : 0;
}

export function readState(bar: Bar): ReactionState {
    const counts = new Map<Reaction, number>();
    const mine = new Set<Reaction>();
    for (const button of [...chipButtons(bar), ...pickerButtons(bar)]) {
        const code = button.dataset['reaction'];
        if (!isReaction(code)) {
            continue;
        }
        const count = countOf(button);
        if (count > 0 && !counts.has(code)) {
            counts.set(code, count);
        }
        if (button.getAttribute('aria-pressed') === 'true') {
            mine.add(code);
        }
    }
    return { counts, mine };
}

function label(button: HTMLButtonElement, count: number): string {
    const name = (button.dataset['name'] ?? '').slice(0, MAX_NAME_CHARS);
    return tn('reactCount', count, { name });
}

function paint(button: HTMLButtonElement, count: number, pressed: boolean, animate = false): void {
    const before = countOf(button);
    button.dataset['count'] = String(count);
    button.setAttribute('aria-pressed', pressed ? 'true' : 'false');
    const on = button.form?.elements.namedItem('on');
    if (on instanceof HTMLInputElement) {
        on.value = pressed ? '0' : '1';
    }
    const glyph = (button.dataset['glyph'] ?? '').slice(0, MAX_GLYPH_CHARS);
    const number = button.querySelector(':scope > span[data-n]');
    if (animate && number instanceof HTMLElement && button.querySelector(':scope > bdi')?.textContent === glyph) {
        roll(number, formatNumber(count), count >= before ? 1 : -1);
    } else {
        button.replaceChildren(el('bdi', { text: glyph }), ' ', el('span', { text: formatNumber(count), attrs: { 'data-n': '' } }));
    }
    const text = label(button, count);
    button.setAttribute('aria-label', text);
    button.removeAttribute('title');
    button.dataset[TIP_TEXT] = text;
}

function holderOf(start: Element, container: HTMLElement): Element {
    let node: Element = start instanceof HTMLButtonElement ? (start.form ?? start) : start;
    while (node.parentElement !== null && node.parentElement !== container) {
        node = node.parentElement;
    }
    return node;
}

function anchorFor(bar: Bar, code: string): Node | null {
    const order = REACTIONS.indexOf(code as Reaction);
    const after = chipButtons(bar).find((chip) => REACTIONS.indexOf(chip.dataset['reaction'] as Reaction) > order);
    if (after !== undefined) {
        return holderOf(after, bar.root);
    }
    return bar.picker === null ? null : holderOf(bar.picker, bar.root);
}

function makeChip(bar: Bar, entry: HTMLButtonElement): HTMLButtonElement | null {
    const form = entry.form;
    if (form === null) {
        return null;
    }
    const copy = form.cloneNode(true);
    if (!(copy instanceof HTMLFormElement)) {
        return null;
    }
    const button = copy.querySelector('button[data-reaction]');
    if (!(button instanceof HTMLButtonElement)) {
        return null;
    }
    button.removeAttribute('id');
    bar.root.insertBefore(copy, anchorFor(bar, entry.dataset['reaction'] ?? ''));
    return button;
}

export function applyState(bar: Bar, state: ReactionState, animate = false): void {
    const chips = new Map<Reaction, HTMLButtonElement>();
    const leaving: Element[] = [];
    for (const chip of chipButtons(bar)) {
        const code = chip.dataset['reaction'] ?? '';
        if (!isReaction(code) || !state.counts.has(code) || chips.has(code)) {
            leaving.push(holderOf(chip, bar.root));
            continue;
        }
        chips.set(code, chip);
    }
    const holders = (): HTMLElement[] => Array.from(bar.root.children).filter((child): child is HTMLElement => child instanceof HTMLElement && !leaving.includes(child));
    const arrived: HTMLElement[] = [];
    const settle = (): void => {
        for (const entry of pickerButtons(bar)) {
            const code = entry.dataset['reaction'];
            if (!isReaction(code)) {
                continue;
            }
            const count = state.counts.get(code) ?? 0;
            paint(entry, count, state.mine.has(code));
            if (count > 0 && !chips.has(code)) {
                const created = makeChip(bar, entry);
                if (created !== null) {
                    chips.set(code, created);
                    const holder = holderOf(created, bar.root);
                    if (holder instanceof HTMLElement) {
                        arrived.push(holder);
                    }
                }
            }
        }
        for (const [code, chip] of chips) {
            paint(chip, state.counts.get(code) ?? 0, state.mine.has(code), animate && !arrived.includes(holderOf(chip, bar.root) as HTMLElement));
        }
    };
    if (!animate) {
        for (const holder of leaving) {
            holder.remove();
        }
        settle();
        return;
    }
    const stay = holders();
    void flip(stay, settle, {
        enter: (node) => popIn(node),
    });
    for (const holder of arrived) {
        popIn(holder);
    }
    for (const holder of leaving) {
        if (!(holder instanceof HTMLElement)) {
            holder.remove();
            continue;
        }
        void popOut(holder).finished.then(() => {
            const rest = holders().filter((node) => node.isConnected);
            void flip(rest, () => {
                holder.remove();
            });
        });
    }
}

export function toggled(state: ReactionState, code: Reaction): ReactionState {
    const counts = new Map(state.counts);
    const mine = new Set(state.mine);
    const count = counts.get(code) ?? 0;
    if (mine.has(code)) {
        mine.delete(code);
        if (count <= 1) {
            counts.delete(code);
        } else {
            counts.set(code, count - 1);
        }
    } else {
        mine.add(code);
        counts.set(code, count + 1);
    }
    return { counts, mine };
}

function bindBar(root: HTMLElement, fetcher: Fetcher): void {
    const path = reactPath(root);
    const pickerNode = root.querySelector('details');
    if (path === null || root.dataset['can'] !== '1') {
        return;
    }
    const bar: Bar = { root, picker: pickerNode instanceof HTMLDetailsElement ? pickerNode : null };
    let busy = false;
    root.addEventListener('submit', (event) => {
        const submitter = event.submitter;
        if (!(submitter instanceof HTMLButtonElement) || !(event.target instanceof HTMLFormElement) || !root.contains(event.target)) {
            return;
        }
        const code = submitter.dataset['reaction'];
        if (!isReaction(code)) {
            return;
        }
        event.preventDefault();
        if (busy) {
            return;
        }
        busy = true;
        const before = readState(bar);
        const after = toggled(before, code);
        applyState(bar, after, true);
        const chip = chipButtons(bar).find((button) => button.dataset['reaction'] === code);
        if (chip !== undefined) {
            flash(chip);
        }
        if (bar.picker?.open === true) {
            void closeDisclosure(bar.picker);
        }
        const focusChip = (): void => {
            const chip = chipButtons(bar).find((button) => button.dataset['reaction'] === code);
            (chip ?? bar.picker?.querySelector('summary') ?? null)?.focus();
        };
        if (!submitter.isConnected || bar.picker?.contains(submitter) === true) {
            focusChip();
        }
        void postForm(fetcher, path, { reaction: code, on: after.mine.has(code) ? '1' : '0' }, csrfToken(), location.origin).then((outcome) => {
            busy = false;
            if (outcome.kind === 'failed') {
                applyState(bar, before, true);
                toast(t('toastFailed'), 'error');
                return;
            }
            const server = outcome.kind === 'ok' ? parseReactionState(outcome.body) : null;
            if (server !== null) {
                applyState(bar, server, true);
            }
        });
    });
    root.addEventListener('keydown', (event) => {
        if (event.key === 'Escape' && bar.picker?.open === true) {
            event.preventDefault();
            void closeDisclosure(bar.picker);
            bar.picker.querySelector('summary')?.focus();
        }
    });
}

export function bindReactions(doc: Document, fetcher: Fetcher = browserFetch): void {
    for (const root of queryAll(doc, '[data-reactions][data-react-url]', HTMLElement)) {
        if (!bound.has(root)) {
            bound.add(root);
            bindBar(root, fetcher);
        }
    }
    if (boundDocuments.has(doc)) {
        return;
    }
    boundDocuments.add(doc);
    doc.addEventListener('click', (event) => {
        const target = event.target;
        for (const picker of queryAll(doc, '[data-reactions] details[open]', HTMLDetailsElement)) {
            if (!(target instanceof Node) || !picker.contains(target)) {
                void closeDisclosure(picker);
            }
        }
    });
}
