import { bracketed, formatNumber, t, tn, type MessageKey } from './i18n';
import { languageName, safeHref, type Block, type CodeBlock, type CodeSpan, type DataBlock, type DataError, type DiffBlock, type DiffSpan, type IntelDocument, type Line, type LogBlock, type LogSpan, type Observations, type ProseSpan, type View } from './intel-model';
import { appendMarked, appendProseText, fillCodeTable, MAX_RENDERED_CHARS, MAX_RENDERED_LINES, splitLines } from './lines';

export const LINK_REL = 'nofollow ugc noopener noreferrer';

export interface CodePrefs {
    readonly wrap: boolean;
    readonly numbers: boolean;
}

export interface RenderOptions {
    readonly encrypted: boolean;
    readonly prefs: CodePrefs;
    readonly codeViewUrl: string;
}

export interface FallbackResult {
    readonly root: HTMLDivElement;
    readonly shown: number;
    readonly total: number;
    readonly truncated: boolean;
}

const DATA_LABELS = { json: 'JSON', yaml: 'YAML', xml: 'XML', csv: 'CSV', tsv: 'TSV' } as const;
const DELIMITER_KEYS: Readonly<Record<string, MessageKey>> = { ',': 'blockDelimiterComma', ';': 'blockDelimiterSemicolon', '\t': 'blockDelimiterTab', '|': 'blockDelimiterPipe' };
const HEADING_TAGS = ['h3', 'h4', 'h5', 'h6', 'h6', 'h6'] as const;
const OUTLINE_MIN = 3;

function scrollBox(attributes: Attributes): Attributes {
    return { ...attributes, 'aria-label': t('scrollLabel'), 'data-cue': t('scrollCue'), 'data-scroll-box': '', role: 'region', tabindex: '0' };
}

type Attributes = Readonly<Record<string, string>>;

function node<K extends keyof HTMLElementTagNameMap>(doc: Document, tag: K, attributes: Attributes = {}, children: readonly (Node | string)[] = []): HTMLElementTagNameMap[K] {
    const element = doc.createElement(tag);
    for (const [name, value] of Object.entries(attributes)) {
        element.setAttribute(name, value);
    }
    element.append(...children);
    return element;
}

function marked(doc: Document, tag: 'span' | 'em' | 'strong' | 'code' | 'a' | 'td' | 'th', attributes: Attributes, text: string, prose: boolean): HTMLElement {
    const element = node(doc, tag, attributes);
    if (prose) {
        appendProseText(element, text);
    } else {
        appendMarked(element, text);
    }
    return element;
}

function markerSpan(doc: Document, hex: string): HTMLSpanElement {
    return node(doc, 'span', { class: 't-cc' }, [`[U+${hex}]`]);
}

function proseWith(joiners: boolean): (parent: Element, spans: Line<ProseSpan>) => void {
    return (parent, spans) => {
        appendProse(parent, spans, joiners);
    };
}

function appendProse(parent: Element, spans: Line<ProseSpan>, joiners = true): void {
    const doc = parent.ownerDocument;
    for (const span of spans) {
        switch (span[0]) {
            case 't':
                (joiners ? appendProseText : appendMarked)(parent, span[1]);
                break;
            case 'l':
                if (safeHref(span[2])) {
                    parent.append(marked(doc, 'a', { href: span[2], rel: LINK_REL }, span[3], false));
                } else {
                    appendMarked(parent, span[1]);
                }
                break;
            case 'x':
                parent.append(markerSpan(doc, span[1]));
                break;
            case 'i':
                parent.append(marked(doc, 'em', {}, span[1], joiners));
                break;
            case 'b':
                parent.append(marked(doc, 'strong', {}, span[1], joiners));
                break;
            case 'bi':
                parent.append(node(doc, 'strong', {}, [marked(doc, 'em', {}, span[1], joiners)]));
                break;
            case 'c':
                parent.append(marked(doc, 'code', { class: 'b-ic' }, span[1], joiners));
                break;
        }
    }
}

