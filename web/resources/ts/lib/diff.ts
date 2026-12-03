import type { Diff, DiffHunk, DiffLine, LineKind } from './diff-model';
import { el } from './dom';
import { t, tn } from './i18n';
import { appendMarked } from './lines';

const SIGNS: Readonly<Record<LineKind, string>> = { eq: ' ', del: '-', ins: '+' };

function numberCell(value: number | null, extra = ''): HTMLTableCellElement {
    return el('td', { className: `dn${extra}`, text: value === null ? '' : String(value) });
}

function codeCell(line: DiffLine, className: string): HTMLTableCellElement {
    const cell = el('td', { className });
    for (const [cls, text] of line.segments) {
        const target = cls === 'd' ? el('del') : cls === 'a' ? el('ins') : null;
        appendMarked(target ?? cell, text);
        if (target !== null) {
            cell.append(target);
        }
    }
    if (line.cut) {
        cell.append(el('span', { className: 'd-cut', text: '…' }));
    }
    return cell;
}

export function hunkHeader(item: DiffHunk): string {
    return `@@ -${item.oldStart},${item.oldCount} +${item.newStart},${item.newCount} @@`;
}

function headerRow(item: DiffHunk): HTMLTableRowElement {
    return el('tr', { className: 'd-hunk' }, [el('td', { text: hunkHeader(item), attrs: { colspan: '4' } })]);
}

export function pairs(lines: readonly DiffLine[]): [DiffLine | null, DiffLine | null][] {
    const rows: [DiffLine | null, DiffLine | null][] = [];
    let deleted: DiffLine[] = [];
    let inserted: DiffLine[] = [];
    const flush = (): void => {
        for (let index = 0; index < Math.max(deleted.length, inserted.length); index += 1) {
            rows.push([deleted[index] ?? null, inserted[index] ?? null]);
        }
        deleted = [];
        inserted = [];
    };
    for (const item of lines) {
        if (item.kind === 'eq' || (item.kind === 'del' && inserted.length > 0)) {
            flush();
        }
        if (item.kind === 'eq') {
            rows.push([item, item]);
        } else if (item.kind === 'del') {
            deleted.push(item);
        } else {
            inserted.push(item);
        }
    }
    flush();
    return rows;
}

export function unifiedTable(diff: Diff): HTMLTableElement {
    const body = el('tbody');
    for (const item of diff.hunks) {
        body.append(headerRow(item));
        for (const entry of item.lines) {
            body.append(el('tr', { className: `d-${entry.kind}` }, [numberCell(entry.old), numberCell(entry.new), el('td', { className: 'ds', text: SIGNS[entry.kind] }), codeCell(entry, 'dc')]));
        }
    }
    return el('table', { className: 'paste-diff', attrs: { dir: 'ltr' } }, [body]);
}

function side(entry: DiffLine | null, changed: 'del' | 'ins'): HTMLTableCellElement[] {
    if (entry === null) {
        return [el('td', { className: 'dn d-none' }), el('td', { className: 'dc d-none' })];
    }
    return [numberCell(changed === 'del' ? entry.old : entry.new), codeCell(entry, entry.kind === 'eq' ? 'dc' : `dc d-${entry.kind}`)];
}

export function splitTable(diff: Diff): HTMLTableElement {
    const colgroup = el('colgroup', {}, [el('col', { className: 'c-num' }), el('col'), el('col', { className: 'c-num' }), el('col')]);
    const body = el('tbody');
    for (const item of diff.hunks) {
        body.append(headerRow(item));
        for (const [old, next] of pairs(item.lines)) {
            body.append(el('tr', { className: 'd-row' }, [...side(old, 'del'), ...side(next, 'ins')]));
        }
    }
    return el('table', { className: 'paste-diff paste-diff-split', attrs: { dir: 'ltr' } }, [colgroup, body]);
}

function extra<T extends HTMLElement>(node: T): T {
    node.setAttribute('data-diff-extra', '');
    return node;
}

export function renderDiff(target: HTMLElement, diff: Diff): void {
    for (const node of Array.from(target.parentElement?.querySelectorAll('[data-diff-extra]') ?? [])) {
        node.remove();
    }
    const before: HTMLElement[] = [
        extra(
            el('div', { className: 'diff-head' }, [
                el('p', { className: 'diff-stats meta' }, [
                    el('span', { className: 'added', text: tn('diffAdded', diff.added) }),
                    document.createTextNode(' · '),
                    el('span', { className: 'removed', text: tn('diffRemoved', diff.removed) }),
                    document.createTextNode(' · '),
                    el('span', { text: tn('diffUnchanged', diff.unchanged) }),
                ]),
            ]),
        ),
    ];
    if (diff.identical) {
        before.push(extra(el('p', { className: 'notice notice-info', text: `[*] ${t('diffIdentical')}` })));
        target.replaceChildren();
        target.before(...before);
        return;
    }
    if (diff.mode === 'coarse') {
        before.push(extra(el('p', { className: 'notice notice-info', text: `[*] ${t('diffCoarse')}` })));
    }
    if (diff.truncated) {
        before.push(extra(el('p', { className: 'notice notice-info', text: `[*] ${t('diffTruncated')}` })));
    }
    target.before(...before);
    target.replaceChildren(el('div', { className: 'code diff-split', attrs: { dir: 'ltr' } }, [splitTable(diff)]), el('div', { className: 'code diff-unified', attrs: { dir: 'ltr' } }, [unifiedTable(diff)]));
    target.after(extra(el('p', { className: 'hint', text: t('diffLegend') })));
}
