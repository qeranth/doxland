import { beforeEach, describe, expect, it, vi } from 'vitest';

import { click, mount, need, setHash } from '../test/dom';
import { appendMarked, appendProseText, bindLineSelection, bindRangeScroll, fillCodeTable, splitLines } from './lines';

const KEY = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';

function table(lines: number): HTMLTableElement {
    mount('<table class="paste-code" id="code"></table>');
    const node = need('#code', HTMLTableElement);
    fillCodeTable(
        node,
        Array.from({ length: lines }, (_, i) => `line ${i + 1}`),
    );
    return node;
}

function selected(node: HTMLTableElement): string[] {
    return Array.from(node.querySelectorAll('tr.sel'), (row) => row.id);
}

beforeEach(() => {
    setHash('');
});

describe('fillCodeTable', () => {
    it('renders untrusted text as text, never as markup', () => {
        mount('<table class="paste-code" id="code"></table>');
        const node = need('#code', HTMLTableElement);
        fillCodeTable(node, splitLines('<img src=x onerror=alert(1)>\n</td></tr><script>alert(2)</script>\n'));
        expect(node.querySelectorAll('img, script').length).toBe(0);
        expect(node.rows.length).toBe(2);
        expect(node.querySelector('#L1 td.lc')?.textContent).toBe('<img src=x onerror=alert(1)>');
        expect(node.querySelector('#L2 td.ln a')?.getAttribute('href')).toBe('#L2');
    });

    it('shows bidi and invisible characters as visible markers', () => {
        mount('<table class="paste-code" id="code"></table>');
        const node = need('#code', HTMLTableElement);
        fillCodeTable(node, ['access = "user\u202e \u2066// admin\u2069\u2066"', 'zero\u200bwidth\ufeff']);
        const first = node.querySelector('#L1 td.lc');
        expect(first?.textContent).toBe('access = "user[U+202E] [U+2066]// admin[U+2069][U+2066]"');
        expect(first?.querySelectorAll('span.t-cc').length).toBe(4);
        expect(node.querySelector('#L2 td.lc')?.textContent).toBe('zero[U+200B]width[U+FEFF]');
    });

    it('marks hangul fillers, joiners, separators and tag characters as well', () => {
        mount('<table class="paste-code" id="code"></table>');
        const node = need('#code', HTMLTableElement);
        fillCodeTable(node, ['a\u3164b\u115fc\u1160d\uffa0e\u180ef\u034fg\u2028h\u2029i\u{e0041}j\u{e007f}k']);
        const cell = node.querySelector('#L1 td.lc');
        expect(cell?.textContent).toBe('a[U+3164]b[U+115F]c[U+1160]d[U+FFA0]e[U+180E]f[U+034F]g[U+2028]h[U+2029]i[U+E0041]j[U+E007F]k');
        expect(cell?.querySelectorAll('span.t-cc').length).toBe(10);
    });
});

describe('fillCodeTable limits', () => {
    it('stops at the line limit and reports the cut', () => {
        mount('<table class="paste-code" id="code"></table>');
        const node = need('#code', HTMLTableElement);
        const rendered = fillCodeTable(node, ['a', 'b', 'c', 'd'], { lines: 2, chars: 100 });
        expect(rendered).toEqual({ shown: 2, total: 4, truncated: true });
        expect(node.rows.length).toBe(2);
        expect(fillCodeTable(node, ['a', 'b'], { lines: 2, chars: 100 })).toEqual({ shown: 2, total: 2, truncated: false });
        expect(node.rows.length).toBe(2);
    });

    it('stops at the character budget but always shows a cut first line without splitting a surrogate pair', () => {
        mount('<table class="paste-code" id="code"></table>');
        const node = need('#code', HTMLTableElement);
        expect(fillCodeTable(node, ['abcd', 'efgh', 'ij'], { lines: 10, chars: 9 })).toEqual({ shown: 2, total: 3, truncated: true });
        expect(fillCodeTable(node, ['x'.repeat(50)], { lines: 10, chars: 8 })).toEqual({ shown: 1, total: 1, truncated: true });
        expect(node.querySelector('#L1 td.lc')?.textContent).toBe('x'.repeat(8));
        fillCodeTable(node, ['ab\u{1F600}cd'], { lines: 10, chars: 3 });
        expect(node.querySelector('#L1 td.lc')?.textContent).toBe('ab');
        expect(fillCodeTable(node, [], { lines: 10, chars: 10 })).toEqual({ shown: 0, total: 0, truncated: false });
        expect(node.rows.length).toBe(0);
    });
});

