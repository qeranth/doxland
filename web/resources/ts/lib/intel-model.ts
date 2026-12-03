import { hasMarker, isMarker, markerOfHex, proseKept } from './intel-markers';

export const SCHEMA = 1;

export const LIMITS = {
    shownLines: 10_000,
    shownBytes: 1_048_576,
    blocks: 2_000,
    spans: 100_000,
    lineSpans: 256,
    links: 5_000,
    lineLinks: 64,
    urlBytes: 2_048,
    outline: 200,
    previewRows: 50,
    previewColumns: 20,
    previewCellChars: 200,
    listItems: 1_000,
    documentJson: 4_194_304,
    contentChars: 2_097_152,
    fenceChars: 32,
    outlineNameChars: 64,
    linkTextChars: 8_192,
    titleChars: 1_024,
} as const;

const U32_MAX = 4_294_967_295;

export const VIEWS = ['auto', 'text', 'code'] as const;
export const KINDS = ['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art'] as const;
export const DIRS = ['ltr', 'rtl'] as const;
export const LANGS = ['ar', 'bn', 'cs', 'de', 'en', 'es', 'fa', 'fil', 'fr', 'hi', 'id', 'it', 'ja', 'ko', 'ms', 'nl', 'pl', 'pt-BR', 'ro', 'ru', 'sw', 'th', 'tr', 'uk', 'ur', 'vi', 'zh-CN'] as const;
export const SCRIPTS = ['Latn', 'Cyrl', 'Grek', 'Armn', 'Hebr', 'Arab', 'Deva', 'Beng', 'Guru', 'Gujr', 'Taml', 'Telu', 'Knda', 'Mlym', 'Sinh', 'Thai', 'Laoo', 'Khmr', 'Mymr', 'Geor', 'Ethi', 'Hang', 'Hani', 'Jpan', 'Zyyy', 'Zzzz'] as const;
export const DEGRADED = ['size', 'budget', 'time', 'spans', 'plain'] as const;
export const LINE_ENDINGS = ['lf', 'crlf', 'mixed', 'none'] as const;
export const CODE_CLASSES = ['tx', 'co', 're', 'st', 'es', 'nu', 'cn', 'op', 'kw', 'fn', 'ty', 'tg', 'at', 'va', 'pp', 'hd', 'em', 'ad', 'de', 'ch', 'pu', 'er'] as const;
export const LEVELS = ['trace', 'debug', 'info', 'notice', 'warn', 'error', 'fatal'] as const;
export const PRE_ROLES = ['art', 'table', 'indent'] as const;
export const CODE_SOURCES = ['fence', 'indent', 'detect', 'whole'] as const;
export const OUTLINE_KINDS = ['function', 'class', 'type', 'module', 'table'] as const;
export const DATA_FORMATS = ['json', 'yaml', 'xml', 'csv', 'tsv'] as const;
export const DIFF_OPS = ['meta', 'hunk', 'ctx', 'add', 'del', 'note'] as const;
export const DELIMITERS = [',', ';', '\t', '|'] as const;
export const DETECTION_SOURCES = ['shebang', 'modeline', 'filename', 'structure', 'model', 'fallback'] as const;
export const DATA_ERRORS: Readonly<Record<DataFormat, readonly string[]>> = {
    json: ['unexpected_character', 'unexpected_end', 'invalid_escape', 'invalid_number', 'control_character', 'depth', 'trailing_content'],
    xml: ['unexpected_character', 'unclosed_tag', 'mismatched_tag', 'bad_attribute', 'duplicate_attribute', 'bad_reference', 'unexpected_end', 'depth', 'trailing_content'],
    yaml: ['tab_indent', 'bad_indent', 'unclosed_quote', 'unclosed_flow', 'duplicate_key', 'bad_mapping', 'depth'],
    csv: ['unclosed_quote', 'bad_quote', 'field_count'],
    tsv: ['unclosed_quote', 'bad_quote', 'field_count'],
};