function appendCode(parent: Element, spans: Line<CodeSpan>): void {
    const doc = parent.ownerDocument;
    for (const span of spans) {
        if (span[0] === 'x') {
            parent.append(markerSpan(doc, span[1]));
        } else if (span[0] === 'tx') {
            appendMarked(parent, span[1]);
        } else {
            parent.append(marked(doc, 'span', { class: `t-${span[0]}` }, span[1], false));
        }
    }
}

function appendLog(parent: Element, spans: Line<LogSpan>): void {
    const doc = parent.ownerDocument;
    for (const span of spans) {
        switch (span[0]) {
            case 't':
                appendMarked(parent, span[1]);
                break;
            case 'ts':
                parent.append(marked(doc, 'span', { class: 'lg-ts' }, span[1], false));
                break;
            case 'lv':
                parent.append(marked(doc, 'span', { class: `lg-lv lv-${span[2]}` }, span[1], false));
                break;
            case 'x':
                parent.append(markerSpan(doc, span[1]));
                break;
        }
    }
}

function appendDiff(parent: Element, spans: Line<DiffSpan>): void {
    const doc = parent.ownerDocument;
    for (const span of spans) {
        if (span[0] === 'x') {
            parent.append(markerSpan(doc, span[1]));
        } else {
            appendMarked(parent, span[1]);
        }
    }
}

function lineSpan(doc: Document, n: number, extraClass = ''): HTMLSpanElement {
    return node(doc, 'span', { class: extraClass === '' ? 'ln-t' : `ln-t ${extraClass}`, id: `L${n}` });
}

function lineSpans<S>(parent: Element, from: number, lines: readonly Line<S>[], fill: (target: Element, spans: Line<S>) => void, separator: () => Node | null, classOf: (n: number, index: number) => string = () => ''): void {
    const doc = parent.ownerDocument;
    lines.forEach((spans, index) => {
        if (index > 0) {
            const between = separator();
            if (between !== null) {
                parent.append(between);
            }
        }
        const n = from + index;
        const target = lineSpan(doc, n, classOf(n, index));
        fill(target, spans);
        parent.append(target);
    });
}

function newline(doc: Document): () => Node {
    return () => doc.createTextNode('\n');
}

function copyButton(doc: Document, from: number, to: number): HTMLButtonElement {
    return node(doc, 'button', { type: 'button', class: 'linkish b-copy', 'data-copy-lines': `${from}-${to}`, hidden: '' }, [bracketed(t('copyBlock'))]);
}

function head(doc: Document, block: Block, labelText: string, meta: readonly (Node | string)[]): HTMLElement {
    const labelNode = node(doc, 'span', { class: 'b-label' });
    appendMarked(labelNode, labelText);
    return node(doc, 'figcaption', { class: 'b-head' }, [labelNode, node(doc, 'span', { class: 'b-meta' }, [' \u00b7 ', ...meta]), ' ', copyButton(doc, block.from, block.to)]);
}

function lineCount(block: Block): string {
    return tn('blockLines', block.to - block.from + 1);
}

function joined(parts: readonly (Node | string)[]): (Node | string)[] {
    const out: (Node | string)[] = [];
    parts.forEach((part, index) => {
        if (index > 0) {
            out.push(' \u00b7 ');
        }
        out.push(part);
    });
    return out;
}

export function codeLabel(lang: string, fence: string | null): string {
    if (lang === 'text') {
        return fence !== null && fence !== '' ? fence : t('blockPlainText');
    }
    return languageName(lang) ?? lang;
}

function errorText(error: DataError): string {
    return t('blockErrorAt', { line: formatNumber(error.line), column: formatNumber(error.column), error: t(dataErrorKey(error.code)) });
}

export function dataErrorKey(code: string): MessageKey {
    const name = code.replace(/(?:^|_)([a-z])/g, (_, letter: string) => letter.toUpperCase());
    return `dataError${name}` as MessageKey;
}

function codeFigure(doc: Document, block: CodeBlock): HTMLElement {
    const meta: string[] = [lineCount(block)];
    if (block.source === 'detect') {
        meta.push(` ${t('blockAuto')}`);
    }
    const code = node(doc, 'code');
    lineSpans(code, block.from, block.lines, appendCode, newline(doc));
    return node(doc, 'figure', { class: 'b-code', 'data-lang': block.lang }, [head(doc, block, codeLabel(block.lang, block.fence), [meta.join('')]), node(doc, 'pre', scrollBox({ class: 'b-body', dir: 'ltr' }), [code])]);
}

