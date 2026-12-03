import { describe, expect, it } from 'vitest';

import { CODE, codeView, CSV_DATA, documentOf, markdown, mixed, PARAGRAPH, PRE } from '../test/intel-docs';
import { decodeDocument, LIMITS, ModelError, parseDetection, parseDocument, safeHref, type View } from './intel-model';

type Json = Record<string, unknown>;

function failure(document: unknown, expected: View | null = null): string | null {
    try {
        decodeDocument(typeof document === 'string' ? document : JSON.stringify(document), expected);
        return null;
    } catch (error) {
        if (!(error instanceof ModelError)) {
            throw error;
        }
        return error.field;
    }
}

function changed(base: Json, change: (document: Json) => void): Json {
    const copy = structuredClone(base);
    change(copy);
    return copy;
}

function blocks(document: Json): Json[] {
    return document['blocks'] as Json[];
}

function block(document: Json, index: number): Json {
    const found = blocks(document)[index];
    if (found === undefined) {
        throw new Error(`block ${index}`);
    }
    return found;
}

function withLine(spans: unknown[], kind = 'mixed'): Json {
    return documentOf([{ type: 'paragraph', from: 1, to: 1, dir: 'ltr', lang: null, reflow: false, joins: [], lines: [spans] }], { kind });
}

