import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { instantAnimations } from '../test/animation';
import { flush, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { bindAbout, bindNext, bindShare, readNext, shareLink } from './paste-page';
import { bindSwaps } from './swap';

const TOKEN = 'csrf-token-value-0123456789';
const SHARE = `<div id="toasts" role="status"></div><a href="/p/Ab3dE5gH9jK1/qr" data-share data-share-url="${location.origin}/p/Ab3dE5gH9jK1" id="share">[ share ]</a>`;

function toastText(): string {
    return document.querySelector('#toasts .toast-text')?.textContent ?? '';
}

describe('share', () => {
    it('builds the link of this paste only, with the key of a protected paste', () => {
        expect(shareLink('/p/Ab3dE5gH9jK1', '')).toBe(`${location.origin}/p/Ab3dE5gH9jK1`);
        expect(shareLink(`${location.origin}/p/Ab3dE5gH9jK1`, '#k2=abc')).toBe(`${location.origin}/p/Ab3dE5gH9jK1#k2=abc`);
        for (const bad of ['https://evil.example/p/Ab3dE5gH9jK1', '/p/Ab3dE5gH9jK1/raw', '/p/Ab3dE5gH9jK1?x', 'javascript:alert(1)', '']) {
            expect(shareLink(bad, ''), bad).toBeNull();
        }
    });

    it('uses the share sheet when there is one and copies otherwise', async () => {
        mount(SHARE);
        const shared: ShareData[] = [];
        bindShare(document, { fragment: () => '#k2=key', share: async (data) => void shared.push(data), copy: async () => true });
        need('#share', HTMLAnchorElement).click();
        await flush();
        expect(shared).toEqual([{ url: `${location.origin}/p/Ab3dE5gH9jK1#k2=key` }]);
        mount(SHARE);
        const copied: string[] = [];
        bindShare(document, { fragment: () => '', share: null, copy: (text) => Promise.resolve(copied.push(text) > 0) });
        need('#share', HTMLAnchorElement).click();
        await flush();
        expect(copied).toEqual([`${location.origin}/p/Ab3dE5gH9jK1`]);
        expect(toastText()).toBe('[+] link copied');
    });

    it('says that a copied protected link holds the key, and stays quiet when the sheet is dismissed', async () => {
        mount(SHARE);
        const copied: string[] = [];
        bindShare(document, { fragment: () => '#k2=key', share: () => Promise.reject(new DOMException('dismissed', 'AbortError')), copy: (text) => Promise.resolve(copied.push(text) > 0) });
        need('#share', HTMLAnchorElement).click();
        await flush();
        expect(copied).toEqual([]);
        mount(SHARE);
        bindShare(document, { fragment: () => '#k2=key', share: () => Promise.reject(new TypeError('no sheet')), copy: (text) => Promise.resolve(copied.push(text) > 0) });
        need('#share', HTMLAnchorElement).click();
        await flush();
        expect(copied).toEqual([`${location.origin}/p/Ab3dE5gH9jK1#k2=key`]);
        expect(toastText()).toBe('[+] link copied. it includes the key.');
    });

    it('copies the plain link from the phone share menu and refuses a foreign address', async () => {
        const item = (url: string): string => `<div id="toasts" role="status"></div><button type="button" class="linkish" id="copy-link" data-share-copy="link" data-share-url="${url}"><span class="w-set"><span data-label="copy">copy the link</span><span data-label="copied" aria-hidden="true">copied</span></span></button>`;
        mount(item(`${location.origin}/p/Ab3dE5gH9jK1`));
        const copied: string[] = [];
        bindShare(document, { fragment: () => '#k2=key', share: null, copy: (text) => Promise.resolve(copied.push(text) > 0) });
        need('#copy-link', HTMLButtonElement).click();
        await flush();
        expect(copied).toEqual([`${location.origin}/p/Ab3dE5gH9jK1`]);
        mount(item('https://evil.example/p/Ab3dE5gH9jK1'));
        bindShare(document, { fragment: () => '', share: null, copy: (text) => Promise.resolve(copied.push(text) > 0) });
        need('#copy-link', HTMLButtonElement).click();
        await flush();
        expect(copied).toHaveLength(1);
    });
});

describe('next paste', () => {
    it('asks for the next paste on intent and points the link straight at it', async () => {
        mount('<main><a href="/p/Ab3dE5gH9jK1/next" data-next id="next">[ next paste -> ]</a></main>');
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ next: '/p/zzzzzzzzzzzz' }));
        bindNext(document, fetch.fetcher);
        const link = need('#next', HTMLAnchorElement);
        link.dispatchEvent(new Event('pointerenter'));
        link.dispatchEvent(new Event('focus'));
        await flush();
        expect(fetch.calls).toHaveLength(1);
        expect(fetch.calls[0]?.url).toBe('/p/Ab3dE5gH9jK1/next');
        expect(fetch.calls[0]?.init.redirect).toBe('error');
        expect(link.getAttribute('href')).toBe('/p/zzzzzzzzzzzz');
    });

    it('keeps the link when the answer is anything else', async () => {
        expect(readNext({ next: null })).toBeNull();
        expect(readNext({ next: 'https://evil.example/p/zzzzzzzzzzzz' })).toBeUndefined();
        expect(readNext({ next: '/p/zzzzzzzzzzzz', more: 1 })).toBeUndefined();
        expect(readNext({ next: '/admin' })).toBeUndefined();
        mount('<main><a href="/p/Ab3dE5gH9jK1/next" data-next id="next">next</a></main>');
        const fetch = scriptedFetch(() => jsonResponse({ next: 'javascript:alert(1)' }));
        bindNext(document, fetch.fetcher);
        need('#next', HTMLAnchorElement).dispatchEvent(new Event('pointerenter'));
        await flush();
        expect(need('#next', HTMLAnchorElement).getAttribute('href')).toBe('/p/Ab3dE5gH9jK1/next');
    });
});

