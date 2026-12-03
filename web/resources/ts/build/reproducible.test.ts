import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { brotliDecompressSync } from 'node:zlib';

import { afterAll, describe, expect, it } from 'vitest';

import { pageScripts } from './chunks';
import { forbiddenSink, sri, type IntegrityManifest } from './client-plugin';
import { PAGE_MODULES } from './page-table';
import { parsePageTable } from '../nav/pages';

const web = resolve(import.meta.dirname, '../../..');
const work = mkdtempSync(join(tmpdir(), 'doxland-bundle-'));

function hashes(root: string): Map<string, string> {
    const out = new Map<string, string>();
    const walk = (dir: string): void => {
        for (const name of readdirSync(dir).sort()) {
            const path = join(dir, name);
            if (statSync(path).isDirectory()) {
                walk(path);
            } else {
                out.set(relative(root, path), createHash('sha256').update(readFileSync(path)).digest('hex'));
            }
        }
    };
    walk(root);
    return out;
}

function build(label: string): string {
    const out = join(work, label);
    execFileSync(process.execPath, [join(web, 'node_modules/vite/bin/vite.js'), 'build', '--logLevel', 'error'], {
        cwd: web,
        env: { ...process.env, DOXLAND_BUILD_OUT: out, DOXLAND_COMMIT: 'c'.repeat(40), SOURCE_DATE_EPOCH: '1793482973', DOXLAND_RELEASE: 'v4.0.0-test' },
        stdio: ['ignore', 'ignore', 'inherit'],
    });
    return out;
}

afterAll(() => {
    rmSync(work, { recursive: true, force: true });
});

describe('client bundle', () => {
    it('is byte-identical across two builds and pins every worker and module', () => {
        const first = build('a');
        const second = build('b');
        const a = hashes(first);
        expect([...a.entries()]).toEqual([...hashes(second).entries()]);
        const integrity = JSON.parse(readFileSync(join(first, 'integrity.json'), 'utf8')) as IntegrityManifest;
        const paths = integrity.assets.map((asset) => asset.path);
        for (const stem of ['e2e', 'text', 'intel']) {
            expect(paths.some((path) => new RegExp(`^/build/assets/${stem}-[A-Za-z0-9_-]{12}\\.wasm$`).test(path)), stem).toBe(true);
            expect(paths.some((path) => new RegExp(`^/build/assets/${stem}\\.worker-[A-Za-z0-9_-]{12}\\.js$`).test(path)), stem).toBe(true);
        }
        for (const asset of integrity.assets) {
            const bytes = readFileSync(join(first, asset.path.replace(/^\/build\//, '')));
            expect(asset.sri).toBe(sri(bytes));
            if (asset.path.endsWith('.js')) {
                expect(forbiddenSink(bytes.toString('utf8')), asset.path).toBeNull();
            }
        }
        const compressed = [...a.keys()].filter((path) => path.endsWith('.br'));
        expect(a.size - compressed.length).toBe(integrity.assets.length + 2);
        for (const path of compressed) {
            expect(brotliDecompressSync(readFileSync(join(first, path))).equals(readFileSync(join(first, path.slice(0, -3)))), path).toBe(true);
        }
        expect(compressed.length).toBe(integrity.assets.filter((asset) => /\.(?:js|css|wasm)$/.test(asset.path)).length);
        const manifest = JSON.parse(readFileSync(join(first, 'manifest.json'), 'utf8')) as Readonly<Record<string, { readonly file?: string; readonly integrity?: string; readonly imports?: readonly string[] }>>;
        for (const entry of ['resources/ts/pages/order.ts', 'resources/ts/pages/account.ts', 'resources/ts/pages/paste-new.ts']) {
            const file = manifest[entry]?.file ?? '';
            expect(file, entry).toMatch(/^assets\/[A-Za-z0-9._-]+\.js$/);
            const bytes = readFileSync(join(first, file));
            expect(manifest[entry]?.integrity, entry).toBe(sri(bytes));
            expect(paths, entry).toContain(`/build/${file}`);
            expect(forbiddenSink(bytes.toString('utf8')), entry).toBeNull();
        }
        const site = 'resources/ts/entries/common.ts';
        const pages = Object.keys(manifest).filter((key) => /^resources\/ts\/pages\/[a-z-]+\.ts$/.test(key));
        expect(pages.length).toBe(PAGE_MODULES.length);
        for (const page of pages) {
            const scripts = pageScripts(manifest, site, page);
            expect(scripts.length, page).toBeLessThanOrEqual(4);
            for (const script of scripts) {
                expect(script, page).toMatch(/^assets\/[a-z-]+-[A-Za-z0-9_-]{8}\.js$/);
            }
        }
        expect(pageScripts(manifest, site, 'resources/ts/pages/paste-view.ts')).toHaveLength(3);
        const shell = readFileSync(join(first, manifest[site]?.file ?? ''), 'utf8');
        const literal = /"(\{\\"pages\\".*?\})"/.exec(shell)?.[1] ?? '';
        const table = parsePageTable(JSON.parse(`"${literal}"`) as string);
        expect(table).not.toBeNull();
        for (const name of PAGE_MODULES) {
            const spec = table?.pages.get(name);
            expect(spec, name).toBeDefined();
            for (const url of [spec?.entry ?? '', ...(spec?.deps ?? [])]) {
                expect(table?.sri.get(url), url).toBe(sri(readFileSync(join(first, url.replace(/^\/build\//, '')))));
                expect(paths, url).toContain(url);
            }
        }
        for (const [url, value] of table?.sri ?? []) {
            expect(value, url).toBe(sri(readFileSync(join(first, url.replace(/^\/build\//, '')))));
        }
    }, 600_000);
});