describe('document validator', () => {
    it('accepts every block type the engine produces', () => {
        for (const document of [mixed(), markdown(), codeView(5)]) {
            expect(failure(document)).toBeNull();
        }
        const parsed = decodeDocument(JSON.stringify(mixed()), 'auto');
        expect(parsed.blocks.map((item) => item.type)).toEqual(['paragraph', 'code', 'log', 'diff', 'pre', 'data', 'data']);
        expect(parsed.blocks[0]).toEqual(PARAGRAPH);
        expect(parseDocument(JSON.stringify(codeView(5)), 'code')?.blocks).toHaveLength(1);
        expect(parseDocument(JSON.stringify(codeView(2)), 'code')).toBeNull();
    });

    it('refuses a document of another view than the one asked for', () => {
        expect(failure(mixed(), 'text')).toBe('view');
        expect(failure(codeView(3), 'auto')).toBe('view');
        expect(parseDocument(JSON.stringify(mixed()), 'code')).toBeNull();
    });

    it('names the first malformed top-level field', () => {
        const cases: [string, (document: Json) => void][] = [
            ['document', (d) => (d['extra'] = 1)],
            ['document', (d) => delete d['degraded']],
            ['v', (d) => (d['v'] = 2)],
            ['engine', (d) => (d['engine'] = 0)],
            ['engine', (d) => (d['engine'] = 65_536)],
            ['engine', (d) => (d['engine'] = 1.5)],
            ['engine', (d) => (d['engine'] = '1')],
            ['view', (d) => (d['view'] = 'raw')],
            ['kind', (d) => (d['kind'] = 'dox')],
            ['kind', (d) => (d['kind'] = 'person')],
            ['confidence', (d) => (d['confidence'] = 101)],
            ['lang', (d) => (d['lang'] = 'xx')],
            ['lang', (d) => (d['lang_confidence'] = 49)],
            ['lang_confidence', (d) => (d['lang_confidence'] = -1)],
            ['script', (d) => (d['script'] = 'Klingon')],
            ['dir', (d) => (d['dir'] = 'auto')],
            ['code_lang', (d) => (d['code_lang'] = 'brainfuck')],
            ['stats', (d) => (d['stats'] = { bytes: 1 })],
            ['stats.words', (d) => ((d['stats'] as Json)['words'] = -1)],
            ['stats.bytes', (d) => ((d['stats'] as Json)['bytes'] = 4_294_967_296)],
            ['stats', (d) => ((d['stats'] as Json)['chars'] = 401)],
            ['stats', (d) => ((d['stats'] as Json)['cjk_chars'] = 61)],
            ['observations.line_endings', (d) => ((d['observations'] as Json)['line_endings'] = 'cr')],
            ['observations.bidi_line', (d) => ((d['observations'] as Json)['bidi_line'] = 3)],
            ['observations.bidi_line', (d) => ((d['observations'] as Json)['bidi'] = 2)],
            ['observations.bom', (d) => ((d['observations'] as Json)['bom'] = 1)],
            ['shown.lines', (d) => ((d['shown'] as Json)['lines'] = 99)],
            ['shown.bytes', (d) => ((d['shown'] as Json)['bytes'] = LIMITS.shownBytes + 1)],
            ['truncated', (d) => (d['truncated'] = true)],
            ['degraded', (d) => (d['degraded'] = 'broken')],
            ['blocks', (d) => (d['blocks'] = {})],
        ];
        for (const [field, change] of cases) {
            expect(failure(changed(mixed(), change)), field).toBe(field);
        }
        expect(failure(JSON.stringify(mixed()).replace('{"v":1,', '{"__proto__":{"polluted":true},"v":1,'))).toBe('document');
        expect(({} as Json)['polluted']).toBeUndefined();
        expect(failure(changed(mixed(), (d) => ((d['observations'] as Json)['bidi'] = 0)))).toBeNull();
        expect(failure(changed(mixed(), (d) => ((d['stats'] as Json)['lines'] = 40)))).toBe('truncated');
        expect(failure(changed(mixed(), (d) => Object.assign(d, { truncated: true, stats: { ...(d['stats'] as Json), lines: 40 } })))).toBeNull();
        expect(failure(changed(mixed(), (d) => Object.assign(d, { lang: 'und', lang_confidence: 10 })))).toBeNull();
    });

    it('names the first malformed block field', () => {
        const cases: [string, (document: Json) => void][] = [
            ['blocks.0.type', (d) => (block(d, 0)['type'] = 'script')],
            ['blocks.0', (d) => (block(d, 0)['onclick'] = 'x')],
            ['blocks.0.from', (d) => (block(d, 0)['from'] = 0)],
            ['blocks.1.from', (d) => (block(d, 1)['from'] = 2)],
            ['blocks.6.to', (d) => (block(d, 6)['to'] = 99)],
            ['blocks.0.lines', (d) => (block(d, 0)['to'] = 3)],
            ['blocks.0.lines', (d) => (block(d, 0)['lines'] = [[['t', 'x']]])],
            ['blocks.0.joins', (d) => (block(d, 0)['joins'] = [])],
            ['blocks.0.joins', (d) => (block(d, 0)['joins'] = ['\n'])],
            ['blocks.0.lang', (d) => (block(d, 0)['lang'] = 'und')],
            ['blocks.0.dir', (d) => (block(d, 0)['dir'] = 'auto')],
            ['blocks.1.lang', (d) => (block(d, 1)['lang'] = 'cobol')],
            ['blocks.1.source', (d) => (block(d, 1)['source'] = 'guess')],
            ['blocks.1.fence', (d) => (block(d, 1)['fence'] = 'x'.repeat(33))],
            ['blocks.1.fence', (d) => (block(d, 1)['fence'] = 'py\u202ethon')],
            ['blocks.1.fence', (d) => (block(d, 1)['fence'] = 'py\nthon')],
            ['blocks.1.confidence', (d) => (block(d, 1)['confidence'] = 120)],
            ['blocks.1.outline.0.name', (d) => (block(d, 1)['outline'] = [{ kind: 'function', name: '', line: 4 }])],
            ['blocks.1.outline.0.name', (d) => (block(d, 1)['outline'] = [{ kind: 'function', name: 'x'.repeat(65), line: 4 }])],
            ['blocks.1.outline.0.name', (d) => (block(d, 1)['outline'] = [{ kind: 'function', name: 'a\u200bb', line: 4 }])],
            ['blocks.1.outline.0.kind', (d) => (block(d, 1)['outline'] = [{ kind: 'person', name: 'a', line: 4 }])],
            ['blocks.1.outline.0.line', (d) => (block(d, 1)['outline'] = [{ kind: 'function', name: 'a', line: 9 }])],
            ['blocks.1.outline.1.line', (d) => (block(d, 1)['outline'] = [{ kind: 'function', name: 'a', line: 5 }, { kind: 'function', name: 'b', line: 4 }])],
            ['blocks.1.outline', (d) => (block(d, 1)['outline'] = Array.from({ length: LIMITS.outline + 1 }, () => ({ kind: 'function', name: 'a', line: 4 })))],
            ['blocks.2.levels', (d) => (block(d, 2)['levels'] = { info: 1 })],
            ['blocks.2.levels.warn', (d) => ((block(d, 2)['levels'] as Json)['warn'] = -1)],
            ['blocks.2.lines.0.2.level', (d) => (block(d, 2)['lines'] = [[['ts', 't'], ['t', ' '], ['lv', 'X', 'panic']], [], []])],
            ['blocks.3.ops', (d) => (block(d, 3)['ops'] = ['meta'])],
            ['blocks.3.ops', (d) => (block(d, 3)['ops'] = ['meta', 'hunk', 'del', 'boom'])],
            ['blocks.3.added', (d) => (block(d, 3)['added'] = -1)],
            ['blocks.4.role', (d) => (block(d, 4)['role'] = 'dox')],
            ['blocks.5.format', (d) => (block(d, 5)['format'] = 'toml')],
            ['blocks.5.table', (d) => (block(d, 5)['table'] = CSV_DATA['table'])],
            ['blocks.5.error.code', (d) => (block(d, 5)['error'] = { line: 22, column: 3, code: 'field_count' })],
            ['blocks.5.error.line', (d) => (block(d, 5)['error'] = { line: 0, column: 3, code: 'depth' })],
            ['blocks.5.error', (d) => (block(d, 5)['valid'] = true)],
            ['blocks.6.lines', (d) => (block(d, 6)['lines'] = [[['tx', 'a,b']]])],
            ['blocks.6.lines', (d) => (block(d, 6)['highlighted'] = true)],
            ['blocks.6.lines', (d) => (block(d, 6)['table'] = null)],
            ['blocks.6.table.delimiter', (d) => ((block(d, 6)['table'] as Json)['delimiter'] = '\t')],
            ['blocks.6.table.delimiter', (d) => ((block(d, 6)['table'] as Json)['delimiter'] = ':')],
            ['blocks.6.table.head', (d) => ((block(d, 6)['table'] as Json)['head'] = null)],
            ['blocks.6.table.head.0', (d) => ((block(d, 6)['table'] as Json)['head'] = ['x'.repeat(202), 'b'])],
            ['blocks.6.table.body.0.1', (d) => ((block(d, 6)['table'] as Json)['body'] = [['a', 'line\nbreak']])],
            ['blocks.6.table.body.0', (d) => ((block(d, 6)['table'] as Json)['body'] = [Array.from({ length: 21 }, () => 'c')])],
            ['blocks.6.table.body', (d) => ((block(d, 6)['table'] as Json)['body'] = Array.from({ length: 51 }, () => ['a', 'b']))],
            ['blocks.6.table.columns', (d) => ((block(d, 6)['table'] as Json)['columns'] = 1001)],
            ['blocks.6.table', (d) => ((block(d, 6)['table'] as Json)['extra'] = true)],
        ];
        for (const [field, change] of cases) {
            expect(failure(changed(mixed(), change)), field).toBe(field);
        }
        expect(failure(changed(mixed(), (d) => ((block(d, 6)['table'] as Json)['head'] = ['x'.repeat(200) + '\u2026', 'b'])))).toBeNull();
    });

    it('enforces the view and markdown rules', () => {
        expect(failure(changed(markdown(), (d) => (d['kind'] = 'text')))).toBe('blocks.0.type');
        expect(failure(withLine([['i', 'emphasis']]))).toBe('blocks.0.lines.0.0.form');
        expect(failure(withLine([['i', 'emphasis']], 'markdown'))).toBeNull();
        expect(failure(documentOf([PARAGRAPH, PRE], { view: 'text' }), 'text')).toBeNull();
        expect(failure(documentOf([PARAGRAPH, CODE], { view: 'text' }), 'text')).toBe('blocks.1.type');
        expect(failure(documentOf([PARAGRAPH], { view: 'code', lines: 2 }))).toBe('blocks.0.type');
        expect(failure(changed(codeView(4), (d) => (block(d, 0)['source'] = 'fence')))).toBe('blocks.0.source');
        expect(failure(changed(codeView(4), (d) => (block(d, 0)['fence'] = 'py')))).toBe('blocks.0.source');
        expect(failure(changed(codeView(4), (d) => Object.assign(d, { shown: { lines: 5, bytes: 400 }, stats: { ...(d['stats'] as Json), lines: 5 } })))).toBe('blocks');
        expect(failure(changed(codeView(4), (d) => blocks(d).push({ ...CODE, from: 5, to: 5, lines: [[]] })))).toBe('blocks.1.from');
        expect(failure(documentOf([], { view: 'code', lines: 0 }))).toBeNull();
        expect(failure(changed(markdown(), (d) => (block(d, 3)['to'] = 9)))).toBe('blocks.3.to');
        expect(failure(changed(markdown(), (d) => (block(d, 1)['items'] = [])))).toBe('blocks.1.items');
        expect(failure(changed(markdown(), (d) => ((block(d, 1)['items'] as Json[])[1] = { from: 3, to: 3, depth: 0, task: null, dir: 'ltr', lines: [[]] })))).toBe('blocks.1.items.1.from');
        expect(failure(changed(markdown(), (d) => ((block(d, 1)['items'] as Json[])[0] = { from: 3, to: 3, depth: 4, task: null, dir: 'ltr', lines: [[]] })))).toBe('blocks.1.items.0.depth');
        expect(failure(changed(markdown(), (d) => ((block(d, 1)['items'] as Json[])[0] = { from: 3, to: 3, depth: 0, task: 'yes', dir: 'ltr', lines: [[]] })))).toBe('blocks.1.items.0.task');
        expect(failure(changed(markdown(), (d) => (block(d, 0)['level'] = 7)))).toBe('blocks.0.level');
        expect(failure(changed(markdown(), (d) => (block(d, 2)['depth'] = 4)))).toBe('blocks.2.depth');
        expect(failure(changed(markdown(), (d) => (block(d, 1)['start'] = -1)))).toBe('blocks.1.start');
    });

    it('checks every span form against its block family', () => {
        const prose: [string, unknown[]][] = [
            ['blocks.0.lines.0.0.form', ['tx', 'code class in prose']],
            ['blocks.0.lines.0.0.text', ['t', '']],
            ['blocks.0.lines.0.0.text', ['t', 'two\nlines']],
            ['blocks.0.lines.0.0.text', ['t', 'lone \ud800 surrogate']],
            ['blocks.0.lines.0.0', ['t', 'a', 'b']],
            ['blocks.0.lines.0.0.x', ['x', '200b']],
            ['blocks.0.lines.0.0.x', ['x', '0041']],
            ['blocks.0.lines.0.0.x', ['x', 'D800']],
            ['blocks.0.lines.0.0.x', ['x', '110000']],
            ['blocks.0.lines.0.0.x', ['x', '00200B']],
            ['blocks.0.lines.0.0', ['l', 'https://a.example', 'https://a.example']],
            ['blocks.0.lines.0.0.href', ['l', 'https://a.example', '', 'x']],
            ['blocks.0.lines.0.0.href', ['l', 'https://a.example', 7, 'x']],
            ['blocks.0.lines.0.0.display', ['l', 'https://a.example', 'https://a.example', '']],
            ['blocks.0.lines.0.0.display', ['l', 'https://a.example', 'https://a.example', 'https://a.example\u202e']],
            ['blocks.0.lines.0', ['t', 'right\u202eleft']],
            ['blocks.0.lines.0', ['t', 'zero\u200bwidth']],
            ['blocks.0.lines.0', ['t', 'cr\rinside']],
        ];
        for (const [field, span] of prose) {
            expect(failure(withLine([span])), field).toBe(field);
        }
        expect(failure(withLine([['x', '202E'], ['t', 'text'], ['x', '1D173'], ['x', 'E0041'], ['x', '000D']]))).toBeNull();
        const kept = decodeDocument(JSON.stringify(withLine([['l', 'javascript:alert(1)', 'javascript:alert(1)', 'x']])), null);
        expect(kept.blocks[0]?.type === 'paragraph' && kept.blocks[0].lines[0]?.[0]).toEqual(['l', 'javascript:alert(1)', 'javascript:alert(1)', 'x']);
        const code = changed(mixed(), (d) => (block(d, 1)['lines'] = [[['tx', 'a\u200db']], [], []]));
        expect(failure(code)).toBe('blocks.1.lines.0.0.text');
        expect(failure(changed(mixed(), (d) => (block(d, 1)['lines'] = [[['zz', 'x']], [], []])))).toBe('blocks.1.lines.0.0.form');
        expect(failure(changed(mixed(), (d) => (block(d, 1)['lines'] = [[['l', 'https://a.example', 'https://a.example', 'x']], [], []])))).toBe('blocks.1.lines.0.0.form');
        expect(failure(changed(mixed(), (d) => (block(d, 3)['lines'] = [[['ts', 'x']], [], [], []])))).toBe('blocks.3.lines.0.0.form');
        expect(failure(changed(mixed(), (d) => (block(d, 2)['lines'] = [[['l', 'https://a.example', 'https://a.example', 'x']], [], []])))).toBe('blocks.2.lines.0.0.form');
    });

    it('keeps joiners in prose only where the engine keeps them', () => {
        for (const text of ['\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645', '\u2764\ufe0f\u200d\u{1f525}', '\u{1f3f3}\ufe0f\u200d\u{1f308}', 'a\ufe0f\ufe0f', '\u0915\u094d\u200d\u0937']) {
            expect(failure(withLine([['t', text]])), text).toBeNull();
        }
        for (const text of [' \u200cx', 'x\u200c', 'x\u200c y', '\ufe0fx', ' \ufe0e', 'a\u200d\u200db']) {
            expect(failure(withLine([['t', text]])), text).toBe('blocks.0.lines.0');
        }
        expect(failure(withLine([['l', 'https://a.example', 'https://a.example', 'https://a.example'], ['t', '\u200dx']]))).toBeNull();
        expect(failure(withLine([['x', '200B'], ['t', '\u200dx']]))).toBe('blocks.0.lines.0');
        const pre = documentOf([{ type: 'pre', from: 1, to: 1, role: 'indent', dir: 'rtl', lines: [[['t', '\u0645\u06cc\u200c\u062e']]] }]);
        expect(failure(pre)).toBe('blocks.0.lines.0');
    });

    it('caps spans and links per line and per document', () => {
        expect(failure(withLine(Array.from({ length: LIMITS.lineSpans }, (_, i) => (i % 2 === 0 ? ['t', 'a'] : ['x', '200B']))))).toBeNull();
        expect(failure(withLine(Array.from({ length: LIMITS.lineSpans + 1 }, (_, i) => (i % 2 === 0 ? ['t', 'a'] : ['x', '200B']))))).toBe('blocks.0.lines.0');
        const link = ['l', 'https://a.example/x', 'https://a.example/x', 'https://a.example/x'];
        expect(failure(withLine(Array.from({ length: LIMITS.lineLinks }, () => link)))).toBeNull();
        expect(failure(withLine(Array.from({ length: LIMITS.lineLinks + 1 }, () => link)))).toBe('blocks.0.lines.0');
        const many = 400;
        const lines = Array.from({ length: many }, () => Array.from({ length: 251 }, (_, i) => (i % 2 === 0 ? ['t', 'a'] : ['x', '200B'])));
        const huge = documentOf([{ type: 'paragraph', from: 1, to: many, dir: 'ltr', lang: null, reflow: false, joins: [], lines }]);
        expect(failure(huge)).toBe('blocks.0.lines.398');
        const linkLines = Array.from({ length: 80 }, () => Array.from({ length: LIMITS.lineLinks }, () => link));
        expect(failure(documentOf([{ type: 'paragraph', from: 1, to: 80, dir: 'ltr', lang: null, reflow: false, joins: [], lines: linkLines }]))).toBe('blocks.0.lines.78');
        const tooManyBlocks = Array.from({ length: LIMITS.blocks + 1 }, (_, i) => ({ type: 'rule', from: i + 1, to: i + 1 }));
        expect(failure(documentOf(tooManyBlocks, { kind: 'markdown' }))).toBe('blocks');
    });

    it('refuses oversized, malformed and deeply nested JSON', () => {
        expect(failure(' '.repeat(LIMITS.documentJson + 1))).toBe('json');
        expect(failure('{"v":1')).toBe('json');
        expect(failure('[]')).toBe('document');
        expect(failure('null')).toBe('document');
        expect(failure('['.repeat(200_000))).toBe('json');
        expect(failure(`${'['.repeat(5000)}${']'.repeat(5000)}`)).toBe('document');
    });
});