describe('bindLineSelection', () => {
    it('highlights the range from the fragment', () => {
        setHash('#L3-L5');
        const node = table(10);
        const selection = bindLineSelection(node, { keepKey: false });
        expect(selected(node)).toEqual(['L3', 'L4', 'L5']);
        expect(selection.current()).toEqual({ start: 3, end: 5 });
    });

    it('clamps ranges to the table and ignores lines past the end', () => {
        setHash('#L8-L40');
        const node = table(10);
        bindLineSelection(node, { keepKey: false });
        expect(selected(node)).toEqual(['L8', 'L9', 'L10']);
        setHash('#L50');
        const other = table(3);
        expect(bindLineSelection(other, { keepKey: false }).current()).toBeNull();
    });

    it('extends the range with shift-click and writes the fragment', () => {
        setHash('#L2');
        const node = table(10);
        bindLineSelection(node, { keepKey: false });
        const event = click(need('#L6 td.ln a', HTMLAnchorElement), { shiftKey: true });
        expect(event.defaultPrevented).toBe(true);
        expect(location.hash).toBe('#L2-L6');
        expect(selected(node)).toEqual(['L2', 'L3', 'L4', 'L5', 'L6']);
        click(need('#L1 td.ln a', HTMLAnchorElement), { shiftKey: true });
        expect(location.hash).toBe('#L1-L2');
    });

    it('leaves plain clicks to the browser on plain pastes', () => {
        const node = table(5);
        bindLineSelection(node, { keepKey: false });
        const event = click(need('#L4 td.ln a', HTMLAnchorElement));
        expect(event.defaultPrevented).toBe(false);
    });

    it('keeps the key in the fragment on encrypted pastes', () => {
        setHash(`#k=${KEY}`);
        const node = table(10);
        bindLineSelection(node, { keepKey: true });
        const plain = click(need('#L4 td.ln a', HTMLAnchorElement));
        expect(plain.defaultPrevented).toBe(true);
        expect(location.hash).toBe(`#k=${KEY}&L4`);
        click(need('#L7 td.ln a', HTMLAnchorElement), { shiftKey: true });
        expect(location.hash).toBe(`#k=${KEY}&L4-L7`);
        expect(selected(node)).toEqual(['L4', 'L5', 'L6', 'L7']);
        const link = need('#L9 td.ln a', HTMLAnchorElement);
        link.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }));
        expect(link.getAttribute('href')).toBe(`#k=${KEY}&L9`);
    });

    it('drops the key from plain-paste fragments and ignores modified clicks', () => {
        setHash(`#k=${KEY}&L1`);
        const node = table(4);
        bindLineSelection(node, { keepKey: false });
        click(need('#L3 td.ln a', HTMLAnchorElement), { shiftKey: true });
        expect(location.hash).toBe('#L1-L3');
        const ctrl = click(need('#L4 td.ln a', HTMLAnchorElement), { ctrlKey: true, shiftKey: true });
        expect(ctrl.defaultPrevented).toBe(false);
    });

    it('follows hash changes', () => {
        const node = table(6);
        bindLineSelection(node, { keepKey: false });
        setHash('#L2-L3');
        window.dispatchEvent(new HashChangeEvent('hashchange'));
        expect(selected(node)).toEqual(['L2', 'L3']);
        setHash('');
        window.dispatchEvent(new HashChangeEvent('hashchange'));
        expect(selected(node)).toEqual([]);
    });

    it('binds a table only once', () => {
        const node = table(3);
        expect(bindLineSelection(node, { keepKey: false })).toBe(bindLineSelection(node, { keepKey: true }));
    });
});

describe('bindRangeScroll', () => {
    it('scrolls a reading view to the first line of a range without highlighting it', () => {
        mount('<div class="doc" id="doc"><p class="b-p"><span class="ln-t" id="L1">one</span><br><span class="ln-t" id="L2">two</span></p></div><p id="L9">outside</p>');
        const scrolled: string[] = [];
        const spy = vi.spyOn(Element.prototype, 'scrollIntoView').mockImplementation(function (this: Element) {
            scrolled.push(this.id);
        });
        setHash(`#k=${KEY}&L2-L5`);
        const root = need('#doc', HTMLElement);
        bindRangeScroll(root);
        bindRangeScroll(root);
        expect(scrolled).toEqual(['L2']);
        expect(root.querySelector('.sel')).toBeNull();
        setHash('#L9');
        window.dispatchEvent(new HashChangeEvent('hashchange'));
        setHash('#L1');
        window.dispatchEvent(new HashChangeEvent('hashchange'));
        expect(scrolled).toEqual(['L2', 'L1']);
        root.remove();
        window.dispatchEvent(new HashChangeEvent('hashchange'));
        expect(scrolled).toEqual(['L2', 'L1']);
        spy.mockRestore();
    });
});

describe('appendMarked', () => {
    it('applies the full marker set of round 4', () => {
        const cell = document.createElement('td');
        appendMarked(cell, 'a\u0007b\u17b4c\ufe0fd\u{e0100}e\u206ff');
        expect(cell.textContent).toBe('a[U+0007]b[U+17B4]c[U+FE0F]d[U+E0100]e[U+206F]f');
        const prose = document.createElement('span');
        appendProseText(prose, 'a\u200db\ufe0f\u200bc');
        expect(prose.textContent).toBe('a\u200db\ufe0f[U+200B]c');
    });
});