function delimiterText(delimiter: string): string {
    return t('blockDelimiter', { name: t(DELIMITER_KEYS[delimiter] ?? 'blockDelimiterComma') });
}

function codeViewLink(doc: Document, options: RenderOptions): HTMLAnchorElement {
    const attributes: Record<string, string> = { href: options.codeViewUrl };
    if (options.encrypted) {
        attributes['data-keep-fragment'] = '';
    }
    return node(doc, 'a', attributes, [bracketed(t('viewCode'))]);
}

function dataFigure(doc: Document, block: DataBlock, options: RenderOptions): HTMLElement {
    const attributes = { class: 'b-data', 'data-format': block.format };
    const table = block.table;
    if (table === null) {
        const status: Node | string = block.valid ? t('blockValid') : block.error === null ? '' : node(doc, 'a', { href: `#L${block.error.line}` }, [errorText(block.error)]);
        const meta = status === '' ? [lineCount(block)] : [lineCount(block), ' \u00b7 ', status];
        const code = node(doc, 'code');
        const errorLine = block.valid || block.error === null ? 0 : block.error.line;
        lineSpans(code, block.from, block.lines, appendCode, newline(doc), (n) => (n === errorLine ? 'err' : ''));
        return node(doc, 'figure', attributes, [head(doc, block, DATA_LABELS[block.format], meta), node(doc, 'pre', scrollBox({ class: 'b-body', dir: 'ltr' }), [code])]);
    }
    const grid = node(doc, 'table', { class: 'data-preview sticky' });
    if (table.head !== null) {
        grid.append(node(doc, 'thead', {}, [node(doc, 'tr', {}, table.head.map((text) => marked(doc, 'th', { scope: 'col' }, text, false)))]));
    }
    grid.append(node(doc, 'tbody', {}, table.body.map((row) => node(doc, 'tr', {}, row.map((text) => marked(doc, 'td', {}, text, false))))));
    const meta = joined([tn('blockRows', table.rows), tn('blockColumns', table.columns), delimiterText(table.delimiter)]);
    const figure = node(doc, 'figure', attributes, [head(doc, block, DATA_LABELS[block.format], meta), node(doc, 'div', { class: 'b-table' }, [grid])]);
    if (table.truncated || !block.valid) {
        const parts: (Node | string)[] = [];
        if (table.truncated) {
            parts.push(tn('blockRowsShown', table.rows, { shown: formatNumber(table.body.length) }));
        }
        if (!block.valid && block.error !== null) {
            parts.push(errorText(block.error));
        }
        parts.push(codeViewLink(doc, options));
        figure.append(node(doc, 'p', { class: 'b-more meta' }, joined(parts)));
    }
    return figure;
}

function logFigure(doc: Document, block: LogBlock): HTMLElement {
    const meta: string[] = [lineCount(block)];
    const errors = block.levels.error + block.levels.fatal;
    if (errors > 0) {
        meta.push(tn('blockErrors', errors));
    }
    if (block.levels.warn > 0) {
        meta.push(tn('blockWarnings', block.levels.warn));
    }
    const body = node(doc, 'pre', { class: 'b-body', dir: 'ltr' });
    lineSpans(body, block.from, block.lines, appendLog, newline(doc));
    return node(doc, 'figure', { class: 'b-log' }, [head(doc, block, t('blockLog'), [meta.join(' \u00b7 ')]), body]);
}

function diffFigure(doc: Document, block: DiffBlock): HTMLElement {
    const meta = `${tn('blockFiles', block.files)} \u00b7 +${formatNumber(block.added)} \u2212${formatNumber(block.removed)}`;
    const body = node(doc, 'pre', scrollBox({ class: 'b-body', dir: 'ltr' }));
    lineSpans(body, block.from, block.lines, appendDiff, newline(doc), (_, index) => `d-${block.ops[index] ?? 'ctx'}`);
    return node(doc, 'figure', { class: 'b-diff' }, [head(doc, block, t('blockDiff'), [meta]), body]);
}

