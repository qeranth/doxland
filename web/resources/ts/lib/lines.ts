import { el } from './dom';
import { formatFragment, parseFragment, type LineRange } from './fragment';
import { MARKERS, markerHex, PROSE_MARKERS } from './intel-markers';

export function splitLines(text: string): string[] {
    if (text === '') {
        return [];
    }
    const lines = text.split('\n');
    if (text.endsWith('\n')) {
        lines.pop();
    }
    return lines.map((line) => (line.endsWith('\r') ? line.slice(0, -1) : line));
}

function markerOf(doc: Document, char: string): HTMLSpanElement {
    const node = doc.createElement('span');
    node.className = 't-cc';
    node.textContent = `[U+${markerHex(char)}]`;
    return node;
}

function appendWith(parent: Element, text: string, pattern: RegExp): void {
    const doc = parent.ownerDocument;
    let last = 0;
    for (const match of text.matchAll(pattern)) {
        if (match.index > last) {
            parent.append(text.slice(last, match.index));
        }
        parent.append(markerOf(doc, match[0]));
        last = match.index + match[0].length;
    }
    if (last < text.length) {
        parent.append(text.slice(last));
    }
}

export function appendMarked(parent: Element, text: string): void {
    appendWith(parent, text, MARKERS);
}

export function appendProseText(parent: Element, text: string): void {
    appendWith(parent, text, PROSE_MARKERS);
}

function lineCell(line: string): HTMLTableCellElement {
    const cell = el('td', { className: 'lc' });
    appendMarked(cell, line);
    return cell;
}

export const MAX_RENDERED_LINES = 10_000;
export const MAX_RENDERED_CHARS = 1_048_576;

export interface RenderLimits {
    readonly lines: number;
    readonly chars: number;
}

export interface Rendered {
    readonly shown: number;
    readonly total: number;
    readonly truncated: boolean;
}

const DEFAULT_LIMITS: RenderLimits = { lines: MAX_RENDERED_LINES, chars: MAX_RENDERED_CHARS };

function cutAt(line: string, length: number): string {
    const last = line.charCodeAt(length - 1);
    return line.slice(0, last >= 0xd800 && last <= 0xdbff ? length - 1 : length);
}

export function fillCodeTable(table: HTMLTableElement, lines: readonly string[], limits: RenderLimits = DEFAULT_LIMITS): Rendered {
    const maxLines = Math.max(1, Math.floor(limits.lines));
    const maxChars = Math.max(1, Math.floor(limits.chars));
    const body = el('tbody');
    let chars = 0;
    let shown = 0;
    let cut = false;
    for (const line of lines) {
        if (shown >= maxLines || (shown > 0 && chars + line.length > maxChars)) {
            break;
        }
        const text = line.length > maxChars - chars ? cutAt(line, maxChars - chars) : line;
        cut ||= text.length < line.length;
        chars += text.length;
        shown += 1;
        const anchor = el('a', { text: String(shown) });
        anchor.href = `#L${shown}`;
        body.append(el('tr', { attrs: { id: `L${shown}` } }, [el('td', { className: 'ln' }, [anchor]), lineCell(text)]));
    }
    table.replaceChildren(body);
    return { shown, total: lines.length, truncated: cut || shown < lines.length };
}

function lineNumberOf(target: EventTarget | null, table: HTMLTableElement): number | null {
    if (!(target instanceof Element)) {
        return null;
    }
    const link = target.closest('td.ln a');
    if (link === null || !table.contains(link)) {
        return null;
    }
    const row = link.closest('tr');
    const match = row === null ? null : /^L([1-9][0-9]{0,6})$/.exec(row.id);
    return match === null ? null : Number(match[1]);
}

export interface LineSelection {
    apply(range: LineRange | null, scroll: boolean): void;
    current(): LineRange | null;
}

export interface LineSelectionOptions {
    readonly keepKey: boolean;
    readonly signal?: AbortSignal;
}

const bound = new WeakMap<HTMLTableElement, LineSelection>();

function rowOf(table: HTMLTableElement, n: number): HTMLTableRowElement | null {
    const id = `L${Math.trunc(n)}`;
    const candidate = table.rows[n - 1];
    if (candidate !== undefined && candidate.id === id) {
        return candidate;
    }
    for (const row of table.rows) {
        if (row.id === id) {
            return row;
        }
    }
    return null;
}

