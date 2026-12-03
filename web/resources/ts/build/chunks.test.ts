import { describe, expect, it } from 'vitest';

import { cleanId, isRuntimeModule, KIT_CHUNK, pageScripts, SITE_CHUNK, SiteChunker, staticClosure, type GraphNode } from './chunks';

const graph: Readonly<Record<string, GraphNode>> = {
    '/e/common.ts': { importedIds: ['/l/dom.ts', '/l/menu.ts'] },
    '/l/dom.ts': { importedIds: [] },
    '/l/menu.ts': { importedIds: ['/l/dom.ts', '/l/toast.ts'] },
    '/l/toast.ts': { importedIds: ['/l/dom.ts'] },
    '/e/paste.ts': { importedIds: ['/l/dom.ts', '/l/e2e.ts'] },
    '/l/e2e.ts': { importedIds: [] },
};
const read = (id: string): GraphNode | null => graph[id] ?? null;

describe('chunk groups', () => {
    it('collects the static closure of the site entry, cycles included', () => {
        expect([...staticClosure('/e/common.ts', read)].sort()).toEqual(['/e/common.ts', '/l/dom.ts', '/l/menu.ts', '/l/toast.ts']);
        const cyclic = (id: string): GraphNode => ({ importedIds: [id === 'a' ? 'b' : 'a'] });
        expect([...staticClosure('a', cyclic)].sort()).toEqual(['a', 'b']);
        expect(() => staticClosure('n0', (id) => ({ importedIds: [`n${String(Number(id.slice(1)) + 1)}`] }), 50)).toThrow();
    });

    it('names site modules and leaves the rest to the kit group', () => {
        const chunker = new SiteChunker('/e/common.ts');
        expect(chunker.nameFor('/l/toast.ts', read)).toBe(SITE_CHUNK);
        expect(chunker.nameFor('/l/menu.ts?used', read)).toBe(SITE_CHUNK);
        expect(chunker.nameFor('/l/e2e.ts', read)).toBeNull();
        expect(chunker.nameFor('\0rolldown/runtime.js', read)).toBe(SITE_CHUNK);
        expect(KIT_CHUNK).not.toBe(SITE_CHUNK);
        expect(cleanId('/a.ts?x=1')).toBe('/a.ts');
        expect(isRuntimeModule('/n/vite/preload-helper.js')).toBe(true);
        expect(isRuntimeModule('/l/runtime.ts')).toBe(false);
        const withAssets = new SiteChunker('/e/common.ts', ['\0virtual:assets']);
        expect(withAssets.nameFor('\0virtual:assets', read)).toBe(SITE_CHUNK);
        expect(withAssets.nameFor('/l/e2e.ts', read)).toBeNull();
    });

    it('counts the scripts a page loads before load', () => {
        const manifest = {
            'e/common.ts': { file: 'assets/common-a.js', isEntry: true },
            '_kit.js': { file: 'assets/kit-b.js', imports: ['e/common.ts'] },
            'e/paste.ts': { file: 'assets/paste-c.js', imports: ['_kit.js', 'e/common.ts'] },
            'e/verify.ts': { file: 'assets/verify-d.js', imports: ['e/common.ts'] },
            'e/style.css': { file: 'assets/style-e.css' },
        };
        expect(pageScripts(manifest, 'e/common.ts', 'e/paste.ts')).toEqual(['assets/common-a.js', 'assets/kit-b.js', 'assets/paste-c.js']);
        expect(pageScripts(manifest, 'e/common.ts', 'e/verify.ts')).toEqual(['assets/common-a.js', 'assets/verify-d.js']);
        expect(() => pageScripts(manifest, 'e/common.ts', 'e/missing.ts')).toThrow();
        expect(() => pageScripts({ a: { file: 'a.js', imports: ['b'] }, b: { file: 'b.js', imports: ['a'] } }, 'a', 'b')).toThrow();
    });
});