export const LANGUAGES: readonly (readonly [string, string])[] = [
    ['text', 'Plain text'],
    ['bash', 'Bash'],
    ['batch', 'Batch'],
    ['c', 'C'],
    ['clojure', 'Clojure'],
    ['cpp', 'C++'],
    ['csharp', 'C#'],
    ['css', 'CSS'],
    ['d', 'D'],
    ['diff', 'Diff'],
    ['erlang', 'Erlang'],
    ['go', 'Go'],
    ['groovy', 'Groovy'],
    ['haskell', 'Haskell'],
    ['html', 'HTML'],
    ['java', 'Java'],
    ['javascript', 'JavaScript'],
    ['json', 'JSON'],
    ['latex', 'LaTeX'],
    ['lisp', 'Lisp'],
    ['lua', 'Lua'],
    ['makefile', 'Makefile'],
    ['markdown', 'Markdown'],
    ['matlab', 'MATLAB'],
    ['objc', 'Objective-C'],
    ['ocaml', 'OCaml'],
    ['pascal', 'Pascal'],
    ['perl', 'Perl'],
    ['php', 'PHP'],
    ['python', 'Python'],
    ['r', 'R'],
    ['regex', 'Regular expression'],
    ['ruby', 'Ruby'],
    ['rust', 'Rust'],
    ['scala', 'Scala'],
    ['sql', 'SQL'],
    ['tcl', 'Tcl'],
    ['xml', 'XML'],
    ['yaml', 'YAML'],
];

const LANGUAGE_NAMES = new Map(LANGUAGES);

export type View = (typeof VIEWS)[number];
export type Kind = (typeof KINDS)[number];
export type Dir = (typeof DIRS)[number];
export type Level = (typeof LEVELS)[number];
export type CodeClass = (typeof CODE_CLASSES)[number];
export type DataFormat = (typeof DATA_FORMATS)[number];
export type DiffOp = (typeof DIFF_OPS)[number];
export type Delimiter = (typeof DELIMITERS)[number];
export type DetectionSource = (typeof DETECTION_SOURCES)[number];
export type Emphasis = 'i' | 'b' | 'bi' | 'c';

export type ProseSpan = readonly ['t', string] | readonly ['l', string, string, string] | readonly ['x', string] | readonly [Emphasis, string];
export type CodeSpan = readonly [CodeClass, string] | readonly ['x', string];
export type LogSpan = readonly ['t', string] | readonly ['ts', string] | readonly ['lv', string, Level] | readonly ['x', string];
export type DiffSpan = readonly ['t', string] | readonly ['x', string];
export type Line<S> = readonly S[];

export interface ParagraphBlock {
    readonly type: 'paragraph';
    readonly from: number;
    readonly to: number;
    readonly dir: Dir;
    readonly lang: string | null;
    readonly reflow: boolean;
    readonly joins: readonly (' ' | '')[];
    readonly lines: readonly Line<ProseSpan>[];
}

export interface PreBlock {
    readonly type: 'pre';
    readonly from: number;
    readonly to: number;
    readonly role: (typeof PRE_ROLES)[number];
    readonly dir: Dir;
    readonly lines: readonly Line<ProseSpan>[];
}

export interface OutlineEntry {
    readonly kind: (typeof OUTLINE_KINDS)[number];
    readonly name: string;
    readonly line: number;
}

export interface CodeBlock {
    readonly type: 'code';
    readonly from: number;
    readonly to: number;
    readonly lang: string;
    readonly confidence: number;
    readonly source: (typeof CODE_SOURCES)[number];
    readonly fence: string | null;
    readonly highlighted: boolean;
    readonly outline: readonly OutlineEntry[];
    readonly lines: readonly Line<CodeSpan>[];
}

export interface DataError {
    readonly line: number;
    readonly column: number;
    readonly code: string;
}

export interface DataTable {
    readonly delimiter: Delimiter;
    readonly header: boolean;
    readonly columns: number;
    readonly rows: number;
    readonly head: readonly string[] | null;
    readonly body: readonly (readonly string[])[];
    readonly truncated: boolean;
}

export interface DataBlock {
    readonly type: 'data';
    readonly from: number;
    readonly to: number;
    readonly format: DataFormat;
    readonly valid: boolean;
    readonly error: DataError | null;
    readonly highlighted: boolean;
    readonly lines: readonly Line<CodeSpan>[];
    readonly table: DataTable | null;
}

export interface LogBlock {
    readonly type: 'log';
    readonly from: number;
    readonly to: number;
    readonly levels: Readonly<Record<Level, number>>;
    readonly lines: readonly Line<LogSpan>[];
}

export interface DiffBlock {
    readonly type: 'diff';
    readonly from: number;
    readonly to: number;
    readonly files: number;
    readonly hunks: number;
    readonly added: number;
    readonly removed: number;
    readonly valid: boolean;
    readonly ops: readonly DiffOp[];
    readonly lines: readonly Line<DiffSpan>[];
}

export interface HeadingBlock {
    readonly type: 'heading';
    readonly from: number;
    readonly to: number;
    readonly level: number;
    readonly dir: Dir;
    readonly lang: string | null;
    readonly spans: Line<ProseSpan>;
}

