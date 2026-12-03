import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { decodeDocument } from './intel-model';
import { renderDocument, type RenderOptions } from './intel-render';

type Tree = [string, Record<string, string>, ...(Tree | string)[]];

const FIXTURES = resolve(import.meta.dirname, '../../../tests/Feature/View/Fixtures/Intel');
const OPTIONS: RenderOptions = {
    encrypted: false,
    prefs: { wrap: false, numbers: true },
    codeViewUrl: '/p/Fixture00001/as/code',
};

function tree(element: Element): Tree {
    const attributes: Record<string, string> = {};
    for (const name of element.getAttributeNames().sort()) {
        attributes[name] = element.getAttribute(name) ?? '';
    }
    const out: Tree = [element.tagName.toLowerCase(), attributes];
    let text = '';
    for (const child of element.childNodes) {
        if (child.nodeType === child.TEXT_NODE) {
            text += child.textContent ?? '';
            continue;
        }
        if (text !== '') {
            out.push(text);
            text = '';
        }
        if (!(child instanceof Element)) {
            throw new Error(`unexpected ${child.nodeName} node`);
        }
        out.push(tree(child));
    }
    if (text !== '') {
        out.push(text);
    }
    return out;
}

const names = readdirSync(FIXTURES)
    .filter((file) => file.endsWith('.json') && !file.endsWith('.tree.json'))
    .map((file) => file.slice(0, -'.json'.length))
    .sort();

describe('shared render fixtures', () => {
    it('exist for every block type', () => {
        expect(names.length).toBeGreaterThanOrEqual(10);
    });

    for (const name of names) {
        it(`renders ${name} into the same element tree as the server`, () => {
            const model = decodeDocument(readFileSync(join(FIXTURES, `${name}.json`), 'utf8'), null);
            const expected: unknown = JSON.parse(readFileSync(join(FIXTURES, `${name}.tree.json`), 'utf8'));
            expect(tree(renderDocument(document, model, OPTIONS))).toEqual(expected);
        });
    }
});
