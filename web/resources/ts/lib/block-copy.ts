import { bindCopyButton, clipboardAvailable } from './clipboard';
import { query, queryAll } from './dom';
import { t } from './i18n';

const RANGE = /^([1-9][0-9]{0,6})-([1-9][0-9]{0,6})$/;

export function copyRange(button: HTMLElement): { readonly from: number; readonly to: number } | null {
    const match = RANGE.exec(button.dataset['copyLines'] ?? '');
    if (match === null) {
        return null;
    }
    const from = Number(match[1]);
    const to = Number(match[2]);
    return from <= to ? { from, to } : null;
}

export class LineIndex {
    private starts: number[] | null = null;

    constructor(private readonly text: string) {}

    lines(from: number, to: number): string | null {
        const starts = this.index();
        const count = starts.length - 1;
        if (from < 1 || to > count || from > to) {
            return null;
        }
        const start = (starts[from - 1] ?? 0) + (from === 1 && this.text.startsWith('\ufeff') ? 1 : 0);
        return this.text.slice(start, (starts[to] ?? this.text.length) - 1);
    }

    private index(): number[] {
        if (this.starts !== null) {
            return this.starts;
        }
        const starts = [0];
        let at = this.text.indexOf('\n');
        while (at !== -1) {
            starts.push(at + 1);
            at = this.text.indexOf('\n', at + 1);
        }
        if (!this.text.endsWith('\n') && this.text !== '') {
            starts.push(this.text.length + 1);
        }
        this.starts = starts;
        return starts;
    }
}

export function copySourceText(root: ParentNode): string | null {
    const source = query(root, '#paste-text', HTMLTextAreaElement);
    return source === null ? null : source.defaultValue;
}

export function bindBlockCopy(root: ParentNode, source: () => string | null): void {
    if (!clipboardAvailable()) {
        return;
    }
    let index: { readonly text: string; readonly lines: LineIndex } | null = null;
    const linesOf = (text: string): LineIndex => {
        if (index === null || index.text !== text) {
            index = { text, lines: new LineIndex(text) };
        }
        return index.lines;
    };
    for (const button of queryAll(root, 'button.b-copy[data-copy-lines]', HTMLButtonElement)) {
        const range = copyRange(button);
        const initial = source();
        if (range === null || initial === null || linesOf(initial).lines(range.from, range.to) === null) {
            continue;
        }
        const target = button.closest('figure')?.querySelector('.b-body, .b-table');
        bindCopyButton(
            button,
            () => {
                const text = source();
                const lines = text === null ? null : linesOf(text).lines(range.from, range.to);
                return lines === null ? null : { text: lines, target: target instanceof HTMLElement ? target : null };
            },
            () => t('copiedBlock', { from: range.from, to: range.to }),
        );
        button.hidden = false;
    }
}