function prose(doc: Document, tag: 'p' | 'blockquote' | 'li', attributes: Attributes, from: number, lines: readonly Line<ProseSpan>[], joins: readonly string[] | null): HTMLElement {
    const element = node(doc, tag, attributes);
    let index = 0;
    lineSpans(element, from, lines, proseWith(true), () => {
        index += 1;
        if (joins === null) {
            return node(doc, 'br');
        }
        const join = joins[index - 1] ?? '';
        return join === '' ? null : doc.createTextNode(join);
    });
    return element;
}

function renderBlock(doc: Document, block: Block, options: RenderOptions): HTMLElement {
    switch (block.type) {
        case 'paragraph': {
            const attributes: Record<string, string> = { class: 'b-p', dir: block.dir };
            if (block.lang !== null) {
                attributes['lang'] = block.lang;
            }
            return prose(doc, 'p', attributes, block.from, block.lines, block.reflow ? block.joins : null);
        }
        case 'pre': {
            const body = node(doc, 'pre', { class: 'b-body' });
            lineSpans(body, block.from, block.lines, proseWith(false), newline(doc));
            return node(doc, 'div', scrollBox({ class: 'b-pre', 'data-role': block.role, dir: block.role === 'indent' ? block.dir : 'ltr' }), [body]);
        }
        case 'code':
            return codeFigure(doc, block);
        case 'data':
            return dataFigure(doc, block, options);
        case 'log':
            return logFigure(doc, block);
        case 'diff':
            return diffFigure(doc, block);
        case 'heading': {
            const element = node(doc, HEADING_TAGS[block.level - 1] ?? 'h6', { class: 'b-h', 'data-level': String(block.level), dir: block.dir, id: `L${block.from}` });
            appendProse(element, block.spans);
            return element;
        }
        case 'list': {
            const attributes: Record<string, string> = { class: 'b-list' };
            if (block.ordered && block.start !== null) {
                attributes['start'] = String(block.start);
            }
            const items = block.items.map((item) => {
                const li = prose(doc, 'li', { class: `b-li d${item.depth}`, dir: item.dir }, item.from, item.lines, null);
                if (item.task !== null) {
                    li.prepend(node(doc, 'span', { class: 'task' }, [item.task ? '[x] ' : '[ ] ']));
                }
                return li;
            });
            return node(doc, block.ordered ? 'ol' : 'ul', attributes, items);
        }
        case 'quote':
            return prose(doc, 'blockquote', { class: 'b-quote', 'data-depth': String(block.depth), dir: block.dir }, block.from, block.lines, null);
        case 'rule':
            return node(doc, 'hr', { class: 'b-rule', id: `L${block.from}` });
    }
}

function codeRow(doc: Document, n: number): [HTMLTableRowElement, HTMLTableCellElement] {
    const cell = node(doc, 'td', { class: 'lc' });
    const row = node(doc, 'tr', { id: `L${n}` }, [node(doc, 'td', { class: 'ln' }, [node(doc, 'a', { href: `#L${n}` }, [String(n)])]), cell]);
    return [row, cell];
}

function codeView(doc: Document, root: HTMLDivElement, block: CodeBlock | null, options: RenderOptions): void {
    if (block !== null && block.outline.length >= OUTLINE_MIN) {
        const outline = node(doc, 'p', { class: 'outline' }, [node(doc, 'span', { class: 'meta' }, [t('codeOutline')]), ' ']);
        block.outline.forEach((entry, index) => {
            if (index > 0) {
                outline.append(' \u00b7 ');
            }
            outline.append(marked(doc, 'a', { href: `#L${entry.line}` }, entry.name, false));
        });
        root.append(outline);
    }
    const body = node(doc, 'tbody');
    block?.lines.forEach((spans, index) => {
        const [row, cell] = codeRow(doc, block.from + index);
        appendCode(cell, spans);
        body.append(row);
    });
    root.append(node(doc, 'div', scrollBox({ class: 'code-box', dir: 'ltr' }), [node(doc, 'table', { class: 'paste-code', id: options.encrypted ? 'e2e-code' : 'paste-code' }, [body])]));
}

export function containerId(encrypted: boolean): string {
    return encrypted ? 'e2e-doc' : 'doc';
}