function lineCount(table: HTMLTableElement): number {
    let count = 0;
    for (const row of table.rows) {
        if (row.id.startsWith('L')) {
            count += 1;
        }
    }
    return count;
}

export function bindLineSelection(table: HTMLTableElement, options: LineSelectionOptions): LineSelection {
    const existing = bound.get(table);
    if (existing !== undefined) {
        return existing;
    }
    let selected: HTMLTableRowElement[] = [];
    let range: LineRange | null = null;
    let anchorLine: number | null = null;

    const selection: LineSelection = {
        apply(next, scroll) {
            for (const row of selected) {
                row.classList.remove('sel');
            }
            selected = [];
            range = null;
            if (next === null) {
                return;
            }
            const end = Math.min(next.end, lineCount(table));
            for (let n = next.start; n <= end; n += 1) {
                const row = rowOf(table, n);
                if (row !== null) {
                    row.classList.add('sel');
                    selected.push(row);
                }
            }
            if (selected.length === 0) {
                return;
            }
            range = { start: next.start, end };
            if (scroll) {
                selected[0]?.scrollIntoView({ block: 'start' });
            }
        },
        current() {
            return range;
        },
    };

    const writeFragment = (lines: LineRange | null): void => {
        const { secret } = parseFragment(location.hash);
        const fragment = formatFragment({ secret: options.keepKey ? secret : [], lines, hide: false });
        history.replaceState(history.state, '', fragment === '' ? location.pathname : fragment);
    };

    table.addEventListener('click', (event) => {
        const n = lineNumberOf(event.target, table);
        if (n === null || event.button !== 0 || event.ctrlKey || event.metaKey || event.altKey) {
            return;
        }
        if (event.shiftKey) {
            event.preventDefault();
            const from = anchorLine ?? range?.start ?? n;
            const next = { start: Math.min(from, n), end: Math.max(from, n) };
            writeFragment(next);
            selection.apply(next, false);
            document.getSelection()?.removeAllRanges();
            return;
        }
        anchorLine = n;
        if (options.keepKey) {
            event.preventDefault();
            const next = { start: n, end: n };
            writeFragment(next);
            selection.apply(next, false);
        }
    });

    if (options.keepKey) {
        const refreshHref = (event: Event): void => {
            const n = lineNumberOf(event.target, table);
            if (n === null || !(event.target instanceof Element)) {
                return;
            }
            const link = event.target.closest('a');
            if (link !== null) {
                const { secret } = parseFragment(location.hash);
                link.href = formatFragment({ secret, lines: { start: n, end: n }, hide: false });
            }
        };
        table.addEventListener('mouseover', refreshHref);
        table.addEventListener('focusin', refreshHref);
    }

    addEventListener(
        'hashchange',
        () => {
            const { lines } = parseFragment(location.hash);
            selection.apply(lines, lines !== null && lines.start !== lines.end);
            if (lines !== null) {
                anchorLine = lines.start;
            }
        },
        options.signal === undefined ? {} : { signal: options.signal },
    );

    const initial = parseFragment(location.hash).lines;
    if (initial !== null) {
        anchorLine = initial.start;
        selection.apply(initial, options.keepKey || initial.start !== initial.end);
    }
    bound.set(table, selection);
    return selection;
}

const scrolled = new WeakSet<HTMLElement>();

function scrollToLine(root: HTMLElement): void {
    const lines = parseFragment(location.hash).lines;
    if (lines === null) {
        return;
    }
    const target = root.ownerDocument.getElementById(`L${lines.start}`);
    if (target !== null && root.contains(target)) {
        target.scrollIntoView({ block: 'start' });
    }
}

export function bindRangeScroll(root: HTMLElement, signal: AbortSignal | null = null): void {
    if (scrolled.has(root)) {
        return;
    }
    scrolled.add(root);
    addEventListener(
        'hashchange',
        () => {
            if (root.isConnected) {
                scrollToLine(root);
            }
        },
        signal === null ? {} : { signal },
    );
    scrollToLine(root);
}
