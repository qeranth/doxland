import { afterEach, describe, expect, it } from 'vitest';

import { forgetLink } from './fragment';
import { bindQrClient } from './qr-share';

const KEY = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const ID = 'T8PXHwOvw8Kg';

function page(): void {
    document.body.innerHTML = `
        <code id="share-url" data-qr-url>http://127.0.0.1/p/${ID}</code>
        <p class="hint" data-qr-url-hint>the address above has no key</p>
        <div data-qr-client data-paste-id="${ID}">
            <p data-qr-status></p>
            <div data-qr-codes hidden><pre data-qr-unicode></pre><pre data-qr-ascii></pre></div>
            <button type="button" data-qr-download hidden></button>
        </div>`;
}

afterEach(() => {
    forgetLink();
    history.replaceState(null, '', '/');
    document.body.innerHTML = '';
});

describe('bindQrClient', () => {
    it('fills the link with the key and hides the missing-key hint', () => {
        history.replaceState(null, '', `/p/${ID}/qr#k2=${KEY}`);
        page();
        expect(bindQrClient(document)).toBe(true);
        expect(document.querySelector('[data-qr-url]')?.textContent).toBe(`${location.origin}/p/${ID}#k2=${KEY}`);
        expect(document.querySelector<HTMLElement>('[data-qr-url-hint]')?.hidden).toBe(true);
        expect(document.querySelector<HTMLElement>('[data-qr-codes]')?.hidden).toBe(false);
    });

    it('keeps the hint and the keyless link when the address carries no key', () => {
        history.replaceState(null, '', `/p/${ID}/qr`);
        page();
        expect(bindQrClient(document)).toBe(true);
        expect(document.querySelector('[data-qr-url]')?.textContent).toBe(`http://127.0.0.1/p/${ID}`);
        expect(document.querySelector<HTMLElement>('[data-qr-url-hint]')?.hidden).toBe(false);
        expect(document.querySelector<HTMLElement>('[data-qr-codes]')?.hidden).toBe(true);
    });
});
