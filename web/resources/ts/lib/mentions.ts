import { el, queryAll } from './dom';
import { t } from './i18n';
import { readIsland, USERNAME } from './islands';

const TOKEN = /(?:^|[^A-Za-z0-9_@])@([A-Za-z0-9_]{2,24})$/;
const MAX_NAMES = 500;
const MAX_SHOWN = 8;
const bound = new WeakSet<HTMLTextAreaElement>();
let sequence = 0;

export function mentionNames(value: unknown): string[] {
    if (!Array.isArray(value)) {
        return [];
    }
    const seen = new Set<string>();
    const out: string[] = [];
    for (const name of value.slice(0, MAX_NAMES)) {
        if (typeof name === 'string' && USERNAME.test(name) && !seen.has(name.toLowerCase())) {
            seen.add(name.toLowerCase());
            out.push(name);
        }
    }
    return out;
}

export interface Query {
    readonly prefix: string;
    readonly start: number;
    readonly end: number;
}

export function mentionQuery(text: string, caret: number): Query | null {
    const before = text.slice(Math.max(0, caret - 64), caret);
    const match = TOKEN.exec(before);
    const prefix = match?.[1];
    if (prefix === undefined) {
        return null;
    }
    const after = text.charAt(caret);
    if (/[A-Za-z0-9_]/.test(after)) {
        return null;
    }
    return { prefix, start: caret - prefix.length - 1, end: caret };
}

export function suggestions(names: readonly string[], prefix: string): string[] {
    const wanted = prefix.toLowerCase();
    return names.filter((name) => name.toLowerCase().startsWith(wanted) && name.toLowerCase() !== wanted).slice(0, MAX_SHOWN);
}

function bindArea(area: HTMLTextAreaElement, names: readonly string[]): void {
    sequence += 1;
    const id = `mentions-${String(sequence)}`;
    const list = el('ul', { className: 'mentions', attrs: { id, role: 'listbox', 'aria-label': t('mentionSuggestions') } });
    list.hidden = true;
    area.after(list);
    area.setAttribute('aria-autocomplete', 'list');
    area.setAttribute('aria-controls', id);
    area.setAttribute('aria-expanded', 'false');
    let options: string[] = [];
    let active = 0;
    let query: Query | null = null;

    const close = (): void => {
        options = [];
        query = null;
        list.hidden = true;
        list.replaceChildren();
        area.setAttribute('aria-expanded', 'false');
        area.removeAttribute('aria-activedescendant');
    };

    const mark = (): void => {
        list.querySelectorAll('[role=option]').forEach((node, index) => {
            node.setAttribute('aria-selected', index === active ? 'true' : 'false');
        });
        area.setAttribute('aria-activedescendant', `${id}-${String(active)}`);
    };

    const pick = (index: number): void => {
        const name = options[index];
        const current = query;
        if (name === undefined || current === null) {
            return;
        }
        const insert = `@${name} `;
        area.setRangeText(insert, current.start, current.end, 'end');
        close();
        area.dispatchEvent(new Event('input', { bubbles: true }));
    };

    const update = (): void => {
        const caret = area.selectionStart;
        query = area.selectionEnd === caret ? mentionQuery(area.value, caret) : null;
        options = query === null ? [] : suggestions(names, query.prefix);
        if (options.length === 0) {
            close();
            return;
        }
        active = Math.min(active, options.length - 1);
        list.replaceChildren(
            ...options.map((name, index) => {
                const option = el('li', { text: `@${name}`, attrs: { id: `${id}-${String(index)}`, role: 'option', 'aria-selected': 'false' } });
                option.addEventListener('pointerdown', (event) => {
                    event.preventDefault();
                    pick(index);
                });
                return option;
            }),
        );
        list.hidden = false;
        area.setAttribute('aria-expanded', 'true');
        mark();
    };

    area.addEventListener('input', (event) => {
        if (event instanceof InputEvent && event.isComposing) {
            return;
        }
        active = 0;
        update();
    });
    area.addEventListener('keydown', (event) => {
        if (list.hidden || options.length === 0 || event.isComposing) {
            return;
        }
        switch (event.key) {
            case 'ArrowDown':
                active = (active + 1) % options.length;
                mark();
                break;
            case 'ArrowUp':
                active = (active - 1 + options.length) % options.length;
                mark();
                break;
            case 'Enter':
            case 'Tab':
                if (event.shiftKey || event.ctrlKey || event.metaKey || event.altKey) {
                    return;
                }
                pick(active);
                break;
            case 'Escape':
                close();
                event.stopPropagation();
                break;
            default:
                return;
        }
        event.preventDefault();
    });
    area.addEventListener('blur', () => {
        close();
    });
}

export function bindMentions(doc: Document): void {
    const names = mentionNames(readIsland('doxland-mention-names'));
    if (names.length === 0) {
        return;
    }
    for (const area of queryAll(doc, 'textarea[data-mentions]', HTMLTextAreaElement)) {
        if (!bound.has(area)) {
            bound.add(area);
            bindArea(area, names);
        }
    }
}
