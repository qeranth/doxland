import { beforeEach, describe, expect, it } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { csrfToken, parseMe, parsePrefs, readMe } from './islands';
import { applyTheme, bindPrefForms, currentTheme, loadPrefs, shortcutsOn, switchTheme, usableThemes } from './prefs';

const TOKEN = 'csrf-token-value-0123456789';

function page(themes: readonly string[], theme = 'classic', shortcuts = true): void {
    mount(
        `<meta name="csrf-token" content="${TOKEN}"><meta name="theme-color" content="#000000">` +
            themes.map((key) => `<form method="post" action="/prefs/theme" data-theme-form><input type="hidden" name="_token" value="${TOKEN}"><button type="submit" name="theme" value="${key}" aria-pressed="${key === theme ? 'true' : 'false'}">[ ${key} ]</button></form>`).join('') +
            `<form method="post" action="/prefs/keys" data-keys-form><input type="checkbox" name="keys" value="1" ${shortcuts ? 'checked' : ''}><button type="submit">[ save ]</button></form>` +
            `<div id="toasts" role="status"></div><script type="application/json" id="doxland-prefs">${JSON.stringify({ theme, themes, shortcuts })}</script>`,
    );
    document.documentElement.dataset['theme'] = theme;
}

function toastText(): string {
    return document.querySelector('#toasts .toast-text')?.textContent ?? '';
}

beforeEach(() => {
    document.head.querySelectorAll('meta').forEach((node) => node.remove());
});

describe('islands', () => {
    it('reads the masked page token the server issues and nothing outside its alphabet or length', () => {
        const masked = 'Ab9_-'.repeat(40);
        mount(`<meta name="csrf-token" content="${masked}">`);
        expect(csrfToken()).toBe(masked);
        for (const bad of ['short', 'x'.repeat(257), `${'a'.repeat(20)}"><script>`, `${'a'.repeat(20)} b`]) {
            document.head.querySelectorAll('meta').forEach((node) => node.remove());
            mount(`<meta name="csrf-token" content='${bad.replace(/'/g, '')}'>`);
            expect(csrfToken(), bad).toBeNull();
        }
    });

    it('reads the signed-in visitor strictly', () => {
        expect(parseMe({ username: 'ayla_dev', rank: 'rich', joined: '2026-10-01', staff: false })).toEqual({ username: 'ayla_dev', rank: 'rich', joined: new Date('2026-10-01T00:00:00Z'), staff: false });
        expect(parseMe({ username: 'zoe_writes', rank: null, joined: 'soon', staff: true })?.joined).toBeNull();
        for (const bad of [null, 'x', [], { username: 'a' }, { username: 'ayla dev' }, { username: 'ayla_dev', rank: 'god' }]) {
            expect(parseMe(bad), JSON.stringify(bad)).toBeNull();
        }
        mount('<script type="application/json" id="doxland-me">null</script>');
        expect(readMe()).toBeNull();
    });

    it('never offers a theme the visitor may not use and falls back to classic', () => {
        expect(parsePrefs({ theme: 'amber', themes: ['classic', 'green', 'amber'], shortcuts: false })).toEqual({ theme: 'amber', themes: ['classic', 'green', 'amber'], shortcuts: false });
        expect(parsePrefs({ theme: 'amber', themes: ['classic'], shortcuts: true })).toEqual({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true });
        expect(parsePrefs({ theme: 'neon', themes: ['neon', 'white'] })).toEqual({ theme: 'classic', themes: ['classic', 'green', 'white'], shortcuts: true });
        expect(parsePrefs(null)).toEqual({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true });
    });
});

describe('theme and shortcut forms', () => {
    it('switches the theme in place, posts it, follows the theme colour and says so', async () => {
        page(['classic', 'green']);
        const fetch = scriptedFetch();
        fetch.reply(new Response(null, { status: 303 }));
        loadPrefs(parsePrefs({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true }), fetch.fetcher);
        bindPrefForms(document);
        need('button[value=green]', HTMLButtonElement).click();
        expect(document.documentElement.dataset['theme']).toBe('green');
        expect(need('button[value=green]', HTMLButtonElement).getAttribute('aria-pressed')).toBe('true');
        expect(need('button[value=classic]', HTMLButtonElement).getAttribute('aria-pressed')).toBe('false');
        await flush();
        expect(fetch.calls).toHaveLength(1);
        expect(fetch.calls[0]?.url).toBe('/prefs/theme');
        expect(fetch.calls[0]?.init.redirect).toBe('manual');
        expect(String(fetch.calls[0]?.init.body)).toBe(`theme=green&return_to=%2F`);
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(toastText()).toBe('[+] theme: green');
        expect(currentTheme()).toBe('green');
    });

    it('goes back and says so when the server refuses, and never posts a theme the rank lacks', async () => {
        page(['classic', 'green', 'amber']);
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ error: 'nope' }, { status: 429 }));
        loadPrefs(parsePrefs({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true }), fetch.fetcher);
        bindPrefForms(document);
        need('button[value=green]', HTMLButtonElement).click();
        await flush();
        expect(document.documentElement.dataset['theme']).toBe('classic');
        expect(toastText()).toBe("[!] that didn't work. try again.");
        expect(usableThemes()).toEqual(['classic', 'green']);
        expect(await switchTheme(document, 'amber')).toBe(false);
        expect(fetch.calls).toHaveLength(1);
    });

    it('accepts a JSON answer and turns single-key shortcuts off from the checkbox', async () => {
        page(['classic', 'green']);
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ keys: false }));
        loadPrefs(parsePrefs({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true }), fetch.fetcher);
        bindPrefForms(document);
        const box = need('input[name=keys]', HTMLInputElement);
        box.checked = false;
        box.dispatchEvent(new Event('change'));
        await flush();
        expect(shortcutsOn()).toBe(false);
        expect(String(fetch.calls[0]?.init.body)).toBe(`keys=0&return_to=%2F`);
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(toastText()).toBe('[+] shortcuts off');
    });

    it('applies only a hex theme colour from the stylesheet', () => {
        page(['classic']);
        const meta = need('meta[name=theme-color]', HTMLMetaElement);
        applyTheme(document, 'green');
        expect(meta.content).toBe('#000000');
        document.documentElement.style.setProperty('--doxland-bg', '#020c05');
        applyTheme(document, 'green');
        expect(meta.content).toBe('#020c05');
        document.documentElement.style.setProperty('--doxland-bg', 'url(x)');
        applyTheme(document, 'classic');
        expect(meta.content).toBe('#020c05');
    });
});