describe('href re-check', () => {
    it('accepts the links the engine writes', () => {
        for (const href of ['https://example.org/issues/12', 'http://xn--80ak6aa92e.com/', 'https://a.example:8443/p?q=1#f', 'https://sub.example.co.uk/%E2%82%AC']) {
            expect(safeHref(href), href).toBe(true);
        }
    });

    it('refuses every dangerous or misleading link', () => {
        for (const href of [
            'javascript:alert(1)',
            'JAVASCRIPT:alert(1)',
            'data:text/html,<script>',
            'vbscript:x',
            'file:///etc/passwd',
            'mailto:a@example.org',
            'tel:+100',
            '//example.org/x',
            'https://user@example.org/',
            'https://user:pass@example.org/',
            'https://127.0.0.1/',
            'https://[::1]/',
            'https://localhost/',
            'https://printer.local/',
            'https://router.home.arpa/',
            'https://intranet/',
            'https://a.example:0/',
            'https://a.example:65536/',
            'https://a.example:080/',
            'https://-bad.example/',
            'https://a.example/"onmouseover=x',
            "https://a.example/'x",
            'https://a.example/<x>',
            'https://a.example/\\x',
            'https://a.example/`x`',
            'https://a.example/ space',
            'https://a.example/\u00e9',
            `https://a.example/${'a'.repeat(LIMITS.urlBytes)}`,
            'https://a.1/',
        ]) {
            expect(safeHref(href), href).toBe(false);
        }
    });
});

describe('detection replies', () => {
    it('accepts only closed-list detections', () => {
        expect(parseDetection({ syntax: 'python', confidence: 97, source: 'model' })).toEqual({ syntax: 'python', confidence: 97, source: 'model' });
        for (const value of [null, [], { syntax: 'cobol', confidence: 1, source: 'model' }, { syntax: 'go', confidence: 101, source: 'model' }, { syntax: 'go', confidence: 0.5, source: 'model' }, { syntax: 'go', confidence: 5, source: 'guess' }, { syntax: 'go', confidence: 5, source: 'model', extra: 1 }]) {
            expect(parseDetection(value)).toBeNull();
        }
    });
});
