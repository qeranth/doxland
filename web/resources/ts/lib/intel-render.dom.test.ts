import { describe, expect, it } from 'vitest';

import { installCatalog } from '../test/catalog';
import { codeView, documentOf, markdown, mixed } from '../test/intel-docs';
import { DATA_ERRORS, decodeDocument, type IntelDocument } from './intel-model';
import { codeLabel, dataErrorKey, LINK_REL, observationsLine, renderDocument, renderFallback, type RenderOptions } from './intel-render';
import { t } from './i18n';

const OPTIONS: RenderOptions = { encrypted: false, prefs: { wrap: false, numbers: true }, codeViewUrl: '/p/Ab3dE5gH9jK1/as/code' };

function model(value: unknown): IntelDocument {
    return decodeDocument(JSON.stringify(value), null);
}

function render(value: unknown, options: RenderOptions = OPTIONS): HTMLDivElement {
    return renderDocument(document, model(value), options);
}

function safe(root: Element): void {
    expect(root.querySelectorAll('script, img, iframe, object, embed, style, svg, form, input').length).toBe(0);
    for (const element of [root, ...root.querySelectorAll('*')]) {
        for (const attribute of element.getAttributeNames()) {
            expect(attribute.startsWith('on'), attribute).toBe(false);
            expect(['style', 'target', 'src', 'srcdoc', 'formaction'].includes(attribute), attribute).toBe(false);
        }
    }
    for (const link of root.querySelectorAll('a')) {
        const href = link.getAttribute('href') ?? '';
        expect(href.startsWith('#L') || href.startsWith('/p/') || /^https?:\/\//.test(href), href).toBe(true);
        if (/^https?:/.test(href)) {
            expect(link.getAttribute('rel')).toBe(LINK_REL);
        }
    }
}

function hostile(text: string): IntelDocument {
    const base = model(mixed());
    const prose = [['t', text]] as const;
    const blocks = base.blocks.map((item) => {
        switch (item.type) {
            case 'paragraph':
                return { ...item, lines: [prose, [['l', text, 'javascript:alert(1)', text]] as const] };
            case 'code':
                return { ...item, fence: text, lang: 'text', outline: [{ kind: 'function' as const, name: text, line: item.from }], lines: [[['kw', text]] as const, [['tx', text]] as const, []] };
            case 'data':
                return item.table === null ? item : { ...item, table: { ...item.table, head: [text, text], body: [[text, text]] } };
            default:
                return item;
        }
    });
    return { ...base, blocks };
}

describe('document renderer', () => {
    it('builds the markup contract for every block of a mixed document', () => {
        const root = render(mixed());
        expect(root.getAttribute('id')).toBe('doc');
        expect(root.className).toBe('doc');
        expect(root.dataset['view']).toBe('auto');
        expect(root.dataset['kind']).toBe('mixed');
        expect(root.getAttribute('dir')).toBe('ltr');
        const paragraph = root.querySelector('p.b-p');
        expect(paragraph?.getAttribute('lang')).toBe('en');
        expect(paragraph?.textContent).toBe('the importer stops at row two, see https://example.org/issues/12 this is the loop:');
        expect(Array.from(paragraph?.querySelectorAll('span.ln-t') ?? [], (node) => node.id)).toEqual(['L1', 'L2']);
        expect(paragraph?.querySelector('br')).toBeNull();
        const link = paragraph?.querySelector('a');
        expect(link?.getAttribute('href')).toBe('https://example.org/issues/12');
        expect(link?.getAttribute('rel')).toBe('nofollow ugc noopener noreferrer');
        expect(link?.hasAttribute('target')).toBe(false);

        const code = root.querySelector('figure.b-code');
        expect(code?.getAttribute('data-lang')).toBe('python');
        expect(code?.querySelector('figcaption.b-head')?.textContent).toBe('Python \u00b7 3 lines [\u00a0copy\u00a0]');
        const copy = code?.querySelector('button.b-copy');
        expect(copy?.getAttribute('data-copy-lines')).toBe('4-6');
        expect(copy?.hasAttribute('hidden')).toBe(true);
        expect(copy?.getAttribute('type')).toBe('button');
        expect(code?.querySelector('pre.b-body')?.getAttribute('dir')).toBe('ltr');
        expect(code?.querySelector('pre.b-body > code')?.textContent).toBe('def load(path):\n    return open(path)\n');
        expect(code?.querySelector('#L4 span.t-kw')?.textContent).toBe('def');
        expect(code?.querySelector('#L6')?.childNodes.length).toBe(0);

        const log = root.querySelector('figure.b-log');
        expect(log?.querySelector('.b-meta')?.textContent).toBe(' \u00b7 3 lines \u00b7 1 error \u00b7 1 warning');
        expect(log?.querySelector('#L10 .lg-lv.lv-error')?.textContent).toBe('ERROR');
        expect(log?.querySelector('#L8 .lg-ts')?.textContent).toBe('2026-11-02T09:14:01Z');

        const diff = root.querySelector('figure.b-diff');
        expect(diff?.querySelector('.b-label')?.textContent).toBe('diff');
        expect(diff?.querySelector('.b-meta')?.textContent).toBe(' \u00b7 1 file \u00b7 +1 \u22121');
        expect(Array.from(diff?.querySelectorAll('span.ln-t') ?? [], (node) => node.className)).toEqual(['ln-t d-meta', 'ln-t d-hunk', 'ln-t d-del', 'ln-t d-add']);

        const pre = root.querySelector('div.b-pre');
        expect(pre?.getAttribute('data-role')).toBe('art');
        expect(pre?.querySelector('pre.b-body')?.textContent).toBe('  _\n\n (_)');

        const json = root.querySelector('figure.b-data[data-format="json"]');
        expect(json?.querySelector('.b-meta')?.textContent).toBe(' \u00b7 2 lines \u00b7 error at line 22, column 3: unexpected end');
        expect(json?.querySelector('.b-meta a')?.getAttribute('href')).toBe('#L22');
        expect(json?.querySelector('span.ln-t.err')?.id).toBe('L22');

        const csv = root.querySelector('figure.b-data[data-format="csv"]');
        expect(csv?.querySelector('.b-meta')?.textContent).toBe(' \u00b7 3 rows \u00b7 2 columns \u00b7 delimiter comma');
        expect(Array.from(csv?.querySelectorAll('thead th') ?? [], (node) => [node.textContent, node.getAttribute('scope')])).toEqual([
            ['item', 'col'],
            ['count', 'col'],
        ]);
        expect(csv?.querySelector('table')?.className).toBe('data-preview sticky');
        expect(csv?.querySelectorAll('tbody tr').length).toBe(2);
        expect(csv?.querySelector('p.b-more')?.textContent).toBe('showing 2 of 3 rows \u00b7 [\u00a0show as code\u00a0]');
        expect(csv?.querySelector('p.b-more a')?.getAttribute('href')).toBe('/p/Ab3dE5gH9jK1/as/code');
        expect(csv?.querySelector('p.b-more a')?.hasAttribute('data-keep-fragment')).toBe(false);
        safe(root);
    });

    it('renders markdown blocks with their tags and keeps the encrypted ids apart', () => {
        const root = render(markdown(), { ...OPTIONS, encrypted: true });
        expect(root.id).toBe('e2e-doc');
        const heading = root.querySelector('h3.b-h');
        expect(heading?.id).toBe('L1');
        expect(heading?.getAttribute('data-level')).toBe('1');
        expect(heading?.querySelector('strong')?.textContent).toBe('notes');
        const list = root.querySelector('ol.b-list');
        expect(list?.getAttribute('start')).toBe('3');
        expect(list?.querySelector('li.b-li.d0 span.task')?.textContent).toBe('[x] ');
        expect(list?.querySelector('li.b-li.d0 code.b-ic')?.textContent).toBe('x = 1');
        expect(list?.querySelector('li.b-li.d1 em')?.textContent).toBe('later');
        expect(list?.querySelector('li.b-li.d1 span.task')).toBeNull();
        expect(root.querySelector('blockquote.b-quote[data-depth="1"] strong > em')?.textContent).toBe('quoted');
        expect(root.querySelector('hr.b-rule')?.id).toBe('L8');
        expect(root.querySelector('blockquote')?.hasAttribute('lang')).toBe(false);
    });

    it('draws the code view table with the outline and the preferences', () => {
        const root = render(codeView(4), { ...OPTIONS, prefs: { wrap: true, numbers: false } });
        expect(root.className).toBe('doc doc-code');
        expect(root.dataset['wrap']).toBe('1');
        expect(root.dataset['numbers']).toBe('0');
        expect(root.querySelector('p.outline')?.textContent).toBe('outline: load \u00b7 parse_row \u00b7 Main');
        expect(Array.from(root.querySelectorAll('p.outline a'), (node) => node.getAttribute('href'))).toEqual(['#L1', '#L2', '#L3']);
        const table = root.querySelector('div.code-box[dir="ltr"] > table.paste-code#paste-code');
        expect(table?.querySelectorAll('tr').length).toBe(4);
        expect(table?.querySelector('tr#L3 td.ln a')?.getAttribute('href')).toBe('#L3');
        expect(table?.querySelector('tr#L3 td.lc')?.textContent).toBe('line 3');
        expect(table?.querySelector('tr#L2 td.lc')?.childNodes.length).toBe(0);
        expect(render(codeView(4), { ...OPTIONS, encrypted: true }).querySelector('table#e2e-code')).not.toBeNull();
        const short = model(codeView(5));
        const noOutline = { ...short, blocks: short.blocks.map((item) => (item.type === 'code' ? { ...item, outline: item.outline.slice(0, 2) } : item)) };
        expect(renderDocument(document, noOutline, OPTIONS).querySelector('p.outline')).toBeNull();
        expect(render(documentOf([], { view: 'code', lines: 0 })).querySelectorAll('table.paste-code tbody tr').length).toBe(0);
    });

    it('keeps hostile model strings as text everywhere', () => {
        for (const text of ['<script>alert(1)</script>', '"><img src=x onerror=alert(1)>', "'><svg onload=alert(1)>", '</pre></code></figure><iframe src=//x>', '&lt;b&gt;']) {
            const root = renderDocument(document, hostile(text), OPTIONS);
            safe(root);
            expect(root.querySelector('p.b-p #L1')?.textContent).toBe(text);
            expect(root.querySelector('p.b-p #L2')?.textContent).toBe(text);
            expect(root.querySelector('p.b-p #L2 a')).toBeNull();
            expect(root.querySelector('figure.b-code .b-label')?.textContent).toBe(text);
            expect(root.querySelector('figure.b-code #L4 .t-kw')?.textContent).toBe(text);
            expect(Array.from(root.querySelectorAll('figure.b-data th, figure.b-data td'), (node) => node.textContent)).toEqual([text, text, text, text]);
        }
    });

    it('marks every marker character again, keeping only the prose joiners', () => {
        const base = model(mixed());
        const text = 'a\u202eb\u200bc\u0007d\u00ade';
        const blocks = base.blocks.map((item) => {
            if (item.type === 'paragraph') {
                return { ...item, lines: [[['t', `${text} \u0645\u06cc\u200c\u062e`]] as const, [['x', '2066']] as const] };
            }
            if (item.type === 'log') {
                return { ...item, lines: [[['t', text]] as const, [['ts', text]] as const, [['lv', text, 'info']] as const] };
            }
            if (item.type === 'diff') {
                return { ...item, lines: [[['t', text]] as const, [['x', 'FEFF']] as const, [], []] };
            }
            if (item.type === 'code') {
                return { ...item, lines: [[['kw', text]] as const, [['tx', '\u200d']] as const, []] };
            }
            if (item.type === 'data' && item.table !== null) {
                return { ...item, table: { ...item.table, head: [text, 'x'], body: [] } };
            }
            return item;
        });
        const root = renderDocument(document, { ...base, blocks }, OPTIONS);
        const marked = 'a[U+202E]b[U+200B]c[U+0007]d[U+00AD]e';
        expect(root.querySelector('#L1')?.textContent).toBe(`${marked} \u0645\u06cc\u200c\u062e`);
        expect(root.querySelector('#L2')?.textContent).toBe('[U+2066]');
        expect(root.querySelector('#L4')?.textContent).toBe(marked);
        expect(root.querySelector('#L5')?.textContent).toBe('[U+200D]');
        for (const id of ['L8', 'L9', 'L10', 'L12']) {
            expect(root.querySelector(`#${id}`)?.textContent, id).toBe(marked);
        }
        expect(root.querySelector('#L13')?.textContent).toBe('[U+FEFF]');
        expect(root.querySelector('figure.b-data th')?.textContent).toBe(marked);
        for (const node of root.querySelectorAll('span.t-cc')) {
            expect(node.textContent).toMatch(/^\[U\+[0-9A-F]{4,6}\]$/);
        }
    });

    it('re-checks link targets and writes a failing link as its source text', () => {
        const decoded = render(documentOf([{ type: 'paragraph', from: 1, to: 1, dir: 'ltr', lang: null, reflow: false, joins: [], lines: [[['t', 'go '], ['l', 'javascript:alert(1)', 'javascript:alert(1)', 'javascript:alert(1)']]] }]));
        expect(decoded.querySelector('a')).toBeNull();
        expect(decoded.querySelector('#L1')?.textContent).toBe('go javascript:alert(1)');
        const base = model(mixed());
        const blocks = base.blocks.map((item) => (item.type === 'paragraph' ? { ...item, lines: [[['l', 'see "this"', 'https://a.example/"x', 'shown']] as const, [['l', 'local', 'https://localhost/', 'local']] as const] } : item));
        const root = renderDocument(document, { ...base, blocks }, OPTIONS);
        expect(root.querySelectorAll('p.b-p a').length).toBe(0);
        expect(root.querySelector('#L1')?.textContent).toBe('see "this"');
        expect(root.querySelector('#L2')?.textContent).toBe('local');
    });

    it('separates plain paragraph lines with breaks and writes the paragraph language only when known', () => {
        const root = render(documentOf([{ type: 'paragraph', from: 1, to: 2, dir: 'rtl', lang: null, reflow: false, joins: [], lines: [[['t', '\u0633\u0644\u0627\u0645']], [['t', 'two']]] }], { dir: 'rtl', lang: 'ar' }));
        const paragraph = root.querySelector('p.b-p');
        expect(paragraph?.getAttribute('dir')).toBe('rtl');
        expect(paragraph?.hasAttribute('lang')).toBe(false);
        expect(paragraph?.querySelectorAll('br').length).toBe(1);
        const joined = render(documentOf([{ type: 'paragraph', from: 1, to: 3, dir: 'ltr', lang: 'ja', reflow: true, joins: ['', ' '], lines: [[['t', '\u65e5\u672c']], [['t', '\u8a9e']], [['t', 'x']]] }]));
        expect(joined.querySelector('p.b-p')?.textContent).toBe('\u65e5\u672c\u8a9e x');
        expect(joined.querySelector('p.b-p')?.getAttribute('lang')).toBe('ja');
    });

    it('uses the fence or the plain-text label for text code blocks', () => {
        expect(codeLabel('text', 'console')).toBe('console');
        expect(codeLabel('text', '')).toBe('plain text');
        expect(codeLabel('text', null)).toBe('plain text');
        expect(codeLabel('objc', null)).toBe('Objective-C');
        expect(codeLabel('csharp', null)).toBe('C#');
        installCatalog('tr');
        expect(codeLabel('text', null)).toBe('d\u00fcz metin');
        expect(codeLabel('python', null)).toBe('Python');
    });

    it('has a message for every data error code', () => {
        for (const codes of Object.values(DATA_ERRORS)) {
            for (const code of codes) {
                expect(t(dataErrorKey(code)), code).not.toBe(dataErrorKey(code));
            }
        }
    });
});

describe('fallback renderer', () => {
    it('splits plain text into auto-direction paragraphs with markers', () => {
        const result = renderFallback(document, '\ufeffone\ntwo\u202e\n \t\n\nthree <b>\n', 'auto', { ...OPTIONS, encrypted: true });
        expect(result).toMatchObject({ shown: 5, total: 5, truncated: false });
        expect(result.root.id).toBe('e2e-doc');
        const paragraphs = result.root.querySelectorAll('p.b-p');
        expect(paragraphs.length).toBe(2);
        expect(Array.from(paragraphs, (node) => node.getAttribute('dir'))).toEqual(['auto', 'auto']);
        expect(paragraphs[0]?.textContent).toBe('onetwo[U+202E]');
        expect(Array.from(paragraphs[0]?.querySelectorAll('span.ln-t') ?? [], (node) => node.id)).toEqual(['L1', 'L2']);
        expect(paragraphs[1]?.querySelector('span.ln-t')?.id).toBe('L5');
        expect(paragraphs[1]?.textContent).toBe('three <b>');
        safe(result.root);
    });

    it('keeps the code view as a table and bounds what it draws', () => {
        const result = renderFallback(document, 'a\nb\n', 'code', OPTIONS);
        expect(result.root.className).toBe('doc doc-code');
        expect(result.root.querySelectorAll('table#paste-code tr').length).toBe(2);
        const long = renderFallback(document, 'x\n'.repeat(10_005), 'text', OPTIONS);
        expect(long).toMatchObject({ shown: 10_000, total: 10_005, truncated: true });
    });
});

describe('header helpers', () => {
    it('writes the observations line like the server partial', () => {
        const line = observationsLine(document, { bom: true, line_endings: 'crlf', final_newline: true, tabs: 0, trailing_spaces: 0, invisible: 2, invisible_line: 4, bidi: 1, bidi_line: 3, controls: 0, controls_line: null });
        expect(line?.className).toBe('meta obs');
        expect(line?.textContent).toBe('starts with a byte order mark \u00b7 windows line endings \u00b7 1 bidi control: these can reorder how the text reads \u00b7 2 invisible characters');
        expect(Array.from(line?.querySelectorAll('a') ?? [], (node) => node.getAttribute('href'))).toEqual(['#L3', '#L4']);
        expect(line?.querySelector('span.obs-bidi a')?.textContent).toBe('1 bidi control');
        expect(line?.querySelectorAll('bdi').length).toBe(4);
        expect(observationsLine(document, { bom: false, line_endings: 'lf', final_newline: true, tabs: 3, trailing_spaces: 1, invisible: 0, invisible_line: null, bidi: 0, bidi_line: null, controls: 0, controls_line: null })).toBeNull();
    });
});
