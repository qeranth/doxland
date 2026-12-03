type Json = Record<string, unknown>;

export function stats(lines: number, extra: Json = {}): Json {
    return { bytes: 400, chars: 380, words: 60, lines, cjk_chars: 0, reading_seconds: 16, ...extra };
}

export function observations(extra: Json = {}): Json {
    return { bom: false, line_endings: 'lf', final_newline: true, tabs: 0, trailing_spaces: 0, invisible: 0, invisible_line: null, bidi: 0, bidi_line: null, controls: 0, controls_line: null, ...extra };
}

export function documentOf(blocks: readonly Json[], extra: Json = {}): Json {
    const lines = typeof extra['lines'] === 'number' ? extra['lines'] : Math.max(0, ...blocks.map((block) => Number(block['to'])));
    const { lines: _ignored, ...rest } = extra;
    return {
        v: 1,
        engine: 1,
        view: 'auto',
        kind: 'mixed',
        confidence: 88,
        lang: 'en',
        lang_confidence: 96,
        script: 'Latn',
        dir: 'ltr',
        code_lang: 'python',
        stats: stats(lines),
        observations: observations(),
        blocks,
        shown: { lines, bytes: 400 },
        truncated: false,
        degraded: null,
        ...rest,
    };
}

export const PARAGRAPH: Json = {
    type: 'paragraph',
    from: 1,
    to: 2,
    dir: 'ltr',
    lang: 'en',
    reflow: true,
    joins: [' '],
    lines: [
        [
            ['t', 'the importer stops at row two, see '],
            ['l', 'https://example.org/issues/12', 'https://example.org/issues/12', 'https://example.org/issues/12'],
        ],
        [['t', 'this is the loop:']],
    ],
};

export const CODE: Json = {
    type: 'code',
    from: 4,
    to: 6,
    lang: 'python',
    confidence: 97,
    source: 'fence',
    fence: 'python',
    highlighted: true,
    outline: [{ kind: 'function', name: 'load', line: 4 }],
    lines: [
        [['kw', 'def'], ['tx', ' '], ['fn', 'load'], ['pu', '(path):']],
        [['tx', '    '], ['kw', 'return'], ['tx', ' '], ['fn', 'open'], ['pu', '('], ['va', 'path'], ['pu', ')']],
        [],
    ],
};

export const LOG: Json = {
    type: 'log',
    from: 8,
    to: 10,
    levels: { trace: 0, debug: 0, info: 1, notice: 0, warn: 1, error: 1, fatal: 0 },
    lines: [
        [['ts', '2026-11-02T09:14:01Z'], ['t', ' '], ['lv', 'INFO', 'info'], ['t', '  import started']],
        [['ts', '2026-11-02T09:14:02Z'], ['t', ' '], ['lv', 'WARN', 'warn'], ['t', '  row 1: empty note']],
        [['ts', '2026-11-02T09:14:03Z'], ['t', ' '], ['lv', 'ERROR', 'error'], ['t', ' row 2: bad quote']],
    ],
};

export const DIFF: Json = {
    type: 'diff',
    from: 12,
    to: 15,
    files: 1,
    hunks: 1,
    added: 1,
    removed: 1,
    valid: true,
    ops: ['meta', 'hunk', 'del', 'add'],
    lines: [[['t', '--- a/notes.txt']], [['t', '@@ -1 +1 @@']], [['t', '-old']], [['t', '+new']]],
};

export const PRE: Json = {
    type: 'pre',
    from: 17,
    to: 19,
    role: 'art',
    dir: 'ltr',
    lines: [[['t', '  _']], [], [['t', ' (_)']]],
};

export const JSON_DATA: Json = {
    type: 'data',
    from: 21,
    to: 22,
    format: 'json',
    valid: false,
    error: { line: 22, column: 3, code: 'unexpected_end' },
    highlighted: false,
    lines: [[['tx', '{"a":']], [['tx', '  1']]],
    table: null,
};

export const CSV_DATA: Json = {
    type: 'data',
    from: 24,
    to: 27,
    format: 'csv',
    valid: true,
    error: null,
    highlighted: false,
    lines: [],
    table: { delimiter: ',', header: true, columns: 2, rows: 3, head: ['item', 'count'], body: [['tulips', '40'], ['twine', '1']], truncated: true },
};

export function mixed(): Json {
    return documentOf([PARAGRAPH, CODE, LOG, DIFF, PRE, JSON_DATA, CSV_DATA]);
}

export function markdown(): Json {
    return documentOf(
        [
            { type: 'heading', from: 1, to: 1, level: 1, dir: 'ltr', lang: 'en', spans: [['t', 'release '], ['b', 'notes']] },
            { type: 'list', from: 3, to: 4, ordered: true, start: 3, items: [
                { from: 3, to: 3, depth: 0, task: true, dir: 'ltr', lines: [[['t', 'done '], ['c', 'x = 1']]] },
                { from: 4, to: 4, depth: 1, task: null, dir: 'ltr', lines: [[['i', 'later']]] },
            ] },
            { type: 'quote', from: 6, to: 6, depth: 1, dir: 'ltr', lang: null, lines: [[['bi', 'quoted']]] },
            { type: 'rule', from: 8, to: 8 },
        ],
        { kind: 'markdown' },
    );
}

export function codeView(lines: number): Json {
    return documentOf(
        [
            {
                type: 'code',
                from: 1,
                to: lines,
                lang: 'python',
                confidence: 90,
                source: 'whole',
                fence: null,
                highlighted: false,
                outline: [
                    { kind: 'function', name: 'load', line: 1 },
                    { kind: 'function', name: 'parse_row', line: 2 },
                    { kind: 'class', name: 'Main', line: 3 },
                ],
                lines: Array.from({ length: lines }, (_, index) => (index === 1 ? [] : [['tx', `line ${index + 1}`]])),
            },
        ],
        { view: 'code', kind: 'code' },
    );
}
