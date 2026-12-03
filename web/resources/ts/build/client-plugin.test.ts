import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { describe, expect, it } from 'vitest';

import { contentFileName, forbiddenSink, glueExports, integrityDigest, integrityManifest, readRelease, sha256, sri, workerAbsent } from './client-plugin';

describe('client build integrity', () => {
    it('hashes like sha256sum and the SRI format', () => {
        expect(sha256('abc')).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
        expect(sri('abc')).toBe(`sha384-${createHash('sha384').update('abc').digest('base64')}`);
        expect(contentFileName('e2e.worker', 'js', 'abc')).toMatch(/^assets\/e2e\.worker-[A-Za-z0-9_-]{12}\.js$/);
        expect(contentFileName('e2e', 'wasm', 'abc')).not.toBe(contentFileName('e2e', 'wasm', 'abd'));
    });

    it('writes integrity.json with sorted assets and the digest over "sha256 path" lines', () => {
        const files = new Map<string, string>([
            ['/build/assets/b.js', 'b'],
            ['/build/assets/a.css', 'a'],
            ['/build/assets/e2e-x.wasm', 'w'],
        ]);
        const manifest = integrityManifest({ version: 'v3.0.0', commit: 'a'.repeat(40), epoch: 1_793_482_973 }, files);
        expect(manifest.assets.map((asset) => asset.path)).toEqual(['/build/assets/a.css', '/build/assets/b.js', '/build/assets/e2e-x.wasm']);
        expect(manifest.built_at).toBe('2026-10-31T21:42:53Z');
        expect(manifest.digest).toBe(sha256(manifest.assets.map((asset) => `${asset.sha256} ${asset.path}\n`).join('')));
        expect(integrityDigest(manifest.assets)).toBe(manifest.digest);
        expect(manifest.assets[0]).toEqual({ path: '/build/assets/a.css', sha256: sha256('a'), sri: sri('a') });
        expect(Object.keys(manifest)).toEqual(['version', 'commit', 'built_at', 'assets', 'digest']);
    });

    it('takes release metadata from the environment or git and validates it', () => {
        expect(readRelease('/nonexistent', { DOXLAND_COMMIT: 'b'.repeat(40), SOURCE_DATE_EPOCH: '1793482973', DOXLAND_RELEASE: 'v3.0.0' })).toEqual({ version: 'v3.0.0', commit: 'b'.repeat(40), epoch: 1_793_482_973 });
        for (const env of [
            { DOXLAND_COMMIT: 'B'.repeat(40), SOURCE_DATE_EPOCH: '1', DOXLAND_RELEASE: 'v' },
            { DOXLAND_COMMIT: 'b'.repeat(40), SOURCE_DATE_EPOCH: '0123', DOXLAND_RELEASE: 'v' },
            { DOXLAND_COMMIT: 'b'.repeat(40), SOURCE_DATE_EPOCH: '1', DOXLAND_RELEASE: 'v 1' },
            { DOXLAND_COMMIT: 'b'.repeat(40), SOURCE_DATE_EPOCH: '1', DOXLAND_RELEASE: '<script>' },
        ]) {
            expect(() => readRelease('/nonexistent', env)).toThrow();
        }
    });

    it('finds forbidden sinks in built code', () => {
        for (const code of ['a.innerHTML=b', 'x.outerHTML', 'el.insertAdjacentHTML("x")', 'document.write(1)', 'eval (x)', 'new Function("a")', 'setTimeout("x()",1)', 'setInterval(`x`,1)']) {
            expect(forbiddenSink(code), code).not.toBeNull();
        }
        for (const code of ['node.textContent=x', 'setTimeout(()=>{},1)', 'const evaluate=1', 'retrieval(x)', 'innerHTMLish']) {
            expect(forbiddenSink(code), code).toBeNull();
        }
    });

    it('detects whether a wasm-bindgen glue exports what a worker needs', () => {
        const dir = mkdtempSync(join(tmpdir(), 'doxland-glue-'));
        try {
            const glue = join(dir, 'glue.js');
            writeFileSync(glue, 'export class Device {\n}\nexport function diff_json(a, b) {}\nfunction initSync() {}\nexport { initSync, __wbg_init as default };\n');
            expect(glueExports(glue, ['initSync', 'diff_json', 'Device'])).toBe(true);
            expect(glueExports(glue, ['detect_json'])).toBe(false);
            expect(glueExports(glue, ['Dev'])).toBe(false);
            expect(glueExports(join(dir, 'missing.js'), ['initSync'])).toBe(false);
            const worker = { exportName: 'DM_WORKER', stem: 'dm', entry: 'dm.worker.ts', wasm: join(dir, 'missing_bg.wasm'), module: { kind: 'bindgen', glue: join(dir, 'missing.js'), aliases: [], exports: ['initSync'] } } as const;
            expect(workerAbsent(worker)).toBe(false);
            expect(workerAbsent({ ...worker, optional: true })).toBe(true);
            expect(workerAbsent({ ...worker, optional: true, module: { ...worker.module, glue } })).toBe(false);
        } finally {
            rmSync(dir, { recursive: true, force: true });
        }
    });
});