export interface ListItem {
    readonly from: number;
    readonly to: number;
    readonly depth: number;
    readonly task: boolean | null;
    readonly dir: Dir;
    readonly lines: readonly Line<ProseSpan>[];
}

export interface ListBlock {
    readonly type: 'list';
    readonly from: number;
    readonly to: number;
    readonly ordered: boolean;
    readonly start: number | null;
    readonly items: readonly ListItem[];
}

export interface QuoteBlock {
    readonly type: 'quote';
    readonly from: number;
    readonly to: number;
    readonly depth: number;
    readonly dir: Dir;
    readonly lang: string | null;
    readonly lines: readonly Line<ProseSpan>[];
}

export interface RuleBlock {
    readonly type: 'rule';
    readonly from: number;
    readonly to: number;
}

export type Block = ParagraphBlock | PreBlock | CodeBlock | DataBlock | LogBlock | DiffBlock | HeadingBlock | ListBlock | QuoteBlock | RuleBlock;

export interface Stats {
    readonly bytes: number;
    readonly chars: number;
    readonly words: number;
    readonly lines: number;
    readonly cjk_chars: number;
    readonly reading_seconds: number;
}

export interface Observations {
    readonly bom: boolean;
    readonly line_endings: (typeof LINE_ENDINGS)[number];
    readonly final_newline: boolean;
    readonly tabs: number;
    readonly trailing_spaces: number;
    readonly invisible: number;
    readonly invisible_line: number | null;
    readonly bidi: number;
    readonly bidi_line: number | null;
    readonly controls: number;
    readonly controls_line: number | null;
}

export interface IntelDocument {
    readonly v: number;
    readonly engine: number;
    readonly view: View;
    readonly kind: Kind;
    readonly confidence: number;
    readonly lang: string;
    readonly lang_confidence: number;
    readonly script: string;
    readonly dir: Dir;
    readonly code_lang: string;
    readonly stats: Stats;
    readonly observations: Observations;
    readonly blocks: readonly Block[];
    readonly shown: { readonly lines: number; readonly bytes: number };
    readonly truncated: boolean;
    readonly degraded: (typeof DEGRADED)[number] | null;
}

export interface Detection {
    readonly syntax: string;
    readonly confidence: number;
    readonly source: DetectionSource;
}

export class ModelError extends Error {
    constructor(readonly field: string) {
        super(field);
        this.name = 'ModelError';
    }
}

type Json = Readonly<Record<string, unknown>>;
type Family = 'prose' | 'code' | 'log' | 'diff';

