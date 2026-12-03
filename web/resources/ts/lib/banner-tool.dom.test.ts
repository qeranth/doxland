import { describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { renderBanner } from './banner-fonts';
import { bindBannerTools } from './banner-tool';
import { BANNER_KEY } from './handover';

const TOOL =
    '<div id="toasts"></div><div data-banner-tool><input id="words" data-banner-words value="doxland">' +
    '<input type="radio" name="banner_font" value="block" checked><input type="radio" name="banner_font" value="thin" id="thin">' +
    '<pre data-banner-preview dir="ltr"></pre><p data-banner-status></p><button type="button" data-banner-copy hidden>[ copy ]</button><button type="button" data-banner-use>[ use in a new paste ]</button></div>';

function okText(words: string, font: string): string {
    const result = renderBanner(words, font);
    if (result.kind !== 'ok') {
        throw new Error(result.kind);
    }
    return result.text;
}

describe('banner tool', () => {
    it('previews as you type, switches fonts and explains limits', () => {
        mount(TOOL);
        Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: () => Promise.resolve() } });
        bindBannerTools(document, () => undefined);
        const preview = need('pre[data-banner-preview]', HTMLElement);
        expect(preview.textContent).toBe(okText('doxland', 'block'));
        expect(need('button[data-banner-copy]', HTMLButtonElement).hidden).toBe(false);
        const thin = need('#thin', HTMLInputElement);
        thin.checked = true;
        thin.dispatchEvent(new Event('change', { bubbles: true }));
        expect(preview.textContent).toBe(okText('doxland', 'thin'));
        const words = need('#words', HTMLInputElement);
        words.value = 'x'.repeat(25);
        words.dispatchEvent(new Event('input'));
        expect(preview.textContent).toBe('');
        expect(need('[data-banner-status]', HTMLElement).textContent).toBe('at most 24 characters.');
        expect(words.getAttribute('aria-invalid')).toBe('true');
        words.value = '<b>hi</b>';
        words.dispatchEvent(new Event('input'));
        expect(preview.querySelector('b')).toBeNull();
        expect(need('[data-banner-status]', HTMLElement).textContent).toBe('');
    });

    it('copies the banner and hands it to a new paste through this tab only', async () => {
        mount(TOOL);
        const writes: string[] = [];
        Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: (text: string) => Promise.resolve(void writes.push(text)) } });
        const visits: string[] = [];
        bindBannerTools(document, (path) => visits.push(path));
        need('button[data-banner-copy]', HTMLButtonElement).click();
        await vi.waitFor(() => {
            expect(writes).toEqual([okText('doxland', 'block')]);
        });
        expect(need('#toasts .toast-text', HTMLElement).textContent).toBe('[+] text copied');
        need('button[data-banner-use]', HTMLButtonElement).click();
        expect(sessionStorage.getItem(BANNER_KEY)).toBe(okText('doxland', 'block'));
        expect(visits).toEqual(['/new']);
    });

    it('turns the title into big letters at the top of the text', () => {
        mount('<div id="toasts"></div><input id="title" value="hi"><textarea id="content">my text</textarea><button type="button" data-banner-insert data-banner-source="#title" data-banner-target="#content" hidden>[ big letters ]</button>');
        bindBannerTools(document, () => undefined);
        const button = need('button[data-banner-insert]', HTMLButtonElement);
        expect(button.hidden).toBe(false);
        button.click();
        expect(need('#content', HTMLTextAreaElement).value).toBe(`${okText('hi', 'block')}\n\nmy text`);
        need('#title', HTMLInputElement).value = 'w'.repeat(30);
        button.click();
        expect(need('#toasts .toast-text', HTMLElement).textContent).toBe('[!] at most 24 characters.');
        expect(document.activeElement?.id).toBe('title');
    });

    it('ignores insert buttons that point outside the page fields', () => {
        mount('<input id="title" value="hi"><textarea id="content"></textarea><button type="button" data-banner-insert data-banner-source="title" data-banner-target="#content[name]">x</button>');
        bindBannerTools(document, () => undefined);
        need('button', HTMLButtonElement).click();
        expect(need('#content', HTMLTextAreaElement).value).toBe('');
    });
});
