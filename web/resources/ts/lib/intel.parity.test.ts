import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { engine, loadIntelWasm } from '../test/intel-wasm';
import { decodeDocument, VIEWS } from './intel-model';

interface ParityCase {
    readonly name: string;
    readonly content: string;
    readonly title: string;
    readonly syntax: string;
    readonly views: Readonly<Record<string, string>>;
}

const FIXTURE = resolve(import.meta.dirname, '../../../../core/crates/doxland-intel/tests/fixtures/parity.json');

describe.skipIf(!existsSync(FIXTURE))('engine parity', () => {
    it('reproduces every native document byte for byte in WebAssembly, and the client accepts each one', () => {
        loadIntelWasm();
        const fixture = JSON.parse(readFileSync(FIXTURE, 'utf8')) as { readonly cases: readonly ParityCase[] };
        expect(fixture.cases.length).toBeGreaterThanOrEqual(30);
        for (const item of fixture.cases) {
            for (const view of VIEWS) {
                const expected = item.views[view];
                expect(typeof expected, `${item.name} ${view}`).toBe('string');
                const produced = engine.analyze_json(item.content, item.title, item.syntax, view, true);
                expect(produced, `${item.name} ${view}`).toBe(expected);
                expect(decodeDocument(produced, view).view).toBe(view);
            }
        }
    });
});

describe('engine output', () => {
    it('always passes the client validator, whatever the input', () => {
        loadIntelWasm();
        const inputs = [
            '',
            '\n',
            'a',
            '\ufeffhello\r\nworld\r\n',
            'x\u202ey\u200bz\u0007\r',
            '\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645 \u2764\ufe0f\u200d\u{1f525}',
            `${'word '.repeat(5000)}\n`,
            'a,b,c\n1,2,3\n4,5,6\n7,8,9\n',
            '{"a": [1, 2, {"b": null}]}\n',
            '<?xml version="1.0"?><r><c a="1"/></r>\n',
            '--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n',
            '2026-11-02T09:14:01Z INFO start\n2026-11-02T09:14:02Z ERROR boom\n',
            '# title\n\n- [x] done\n- [ ] todo\n\n> quote\n\n---\n\n```js\nlet a = 1;\n```\n',
            'see https://example.org/a_(b) and https://xn--80ak6aa92e.com/ and https://user@evil.example/ and javascript:alert(1)\n',
            `${'('.repeat(10_000)}\n`,
            Array.from({ length: 12_000 }, (_, i) => `line ${i}`).join('\n'),
            `${'x'.repeat(1_100_000)}\n`,
        ];
        for (const content of inputs) {
            for (const view of VIEWS) {
                for (const syntax of ['', 'python', 'text']) {
                    const json = engine.analyze_json(content, 'notes.txt', syntax, view, true);
                    expect(() => decodeDocument(json, view), `${JSON.stringify(content.slice(0, 40))} ${view} ${syntax}`).not.toThrow();
                }
            }
        }
    }, 120_000);
});
