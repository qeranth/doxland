import { describe, expect, it } from 'vitest';

import { mount, need } from '../test/dom';
import { checkAsset, manifestDigest, pageResources, readAssets, runVerify, type Fetcher } from './verify';

async function hashes(text: string): Promise<{ sha256: string; sri: string }> {
    const bytes = new TextEncoder().encode(text);
    const sha256 = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)), (b) => b.toString(16).padStart(2, '0')).join('');
    const sri = `sha384-${btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest('SHA-384', bytes))))}`;
    return { sha256, sri };
}

async function page(files: Readonly<Record<string, string>>, digestOverride?: string): Promise<void> {
    const rows: string[] = [];
    const entries: { path: string; sha256: string; sri: string; result: null }[] = [];
    for (const [path, body] of Object.entries(files)) {
        const { sha256, sri } = await hashes(body);
        entries.push({ path, sha256, sri, result: null });
        rows.push(`<tr data-verify-path="${path}" data-sha256="${sha256}" data-sri="${sri}"><td>${path}</td><td><span data-verify-result>[ unchecked ]</span></td></tr>`);
    }
    const digest = digestOverride ?? (await manifestDigest(crypto.subtle, entries));
    mount(`<code id="verify-digest">${digest}</code><p data-verify-status></p><table data-verify-assets><tbody>${rows.join('')}</tbody></table><ul data-verify-page></ul>`);
}

function serve(files: Readonly<Record<string, string>>): Fetcher {
    return (input) => Promise.resolve(input in files ? new Response(files[input]) : new Response('', { status: 404 }));
}

describe('/verify', () => {
    it('computes the sha256sum-style digest over the listed assets', async () => {
        const digest = await manifestDigest(crypto.subtle, [
            { path: '/build/assets/a.js', sha256: 'a'.repeat(64), sri: '', result: null },
            { path: '/build/assets/b.css', sha256: 'b'.repeat(64), sri: '', result: null },
        ]);
        const expected = Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`${'a'.repeat(64)} /build/assets/a.js\n${'b'.repeat(64)} /build/assets/b.css\n`))), (b) => b.toString(16).padStart(2, '0')).join('');
        expect(digest).toBe(expected);
    });

    it('marks every matching asset ok and reports a clean page', async () => {
        const files = { '/build/assets/app-1.js': 'console.info(1)', '/build/assets/e2e-2.wasm': '\u0000asm' };
        await page(files);
        const report = await runVerify(document, crypto.subtle, serve(files));
        expect(report).toEqual({ digest: true, failed: 0, page: 0 });
        expect(Array.from(document.querySelectorAll('[data-verify-result]'), (node) => node.textContent)).toEqual(['[ ok ]', '[ ok ]']);
        expect(need('[data-verify-status]', HTMLElement).textContent).toContain('every asset matches');
    });

    it('flags changed or missing assets and a digest that does not match the list', async () => {
        const files = { '/build/assets/app-1.js': 'console.info(1)', '/build/assets/app-2.js': 'x' };
        await page(files, '0'.repeat(64));
        const report = await runVerify(document, crypto.subtle, serve({ '/build/assets/app-1.js': 'console.info(2)' }));
        expect(report).toEqual({ digest: false, failed: 2, page: 0 });
        expect(Array.from(document.querySelectorAll('[data-verify-result]'), (node) => node.textContent)).toEqual(['[ mismatch ]', '[ unreachable ]']);
        expect(need('[data-verify-status]', HTMLElement).textContent).toContain('digest does not match');
    });

    it('checks that the page itself is pinned by the listed hashes', async () => {
        const files = { '/build/assets/app-1.js': 'one' };
        await page(files);
        const { sri } = await hashes('one');
        const doc = document.implementation.createHTMLDocument('verify');
        doc.body.append(...Array.from(document.body.childNodes, (node) => doc.importNode(node, true)));
        const good = doc.createElement('script');
        good.setAttribute('src', '/build/assets/app-1.js');
        good.setAttribute('integrity', sri);
        const bad = doc.createElement('link');
        bad.setAttribute('rel', 'stylesheet');
        bad.setAttribute('href', '/build/assets/style.css');
        doc.head.append(good, bad);
        expect(pageResources(doc).map((item) => [item.kind, item.path])).toEqual([
            ['script', '/build/assets/app-1.js'],
            ['style', '/build/assets/style.css'],
        ]);
        const report = await runVerify(doc, crypto.subtle, serve(files));
        expect(report?.page).toBe(1);
        expect(doc.querySelector('[data-verify-page]')?.textContent).toContain('(no integrity)');
    });

    it('refuses a malformed asset list and asks for webcrypto', async () => {
        mount('<p data-verify-status></p><table data-verify-assets><tr data-verify-path="/build/../etc/passwd" data-sha256="x" data-sri="y"></tr></table>');
        expect(readAssets(need('table', HTMLElement))).toBeNull();
        expect(await runVerify(document, crypto.subtle, serve({}))).toBeNull();
        expect(need('[data-verify-status]', HTMLElement).textContent).toContain('malformed');
        expect(await runVerify(document, null, serve({}))).toBeNull();
        expect(await checkAsset(crypto.subtle, () => Promise.reject(new Error('down')), { path: '/build/x.js', sha256: '', sri: '', result: null })).toBe('unreachable');
    });
});
