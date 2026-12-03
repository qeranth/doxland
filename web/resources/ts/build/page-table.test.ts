import { describe, expect, it } from 'vitest';

import { buildTable, hashedName, patchShell, sriOf, TABLE_PLACEHOLDER, type BundleChunk } from './page-table';
import { parsePageTable } from '../nav/pages';

const root = '/web';

function chunk(fileName: string, extra: Partial<BundleChunk> = {}): BundleChunk {
    return { fileName, name: fileName.replace(/^assets\//, '').replace(/-.*$/, ''), isEntry: false, isDynamicEntry: false, facadeModuleId: null, imports: [], dynamicImports: [], code: `/* ${fileName} */`, ...extra };
}

describe('the page table', () => {
    const chunks = [
        chunk('assets/common-aaaaaaaa.js', { isEntry: true, imports: ['assets/site-bbbbbbbb.js'], code: `boot('${TABLE_PLACEHOLDER}')` }),
        chunk('assets/site-bbbbbbbb.js', { dynamicImports: ['assets/terminal-cccccccc.js'] }),
        chunk('assets/terminal-cccccccc.js', { isDynamicEntry: true, imports: ['assets/site-bbbbbbbb.js'] }),
        chunk('assets/paste-view-dddddddd.js', { isEntry: true, facadeModuleId: `${root}/resources/ts/pages/paste-view.ts`, imports: ['assets/site-bbbbbbbb.js'] }),
    ];

    it('pins every page module, its static chunks and every lazy chunk by SRI, and parses back strictly', () => {
        const table = buildTable(chunks, 'assets/common-aaaaaaaa.js', '/build/', root, ['paste-view']);
        expect(table.pages['paste-view']).toEqual({ entry: '/build/assets/paste-view-dddddddd.js', deps: ['/build/assets/site-bbbbbbbb.js'] });
        expect(table.lazy['terminal']?.deps).toEqual(['/build/assets/site-bbbbbbbb.js']);
        expect(table.sri['/build/assets/site-bbbbbbbb.js']).toBe(sriOf('/* assets/site-bbbbbbbb.js */'));
        expect(table.sri['/build/assets/common-aaaaaaaa.js']).toBeUndefined();
        const patched = patchShell(chunks[0]?.code ?? '', table);
        expect(patched).not.toContain(TABLE_PLACEHOLDER);
        const literal = /boot\((".*")\)/.exec(patched)?.[1] ?? '""';
        expect(parsePageTable(JSON.parse(literal) as string)?.pages.get('paste-view')?.entry).toBe('/build/assets/paste-view-dddddddd.js');
        expect(hashedName('assets/common-aaaaaaaa.js', patched)).toMatch(/^assets\/common-[A-Za-z0-9_-]{8}\.js$/);
        expect(hashedName('assets/common-aaaaaaaa.js', patched)).not.toBe(hashedName('assets/common-aaaaaaaa.js', `${patched} `));
    });

    it('refuses a chunk that imports the shell, a missing page and a placeholder that is absent or doubled', () => {
        const cyclic = [...chunks, chunk('assets/x-eeeeeeee.js', { imports: ['assets/common-aaaaaaaa.js'] })];
        expect(() => buildTable(cyclic, 'assets/common-aaaaaaaa.js', '/build/', root, ['paste-view'])).toThrow(/circular/);
        expect(() => buildTable(chunks, 'assets/common-aaaaaaaa.js', '/build/', root, ['paste-view', 'groups'])).toThrow(/groups/);
        const table = buildTable(chunks, 'assets/common-aaaaaaaa.js', '/build/', root, []);
        expect(() => patchShell('boot()', table)).toThrow();
        expect(() => patchShell(`a('${TABLE_PLACEHOLDER}');b('${TABLE_PLACEHOLDER}')`, table)).toThrow();
        expect(patchShell(`a(\`${TABLE_PLACEHOLDER}\`)`, table)).toContain('"{');
    });

    it('parses only well-formed tables', () => {
        expect(parsePageTable('{"pages":{},"lazy":{},"sri":{}}')).not.toBeNull();
        for (const bad of ['', '[]', '{"pages":{},"lazy":{}}', '{"pages":{"x":{"entry":"/build/assets/a.js","deps":[]}},"lazy":{},"sri":{}}', '{"pages":{},"lazy":{},"sri":{"/evil.js":"sha384-' + 'A'.repeat(64) + '"}}', '{"pages":{},"lazy":{},"sri":{"/build/assets/a.js":"sha256-x"}}']) {
            expect(parsePageTable(bad), bad.slice(0, 60)).toBeNull();
        }
    });
});