export function renderDocument(doc: Document, model: IntelDocument, options: RenderOptions): HTMLDivElement {
    const attributes: Record<string, string> = { class: 'doc', id: containerId(options.encrypted), 'data-view': model.view, 'data-kind': model.kind, 'data-user-content': '', dir: model.dir };
    if (model.view === 'code') {
        attributes['class'] = 'doc doc-code';
        attributes['data-wrap'] = options.prefs.wrap ? '1' : '0';
        attributes['data-numbers'] = options.prefs.numbers ? '1' : '0';
    }
    const root = node(doc, 'div', attributes);
    if (model.view === 'code') {
        const [first] = model.blocks;
        codeView(doc, root, first !== undefined && first.type === 'code' ? first : null, options);
        return root;
    }
    for (const block of model.blocks) {
        root.append(renderBlock(doc, block, options));
    }
    return root;
}

function boundedLines(text: string): { lines: string[]; total: number; truncated: boolean } {
    const all = splitLines(text);
    const lines: string[] = [];
    let chars = 0;
    for (const line of all) {
        if (lines.length >= MAX_RENDERED_LINES || chars + line.length > MAX_RENDERED_CHARS) {
            break;
        }
        chars += line.length;
        lines.push(line);
    }
    return { lines, total: all.length, truncated: lines.length < all.length };
}

export function renderFallback(doc: Document, text: string, view: View, options: RenderOptions): FallbackResult {
    const source = text.startsWith('\ufeff') ? text.slice(1) : text;
    if (view === 'code') {
        const root = node(doc, 'div', { class: 'doc doc-code', id: containerId(options.encrypted), 'data-view': view, 'data-user-content': '', 'data-wrap': options.prefs.wrap ? '1' : '0', 'data-numbers': options.prefs.numbers ? '1' : '0' });
        const table = node(doc, 'table', { class: 'paste-code', id: options.encrypted ? 'e2e-code' : 'paste-code' });
        const rendered = fillCodeTable(table, splitLines(source));
        root.append(node(doc, 'div', scrollBox({ class: 'code-box', dir: 'ltr' }), [table]));
        return { root, ...rendered };
    }
    const root = node(doc, 'div', { class: 'doc', id: containerId(options.encrypted), 'data-view': view, 'data-user-content': '' });
    const { lines, total, truncated } = boundedLines(source);
    let paragraph: HTMLParagraphElement | null = null;
    lines.forEach((line, index) => {
        if (/^[ \t]*$/.test(line)) {
            paragraph = null;
            return;
        }
        if (paragraph === null) {
            paragraph = node(doc, 'p', { class: 'b-p', dir: 'auto' });
            root.append(paragraph);
        } else {
            paragraph.append(node(doc, 'br'));
        }
        const span = lineSpan(doc, index + 1);
        appendMarked(span, line);
        paragraph.append(span);
    });
    return { root, shown: lines.length, total, truncated };
}

function count(doc: Document, text: string, line: number | null): Node {
    return line === null ? doc.createTextNode(text) : node(doc, 'a', { href: `#L${line}` }, [text]);
}

export function observationsLine(doc: Document, observations: Observations): HTMLParagraphElement | null {
    const items: (Node | string)[] = [];
    if (observations.bom) {
        items.push(t('obsBom'));
    }
    if (observations.line_endings === 'crlf') {
        items.push(t('obsCrlf'));
    } else if (observations.line_endings === 'mixed') {
        items.push(t('obsMixed'));
    }
    if (observations.bidi > 0) {
        items.push(node(doc, 'span', { class: 'obs-bidi' }, [count(doc, tn('obsBidi', observations.bidi), observations.bidi_line), `: ${t('obsBidiWarning')}`]));
    }
    if (observations.invisible > 0) {
        items.push(count(doc, tn('obsInvisible', observations.invisible), observations.invisible_line));
    }
    if (observations.controls > 0) {
        items.push(count(doc, tn('obsControls', observations.controls), observations.controls_line));
    }
    if (items.length === 0) {
        return null;
    }
    return node(doc, 'p', { class: 'meta obs' }, joined(items.map((item) => node(doc, 'bdi', {}, [item]))));
}