const HREF = /^https?:\/\/[A-Za-z0-9.-]+(?::[0-9]{1,5})?(?:[/?#][\x21-\x7E]*)?$/;
const HREF_FORBIDDEN = /["'<>\\`]/;
const LOCAL_SUFFIX = /(?:^|\.)(?:localhost|local|localdomain|internal|lan|home\.arpa)$/;
const LABEL = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/;
const TOP_LABEL = /^(?:[a-z]{2,63}|xn--[a-z0-9-]{1,59})$/;
const LONE_SURROGATE = /\p{Cs}/u;
const EMPHASIS = new Set<string>(['i', 'b', 'bi', 'c']);

function member<T extends string>(list: readonly T[], value: unknown): value is T {
    return typeof value === 'string' && (list as readonly string[]).includes(value);
}

export function isLanguage(value: unknown): value is string {
    return typeof value === 'string' && LANGUAGE_NAMES.has(value);
}

export function languageName(id: string): string | null {
    return LANGUAGE_NAMES.get(id) ?? null;
}

export function codePointLength(text: string): number {
    let count = 0;
    for (const _ of text) {
        count += 1;
    }
    return count;
}

function utf8Bytes(text: string): number {
    let bytes = 0;
    for (const char of text) {
        const code = char.codePointAt(0) ?? 0;
        bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
    }
    return bytes;
}

export function safeHref(href: string): boolean {
    if (href.length > LIMITS.urlBytes || !HREF.test(href) || HREF_FORBIDDEN.test(href) || utf8Bytes(href) > LIMITS.urlBytes) {
        return false;
    }
    const authority = href.slice(href.indexOf('//') + 2).split(/[/?#]/, 1)[0] ?? '';
    const colon = authority.indexOf(':');
    const host = (colon === -1 ? authority : authority.slice(0, colon)).toLowerCase();
    if (colon !== -1) {
        const port = authority.slice(colon + 1);
        if (!/^[1-9][0-9]{0,4}$/.test(port) || Number(port) > 65_535) {
            return false;
        }
    }
    const labels = host.split('.');
    const top = labels[labels.length - 1] ?? '';
    return host.length <= 253 && labels.length >= 2 && !LOCAL_SUFFIX.test(host) && labels.every((label) => LABEL.test(label)) && TOP_LABEL.test(top);
}

function record(value: unknown, field: string): Json {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        throw new ModelError(field);
    }
    return value as Json;
}

function exact(value: unknown, keys: readonly string[], field: string): Json {
    const object = record(value, field);
    const own = Object.keys(object);
    if (own.length !== keys.length || !keys.every((key) => Object.hasOwn(object, key))) {
        throw new ModelError(field);
    }
    return object;
}

function list(value: unknown, max: number, field: string): readonly unknown[] {
    if (!Array.isArray(value) || value.length > max) {
        throw new ModelError(field);
    }
    return value;
}

function int(value: unknown, min: number, max: number, field: string): number {
    if (typeof value !== 'number' || !Number.isSafeInteger(value) || value < min || value > max) {
        throw new ModelError(field);
    }
    return value;
}

function bool(value: unknown, field: string): boolean {
    if (typeof value !== 'boolean') {
        throw new ModelError(field);
    }
    return value;
}

function oneOf<T extends string>(list: readonly T[], value: unknown, field: string): T {
    if (!member(list, value)) {
        throw new ModelError(field);
    }
    return value;
}

function plainString(value: unknown, field: string): string {
    if (typeof value !== 'string' || LONE_SURROGATE.test(value)) {
        throw new ModelError(field);
    }
    return value;
}

function label(value: unknown, minChars: number, maxChars: number, field: string): string {
    const text = plainString(value, field);
    const length = codePointLength(text);
    if (length < minChars || length > maxChars || text.includes('\n') || hasMarker(text)) {
        throw new ModelError(field);
    }
    return text;
}

function spanText(value: unknown, family: Family, field: string): string {
    const text = plainString(value, field);
    if (text === '' || text.includes('\n') || (family !== 'prose' && hasMarker(text))) {
        throw new ModelError(field);
    }
    return text;
}

function nullableLine(value: unknown, count: number, field: string): number | null {
    if (count === 0) {
        if (value !== null) {
            throw new ModelError(field);
        }
        return null;
    }
    return int(value, 1, U32_MAX, field);
}

class Checker {
    spans = 0;
    links = 0;

    constructor(
        readonly kind: Kind,
        readonly view: View,
        readonly shownLines: number,
    ) {}

    span(value: unknown, family: Family, field: string): readonly string[] {
        const span = list(value, 4, field);
        const form = span[0];
        if (form === 'x') {
            if (span.length !== 2 || typeof span[1] !== 'string' || markerOfHex(span[1]) === null) {
                throw new ModelError(`${field}.x`);
            }
            return ['x', span[1]];
        }
        if (family === 'prose') {
            if (form === 't' || (typeof form === 'string' && EMPHASIS.has(form) && this.kind === 'markdown')) {
                if (span.length !== 2) {
                    throw new ModelError(field);
                }
                return [form, spanText(span[1], family, `${field}.text`)];
            }
            if (form === 'l') {
                if (span.length !== 4) {
                    throw new ModelError(field);
                }
                const source = label(span[1], 1, LIMITS.linkTextChars, `${field}.source`);
                const href = plainString(span[2], `${field}.href`);
                if (href === '' || href.length > LIMITS.linkTextChars) {
                    throw new ModelError(`${field}.href`);
                }
                const display = label(span[3], 1, LIMITS.linkTextChars, `${field}.display`);
                return ['l', source, href, display];
            }
            throw new ModelError(`${field}.form`);
        }
        if (family === 'code') {
            if (!member(CODE_CLASSES, form) || span.length !== 2) {
                throw new ModelError(`${field}.form`);
            }
            return [form, spanText(span[1], family, `${field}.text`)];
        }
        if (family === 'log') {
            if ((form === 't' || form === 'ts') && span.length === 2) {
                return [form, spanText(span[1], family, `${field}.text`)];
            }
            if (form === 'lv' && span.length === 3) {
                return ['lv', spanText(span[1], family, `${field}.text`), oneOf(LEVELS, span[2], `${field}.level`)];
            }
            throw new ModelError(`${field}.form`);
        }
        if (form !== 't' || span.length !== 2) {
            throw new ModelError(`${field}.form`);
        }
        return ['t', spanText(span[1], family, `${field}.text`)];
    }

    line(value: unknown, family: Family, field: string, joiners = true): readonly (readonly string[])[] {
        const spans = list(value, LIMITS.lineSpans, field);
        this.spans += spans.length;
        if (this.spans > LIMITS.spans) {
            throw new ModelError(field);
        }
        const chars: string[] = [];
        const own: boolean[] = [];
        let links = 0;
        const out = spans.map((item, index) => {
            const span = this.span(item, family, `${field}.${index}`);
            const [form = '', text = ''] = span;
            if (form === 'l') {
                links += 1;
            }
            for (const char of form === 'x' ? (markerOfHex(text) ?? '') : text) {
                chars.push(char);
                own.push(form !== 'x' && form !== 'l');
            }
            return span;
        });
        if (family === 'prose') {
            const kept = joiners ? proseKept(chars) : chars.map(() => false);
            if (chars.some((char, index) => own[index] === true && kept[index] !== true && isMarker(char))) {
                throw new ModelError(field);
            }
        }
        this.links += links;
        if (links > LIMITS.lineLinks || this.links > LIMITS.links) {
            throw new ModelError(field);
        }
        return out;
    }

    lines(value: unknown, from: number, to: number, family: Family, field: string, joiners = true): readonly (readonly (readonly string[])[])[] {
        const lines = list(value, LIMITS.shownLines, field);
        if (lines.length !== to - from + 1) {
            throw new ModelError(field);
        }
        return lines.map((line, index) => this.line(line, family, `${field}.${index}`, joiners));
    }

    range(object: Json, field: string, floor: number): { from: number; to: number } {
        const from = int(object['from'], Math.max(1, floor), this.shownLines, `${field}.from`);
        const to = int(object['to'], from, this.shownLines, `${field}.to`);
        return { from, to };
    }
}

const BLOCK_KEYS: Readonly<Record<Block['type'], readonly string[]>> = {
    paragraph: ['type', 'from', 'to', 'dir', 'lang', 'reflow', 'joins', 'lines'],
    pre: ['type', 'from', 'to', 'role', 'dir', 'lines'],
    code: ['type', 'from', 'to', 'lang', 'confidence', 'source', 'fence', 'highlighted', 'outline', 'lines'],
    data: ['type', 'from', 'to', 'format', 'valid', 'error', 'highlighted', 'lines', 'table'],
    log: ['type', 'from', 'to', 'levels', 'lines'],
    diff: ['type', 'from', 'to', 'files', 'hunks', 'added', 'removed', 'valid', 'ops', 'lines'],
    heading: ['type', 'from', 'to', 'level', 'dir', 'lang', 'spans'],
    list: ['type', 'from', 'to', 'ordered', 'start', 'items'],
    quote: ['type', 'from', 'to', 'depth', 'dir', 'lang', 'lines'],
    rule: ['type', 'from', 'to'],
};
const BLOCK_TYPES = Object.keys(BLOCK_KEYS) as Block['type'][];
const TEXT_VIEW_TYPES = new Set<string>(['paragraph', 'pre']);
const MARKDOWN_TYPES = new Set<string>(['heading', 'list', 'quote', 'rule']);
const TOP_KEYS = ['v', 'engine', 'view', 'kind', 'confidence', 'lang', 'lang_confidence', 'script', 'dir', 'code_lang', 'stats', 'observations', 'blocks', 'shown', 'truncated', 'degraded'];
const STATS_KEYS = ['bytes', 'chars', 'words', 'lines', 'cjk_chars', 'reading_seconds'];
const OBSERVATION_KEYS = ['bom', 'line_endings', 'final_newline', 'tabs', 'trailing_spaces', 'invisible', 'invisible_line', 'bidi', 'bidi_line', 'controls', 'controls_line'];

function nullableLang(value: unknown, field: string): string | null {
    return value === null ? null : oneOf(LANGS, value, field);
}

function cell(value: unknown, field: string): string {
    const text = plainString(value, field);
    if (codePointLength(text) > LIMITS.previewCellChars + 1 || /[\r\n]/.test(text)) {
        throw new ModelError(field);
    }
    return text;
}

function cells(value: unknown, field: string): readonly string[] {
    return list(value, LIMITS.previewColumns, field).map((item, index) => cell(item, `${field}.${index}`));
}

function table(value: unknown, format: DataFormat, field: string): DataTable {
    const object = exact(value, ['delimiter', 'header', 'columns', 'rows', 'head', 'body', 'truncated'], field);
    const delimiter = oneOf(DELIMITERS, object['delimiter'], `${field}.delimiter`);
    if ((format === 'tsv') !== (delimiter === '\t')) {
        throw new ModelError(`${field}.delimiter`);
    }
    const header = bool(object['header'], `${field}.header`);
    if ((object['head'] === null) === header) {
        throw new ModelError(`${field}.head`);
    }
    return {
        delimiter,
        header,
        columns: int(object['columns'], 0, 1_000, `${field}.columns`),
        rows: int(object['rows'], 0, U32_MAX, `${field}.rows`),
        head: object['head'] === null ? null : cells(object['head'], `${field}.head`),
        body: list(object['body'], LIMITS.previewRows, `${field}.body`).map((row, index) => cells(row, `${field}.body.${index}`)),
        truncated: bool(object['truncated'], `${field}.truncated`),
    };
}

function dataError(value: unknown, format: DataFormat, field: string): DataError | null {
    if (value === null) {
        return null;
    }
    const object = exact(value, ['line', 'column', 'code'], field);
    const code = object['code'];
    if (typeof code !== 'string' || !DATA_ERRORS[format].includes(code)) {
        throw new ModelError(`${field}.code`);
    }
    return { line: int(object['line'], 1, U32_MAX, `${field}.line`), column: int(object['column'], 1, U32_MAX, `${field}.column`), code };
}

function outline(value: unknown, from: number, to: number, field: string): readonly OutlineEntry[] {
    let last = from;
    return list(value, LIMITS.outline, field).map((item, index) => {
        const entry = exact(item, ['kind', 'name', 'line'], `${field}.${index}`);
        const line = int(entry['line'], last, to, `${field}.${index}.line`);
        last = line;
        return { kind: oneOf(OUTLINE_KINDS, entry['kind'], `${field}.${index}.kind`), name: label(entry['name'], 1, LIMITS.outlineNameChars, `${field}.${index}.name`), line };
    });
}

function block(checker: Checker, value: unknown, floor: number, field: string): Block {
    const type = oneOf(BLOCK_TYPES, record(value, field)['type'], `${field}.type`);
    const object = exact(value, BLOCK_KEYS[type], field);
    const { from, to } = checker.range(object, field, floor);
    if (checker.view === 'text' && !TEXT_VIEW_TYPES.has(type)) {
        throw new ModelError(`${field}.type`);
    }
    if (checker.view === 'code' && type !== 'code') {
        throw new ModelError(`${field}.type`);
    }
    if (MARKDOWN_TYPES.has(type) && checker.kind !== 'markdown') {
        throw new ModelError(`${field}.type`);
    }
    switch (type) {
        case 'paragraph': {
            const reflow = bool(object['reflow'], `${field}.reflow`);
            const lines = checker.lines(object['lines'], from, to, 'prose', `${field}.lines`) as readonly Line<ProseSpan>[];
            const joins = list(object['joins'], LIMITS.shownLines, `${field}.joins`).map((join) => {
                if (join !== ' ' && join !== '') {
                    throw new ModelError(`${field}.joins`);
                }
                return join;
            });
            if (joins.length !== (reflow ? lines.length - 1 : 0)) {
                throw new ModelError(`${field}.joins`);
            }
            return { type, from, to, dir: oneOf(DIRS, object['dir'], `${field}.dir`), lang: nullableLang(object['lang'], `${field}.lang`), reflow, joins, lines };
        }
        case 'pre':
            return { type, from, to, role: oneOf(PRE_ROLES, object['role'], `${field}.role`), dir: oneOf(DIRS, object['dir'], `${field}.dir`), lines: checker.lines(object['lines'], from, to, 'prose', `${field}.lines`, false) as readonly Line<ProseSpan>[] };
        case 'code': {
            const source = oneOf(CODE_SOURCES, object['source'], `${field}.source`);
            const fence = object['fence'] === null ? null : label(object['fence'], 0, LIMITS.fenceChars, `${field}.fence`);
            if (checker.view === 'code' && (source !== 'whole' || fence !== null)) {
                throw new ModelError(`${field}.source`);
            }
            if (!isLanguage(object['lang'])) {
                throw new ModelError(`${field}.lang`);
            }
            return {
                type,
                from,
                to,
                lang: object['lang'],
                confidence: int(object['confidence'], 0, 100, `${field}.confidence`),
                source,
                fence,
                highlighted: bool(object['highlighted'], `${field}.highlighted`),
                outline: outline(object['outline'], from, to, `${field}.outline`),
                lines: checker.lines(object['lines'], from, to, 'code', `${field}.lines`) as readonly Line<CodeSpan>[],
            };
        }
        case 'data': {
            const format = oneOf(DATA_FORMATS, object['format'], `${field}.format`);
            const valid = bool(object['valid'], `${field}.valid`);
            const error = dataError(object['error'], format, `${field}.error`);
            if (valid && error !== null) {
                throw new ModelError(`${field}.error`);
            }
            const highlighted = bool(object['highlighted'], `${field}.highlighted`);
            const delimited = format === 'csv' || format === 'tsv';
            if (delimited) {
                if (highlighted || list(object['lines'], 0, `${field}.lines`).length !== 0 || object['table'] === null) {
                    throw new ModelError(`${field}.lines`);
                }
                return { type, from, to, format, valid, error, highlighted, lines: [], table: table(object['table'], format, `${field}.table`) };
            }
            if (object['table'] !== null) {
                throw new ModelError(`${field}.table`);
            }
            return { type, from, to, format, valid, error, highlighted, lines: checker.lines(object['lines'], from, to, 'code', `${field}.lines`) as readonly Line<CodeSpan>[], table: null };
        }
        case 'log': {
            const levels = exact(object['levels'], LEVELS, `${field}.levels`);
            const counts = Object.fromEntries(LEVELS.map((level) => [level, int(levels[level], 0, U32_MAX, `${field}.levels.${level}`)])) as Record<Level, number>;
            return { type, from, to, levels: counts, lines: checker.lines(object['lines'], from, to, 'log', `${field}.lines`) as readonly Line<LogSpan>[] };
        }
        case 'diff': {
            const ops = list(object['ops'], LIMITS.shownLines, `${field}.ops`).map((op) => oneOf(DIFF_OPS, op, `${field}.ops`));
            if (ops.length !== to - from + 1) {
                throw new ModelError(`${field}.ops`);
            }
            return {
                type,
                from,
                to,
                files: int(object['files'], 0, U32_MAX, `${field}.files`),
                hunks: int(object['hunks'], 0, U32_MAX, `${field}.hunks`),
                added: int(object['added'], 0, U32_MAX, `${field}.added`),
                removed: int(object['removed'], 0, U32_MAX, `${field}.removed`),
                valid: bool(object['valid'], `${field}.valid`),
                ops,
                lines: checker.lines(object['lines'], from, to, 'diff', `${field}.lines`) as readonly Line<DiffSpan>[],
            };
        }
        case 'heading':
            if (to - from > 1) {
                throw new ModelError(`${field}.to`);
            }
            return { type, from, to, level: int(object['level'], 1, 6, `${field}.level`), dir: oneOf(DIRS, object['dir'], `${field}.dir`), lang: nullableLang(object['lang'], `${field}.lang`), spans: checker.line(object['spans'], 'prose', `${field}.spans`) as Line<ProseSpan> };
        case 'list': {
            let floorLine = from;
            const items = list(object['items'], LIMITS.listItems, `${field}.items`).map((item, index) => {
                const name = `${field}.items.${index}`;
                const entry = exact(item, ['from', 'to', 'depth', 'task', 'dir', 'lines'], name);
                const range = checker.range(entry, name, floorLine);
                if (range.to > to) {
                    throw new ModelError(`${name}.to`);
                }
                floorLine = range.to + 1;
                const task = entry['task'];
                if (task !== null && typeof task !== 'boolean') {
                    throw new ModelError(`${name}.task`);
                }
                return { from: range.from, to: range.to, depth: int(entry['depth'], 0, 3, `${name}.depth`), task, dir: oneOf(DIRS, entry['dir'], `${name}.dir`), lines: checker.lines(entry['lines'], range.from, range.to, 'prose', `${name}.lines`) as readonly Line<ProseSpan>[] };
            });
            if (items.length === 0) {
                throw new ModelError(`${field}.items`);
            }
            const ordered = bool(object['ordered'], `${field}.ordered`);
            const start = object['start'] === null ? null : int(object['start'], 0, 999_999_999, `${field}.start`);
            return { type, from, to, ordered, start, items };
        }
        case 'quote':
            return { type, from, to, depth: int(object['depth'], 1, 3, `${field}.depth`), dir: oneOf(DIRS, object['dir'], `${field}.dir`), lang: nullableLang(object['lang'], `${field}.lang`), lines: checker.lines(object['lines'], from, to, 'prose', `${field}.lines`) as readonly Line<ProseSpan>[] };
        case 'rule':
            if (from !== to) {
                throw new ModelError(`${field}.to`);
            }
            return { type, from, to };
    }
}

export function decodeDocument(json: string, expected: View | null): IntelDocument {
    if (json.length > LIMITS.documentJson) {
        throw new ModelError('json');
    }
    let parsed: unknown;
    try {
        parsed = JSON.parse(json);
    } catch {
        throw new ModelError('json');
    }
    const top = exact(parsed, TOP_KEYS, 'document');
    if (top['v'] !== SCHEMA) {
        throw new ModelError('v');
    }
    const view = oneOf(VIEWS, top['view'], 'view');
    if (expected !== null && view !== expected) {
        throw new ModelError('view');
    }
    const kind = oneOf(KINDS, top['kind'], 'kind');
    const statsObject = exact(top['stats'], STATS_KEYS, 'stats');
    const stats = Object.fromEntries(STATS_KEYS.map((key) => [key, int(statsObject[key], 0, U32_MAX, `stats.${key}`)])) as unknown as Stats;
    if (stats.chars > stats.bytes || stats.cjk_chars > stats.chars || stats.cjk_chars > stats.words) {
        throw new ModelError('stats');
    }
    const obs = exact(top['observations'], OBSERVATION_KEYS, 'observations');
    const invisible = int(obs['invisible'], 0, U32_MAX, 'observations.invisible');
    const bidi = int(obs['bidi'], 0, U32_MAX, 'observations.bidi');
    const controls = int(obs['controls'], 0, U32_MAX, 'observations.controls');
    const observations: Observations = {
        bom: bool(obs['bom'], 'observations.bom'),
        line_endings: oneOf(LINE_ENDINGS, obs['line_endings'], 'observations.line_endings'),
        final_newline: bool(obs['final_newline'], 'observations.final_newline'),
        tabs: int(obs['tabs'], 0, U32_MAX, 'observations.tabs'),
        trailing_spaces: int(obs['trailing_spaces'], 0, U32_MAX, 'observations.trailing_spaces'),
        invisible,
        invisible_line: nullableLine(obs['invisible_line'], invisible, 'observations.invisible_line'),
        bidi,
        bidi_line: nullableLine(obs['bidi_line'], bidi, 'observations.bidi_line'),
        controls,
        controls_line: nullableLine(obs['controls_line'], controls, 'observations.controls_line'),
    };
    const shownObject = exact(top['shown'], ['lines', 'bytes'], 'shown');
    const shown = { lines: int(shownObject['lines'], 0, Math.min(LIMITS.shownLines, stats.lines), 'shown.lines'), bytes: int(shownObject['bytes'], 0, Math.min(LIMITS.shownBytes, stats.bytes), 'shown.bytes') };
    const truncated = bool(top['truncated'], 'truncated');
    if (truncated !== shown.lines < stats.lines) {
        throw new ModelError('truncated');
    }
    const lang = top['lang'] === 'und' ? 'und' : oneOf(LANGS, top['lang'], 'lang');
    const langConfidence = int(top['lang_confidence'], 0, 100, 'lang_confidence');
    if (langConfidence < 50 && lang !== 'und') {
        throw new ModelError('lang');
    }
    if (!isLanguage(top['code_lang'])) {
        throw new ModelError('code_lang');
    }
    const checker = new Checker(kind, view, shown.lines);
    let floor = 1;
    const blocks = list(top['blocks'], LIMITS.blocks, 'blocks').map((item, index) => {
        const parsedBlock = block(checker, item, floor, `blocks.${index}`);
        floor = parsedBlock.to + 1;
        return parsedBlock;
    });
    if (view === 'code' && (blocks.length !== (shown.lines === 0 ? 0 : 1) || blocks.some((item) => item.from !== 1 || item.to !== shown.lines))) {
        throw new ModelError('blocks');
    }
    return {
        v: SCHEMA,
        engine: int(top['engine'], 1, 65_535, 'engine'),
        view,
        kind,
        confidence: int(top['confidence'], 0, 100, 'confidence'),
        lang,
        lang_confidence: langConfidence,
        script: oneOf(SCRIPTS, top['script'], 'script'),
        dir: oneOf(DIRS, top['dir'], 'dir'),
        code_lang: top['code_lang'],
        stats,
        observations,
        blocks,
        shown,
        truncated,
        degraded: top['degraded'] === null ? null : oneOf(DEGRADED, top['degraded'], 'degraded'),
    };
}

export function parseDocument(json: string, expected: View | null): IntelDocument | null {
    try {
        return decodeDocument(json, expected);
    } catch {
        return null;
    }
}

export function parseDetection(value: unknown): Detection | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const object = value as Json;
    if (Object.keys(object).length !== 3 || !isLanguage(object['syntax']) || !member(DETECTION_SOURCES, object['source'])) {
        return null;
    }
    const confidence = object['confidence'];
    if (typeof confidence !== 'number' || !Number.isSafeInteger(confidence) || confidence < 0 || confidence > 100) {
        return null;
    }
    return { syntax: object['syntax'], confidence, source: object['source'] };
}
