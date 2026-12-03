import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { instantAnimations } from '../test/animation';
import { ManualClock, ManualPage } from '../test/clock';
import { flush, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { bindInboxCount, readUnread, renderAllUnread, renderUnread } from './inbox';

let restore: () => void = () => undefined;

beforeEach(() => {
    restore = instantAnimations();
});

afterEach(() => {
    restore();
});

const HEADER = '<a href="/inbox" id="link">[ inbox <span data-inbox-count data-count-url="/inbox/count" hidden></span> ]</a>';

describe('inbox count', () => {
    it('reads only the exact answer', () => {
        expect(readUnread({ unread: 3 })).toBe(3);
        expect(readUnread({ unread: 0 })).toBe(0);
        for (const bad of [null, [], { unread: -1 }, { unread: 1.5 }, { unread: '3' }, { unread: 3, extra: 1 }]) {
            expect(readUnread(bad), JSON.stringify(bad)).toBeNull();
        }
    });

    it('hides zero, caps at 99+ and names the link', async () => {
        mount(HEADER);
        const node = need('[data-inbox-count]', HTMLElement);
        renderUnread(node, 3);
        expect(node.hidden).toBe(false);
        expect(node.textContent).toBe('3');
        expect(need('#link', HTMLAnchorElement).getAttribute('aria-label')).toBe('inbox, 3 unread');
        renderUnread(node, 1204);
        expect(node.querySelector('[aria-hidden]')?.textContent).toBe('3');
        await flush();
        expect(node.textContent).toBe('99+');
        renderUnread(node, 0);
        expect(node.hidden).toBe(true);
        expect(need('#link', HTMLAnchorElement).hasAttribute('aria-label')).toBe(false);
    });

    it('polls every minute while visible, pauses while hidden and catches up on return', async () => {
        mount(HEADER);
        const fetch = scriptedFetch();
        const clock = new ManualClock();
        const page = new ManualPage();
        expect(bindInboxCount(document, fetch.fetcher, clock, page)).toBe(true);
        fetch.reply(jsonResponse({ unread: 2 }));
        await clock.advance(59_999);
        expect(fetch.calls).toHaveLength(0);
        await clock.advance(1);
        expect(fetch.calls).toHaveLength(1);
        expect(fetch.calls[0]?.url).toBe('/inbox/count');
        expect(fetch.calls[0]?.init.credentials).toBe('same-origin');
        expect(need('[data-inbox-count]', HTMLElement).textContent).toBe('2');
        page.hide();
        await clock.advance(180_000);
        expect(fetch.calls).toHaveLength(1);
        fetch.reply(jsonResponse({ unread: 5 }));
        page.show();
        await clock.advance(0);
        expect(fetch.calls).toHaveLength(2);
        await flush();
        expect(need('[data-inbox-count]', HTMLElement).textContent).toBe('5');
    });

    it('updates every count on the page and names the account summary', async () => {
        mount(`${HEADER}<details class="menu menu-me"><summary>[ me <span class="inbox-n me-n" data-inbox-count aria-hidden="true" hidden></span> v ]</summary><ul class="menu-list"><li class="menu-inbox"><a href="/inbox" id="item">inbox<span class="inbox-n" data-inbox-count hidden></span></a></li></ul></details>`);
        renderAllUnread(document, 4);
        await flush();
        expect(Array.from(document.querySelectorAll('[data-inbox-count]'), (node) => node.textContent)).toEqual(['4', '4', '4']);
        expect(need('details summary', HTMLElement).getAttribute('aria-label')).toBe('my account, 4 unread');
        expect(need('#item', HTMLAnchorElement).hasAttribute('aria-label')).toBe(false);
        renderAllUnread(document, 0);
        expect(need('details summary', HTMLElement).hasAttribute('aria-label')).toBe(false);
        expect(Array.from(document.querySelectorAll('[data-inbox-count]')).every((node) => node instanceof HTMLElement && node.hidden)).toBe(true);
    });

    it('stops after three failures in a row and at once when signed out', async () => {
        mount(HEADER);
        const fetch = scriptedFetch(() => jsonResponse('broken', { status: 500 }));
        const clock = new ManualClock();
        bindInboxCount(document, fetch.fetcher, clock, new ManualPage());
        await clock.advance(10 * 60_000);
        expect(fetch.calls).toHaveLength(3);
        mount(HEADER);
        const gone = scriptedFetch(() => new Response(null, { status: 401 }));
        const second = new ManualClock();
        bindInboxCount(document, gone.fetcher, second, new ManualPage());
        await second.advance(10 * 60_000);
        expect(gone.calls).toHaveLength(1);
    });

    it('refuses a count address that is not the inbox route', () => {
        mount('<span data-inbox-count data-count-url="https://evil.example/inbox/count"></span>');
        expect(bindInboxCount(document, scriptedFetch().fetcher, new ManualClock(), new ManualPage())).toBe(false);
        mount('<span data-inbox-count data-count-url="/inbox/count?x=1"></span>');
        expect(bindInboxCount(document, scriptedFetch().fetcher, new ManualClock(), new ManualPage())).toBe(false);
    });
});
