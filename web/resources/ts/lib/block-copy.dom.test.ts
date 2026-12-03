import { beforeEach, describe, expect, it } from 'vitest';

import { click, flush, mount, need } from '../test/dom';
import { bindBlockCopy, copyRange, copySourceText, LineIndex } from './block-copy';

const clipboard: string[] = [];

function withClipboard(): void {
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: (text: string) => Promise.resolve(void clipboard.push(text)) } });
}

function page(content: string | null): void {
    const source = content === null ? '' : `<textarea id="paste-text" class="copy-source" hidden readonly>${content}</textarea>`;
    mount(
        '<div class="doc" id="doc"><figure class="b-code"><figcaption class="b-head"><span class="b-label">Go</span><span class="b-meta"> \u00b7 2 lines</span> <button type="button" class="linkish b-copy" data-copy-lines="2-3" hidden>[ copy ]</button></figcaption><pre class="b-body"><code></code></pre></figure>' +
            '<figure class="b-log"><figcaption class="b-head"><button type="button" class="linkish b-copy" data-copy-lines="9-12" hidden>[ copy ]</button></figcaption></figure>' +
            '<figure class="b-diff"><figcaption class="b-head"><button type="button" class="linkish b-copy" data-copy-lines="3-2" hidden>[ copy ]</button><button type="button" class="linkish b-copy" data-copy-lines="0-1" hidden>[ copy ]</button></figcaption></figure></div>' +
            source,
    );
}

beforeEach(() => {
    clipboard.length = 0;
    withClipboard();
});

describe('line index', () => {
    it('cuts exact source lines with stored carriage returns and no trailing newline', () => {
        const text = '\ufefffirst\r\nsecond\r\nthird\n\nlast';
        const index = new LineIndex(text);
        expect(index.lines(1, 1)).toBe('first\r');
        expect(index.lines(1, 2)).toBe('first\r\nsecond\r');
        expect(index.lines(3, 5)).toBe('third\n\nlast');
        expect(index.lines(5, 5)).toBe('last');
        expect(index.lines(0, 1)).toBeNull();
        expect(index.lines(5, 6)).toBeNull();
        expect(index.lines(3, 2)).toBeNull();
        expect(new LineIndex('a\n').lines(1, 1)).toBe('a');
        expect(new LineIndex('a\n').lines(2, 2)).toBeNull();
        expect(new LineIndex('\n').lines(1, 1)).toBe('');
        expect(new LineIndex('').lines(1, 1)).toBeNull();
        expect(new LineIndex('lone\rcarriage\n').lines(1, 1)).toBe('lone\rcarriage');
    });

    it('reads only well-formed ranges', () => {
        const button = document.createElement('button');
        for (const [value, expected] of [
            ['2-3', { from: 2, to: 3 }],
            ['7-7', { from: 7, to: 7 }],
            ['3-2', null],
            ['0-1', null],
            ['1-', null],
            ['01-2', null],
            ['1-99999999', null],
            [' 1-2', null],
        ] as const) {
            button.dataset['copyLines'] = value;
            expect(copyRange(button), value).toEqual(expected);
        }
    });
});

describe('per-block copy', () => {
    it('shows the buttons it can serve and copies exact lines of the paste text', async () => {
        page('package main\r\nfunc main() {&#13;\n}\n');
        expect(copySourceText(document)).toBe('package main\r\nfunc main() {\r\n}\n');
        bindBlockCopy(document, () => copySourceText(document));
        const [code, log, reversed, zero] = Array.from(document.querySelectorAll('button.b-copy'), (node) => node as HTMLButtonElement);
        expect(code?.hidden).toBe(false);
        expect(log?.hidden).toBe(true);
        expect(reversed?.hidden).toBe(true);
        expect(zero?.hidden).toBe(true);
        click(need('figure.b-code button.b-copy', HTMLButtonElement));
        await flush();
        expect(clipboard).toEqual(['func main() {\r\n}']);
        expect(document.querySelector('#toasts .toast-text')?.textContent).toBe('[+] lines 2 to 3 copied');
        expect(code?.textContent).toBe('[ copy ]');
    });

    it('stays hidden without the clipboard or without the copy source', () => {
        page(null);
        bindBlockCopy(document, () => copySourceText(document));
        expect(need('figure.b-code button.b-copy', HTMLButtonElement).hidden).toBe(true);
        page('a\nb\nc\n');
        Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined });
        bindBlockCopy(document, () => copySourceText(document));
        expect(need('figure.b-code button.b-copy', HTMLButtonElement).hidden).toBe(true);
    });

    it('copies nothing once the source is gone', async () => {
        page('a\nb\nc\n');
        let source: string | null = 'a\nb\nc\n';
        bindBlockCopy(document, () => source);
        source = null;
        click(need('figure.b-code button.b-copy', HTMLButtonElement));
        await flush();
        expect(clipboard).toEqual([]);
    });
});