describe('about this paste', () => {
    it('opens from the menu item and from the address', async () => {
        const restore = instantAnimations();
        mount('<details class="menu" open><summary>more</summary><ul class="menu-list"><li><a href="#about" data-about-open id="open">about this paste</a></li></ul></details><details id="about"><summary>about</summary><dl></dl></details>');
        bindAbout(document);
        need('#open', HTMLAnchorElement).click();
        await flush();
        expect(need('#about', HTMLDetailsElement).open).toBe(true);
        expect(need('details.menu', HTMLDetailsElement).open).toBe(false);
        restore();
        history.replaceState(null, '', '/p/Ab3dE5gH9jK1#about');
        mount('<details id="about"><summary>about</summary></details>');
        bindAbout(document);
        expect(need('#about', HTMLDetailsElement).open).toBe(true);
        history.replaceState(null, '', '/');
    });
});

describe('follow and save', () => {
    let restore: () => void = () => undefined;
    beforeEach(() => {
        restore = instantAnimations();
    });
    afterEach(() => {
        restore();
    });
    const PAIR =
        `<meta name="csrf-token" content="${TOKEN}"><div id="toasts" role="status"></div><p data-followers>12 followers</p>` +
        '<div data-swap data-name="zoe_writes">' +
        `<form method="post" action="/u/zoe_writes/follow" data-toast="followed"><input type="hidden" name="_token" value="${TOKEN}"><button type="submit" id="follow">[ follow ]</button></form>` +
        `<form method="post" action="/u/zoe_writes/unfollow" data-toast="unfollowed" hidden><input type="hidden" name="_token" value="${TOKEN}"><button type="submit" id="unfollow">[ following ]</button></form></div>`;

    it('sends the visible form, shows the other one and counts followers from the answer', async () => {
        mount(PAIR);
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ following: true, followers: 13 }));
        bindSwaps(document, fetch.fetcher);
        need('#follow', HTMLButtonElement).click();
        await flush();
        expect(fetch.calls[0]?.url).toBe('/u/zoe_writes/follow');
        expect(String(fetch.calls[0]?.init.body)).toBe('');
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(need('#follow', HTMLButtonElement).closest('form')?.hidden).toBe(true);
        expect(need('#unfollow', HTMLButtonElement).closest('form')?.hidden).toBe(false);
        expect(document.activeElement?.id).toBe('unfollow');
        expect(need('[data-followers]', HTMLElement).textContent).toBe('13 followers');
        expect(toastText()).toBe('[+] you follow zoe_writes');
    });

    it('keeps the state and says so when it fails, and ignores pairs that point elsewhere', async () => {
        mount(PAIR);
        const fetch = scriptedFetch(() => jsonResponse({ error: 'blocked' }, { status: 403 }));
        bindSwaps(document, fetch.fetcher);
        need('#follow', HTMLButtonElement).click();
        await flush();
        expect(need('#follow', HTMLButtonElement).closest('form')?.hidden).toBe(false);
        expect(toastText()).toBe("[!] that didn't work. try again.");
        mount(PAIR.replace('/u/zoe_writes/follow', '/admin/users/zoe_writes/ban'));
        const other = scriptedFetch();
        bindSwaps(document, other.fetcher);
        const submit = vi.fn((event: Event) => {
            event.preventDefault();
        });
        need('#follow', HTMLButtonElement).closest('form')?.addEventListener('submit', submit);
        need('#follow', HTMLButtonElement).click();
        await flush();
        expect(other.calls).toHaveLength(0);
        expect(submit).toHaveBeenCalledTimes(1);
    });
});
