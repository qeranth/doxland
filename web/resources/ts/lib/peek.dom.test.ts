import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { createPeeker, metaLine, parsePeek } from './peek';

const ID = 'Ab3dE5gH9jK1';
const BODY = { id: ID, title: 'grocery list', author: 'zoe_writes', rank: 'elite', at: '2026-11-04T10:00:00Z', lines: 4, head: ['eggs', 'bread', 'olive oil', 'tomatoes'] };

beforeEach(() => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
    mount(`<ol class="plist"><li><a href="/p/${ID}" data-peek="${ID}" id="link">grocery list</a></li><li><a href="/p/zzzzzzzzzzzz" data-peek="zzzzzzzzzzzz" id="gone">gone</a></li><li><a href="/p/x" data-peek="../../x" id="bad">bad</a></li></ol><p id="away">away</p>`);
});

afterEach(() => {
    vi.useRealTimers();
});

describe('hover previews', () => {
    it('reads only the exact preview shape', () => {
        expect(parsePeek(BODY, ID)?.head).toEqual(BODY.head);
        expect(parsePeek({ ...BODY, author: null, rank: null }, ID)?.author).toBeNull();
        for (const bad of [
            { ...BODY, id: 'zzzzzzzzzzzz' },
            { ...BODY, extra: 1 },
            { ...BODY, title: 7 },
            { ...BODY, author: 'not a name' },
            { ...BODY, rank: 'god' },
            { ...BODY, at: 'yesterday' },
            { ...BODY, lines: -1 },
            { ...BODY, head: ['a', 'b', 'c', 'd', 'e', 'f', 'g'] },
            { ...BODY, head: ['x'.repeat(81)] },
            { ...BODY, head: [1] },
            null,
        ]) {
            expect(parsePeek(bad, ID), JSON.stringify(bad)).toBeNull();
        }
        expect(metaLine({ author: null, rank: null, at: new Date('2026-11-04T10:00:00Z'), lines: 1 }, new Date('2026-11-04T12:00:00Z'))).toBe('anonymous · 2 hours ago · 1 line');
        expect(metaLine({ author: 'zoe_writes', rank: 'elite', at: new Date('2026-11-04T10:00:00Z'), lines: 4 }, new Date('2026-11-04T12:00:00Z'))).toBe('zoe_writes [elite] · 2 hours ago · 4 lines');
    });

    it('fetches once without credentials after 400 ms of hover and shows the card as text', async () => {
        vi.useFakeTimers();
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ ...BODY, head: ['<img src=x onerror=alert(1)>', 'bread'] }));
        createPeeker(document, fetch.fetcher);
        const link = need('#link', HTMLAnchorElement);
        link.dispatchEvent(new PointerEvent('pointerover', { bubbles: true, pointerType: 'mouse' }));
        vi.advanceTimersByTime(399);
        expect(fetch.calls).toHaveLength(0);
        vi.advanceTimersByTime(1);
        await vi.waitFor(() => {
            expect(document.querySelector('div.peek')).not.toBeNull();
        });
        expect(fetch.calls[0]?.url).toBe(`/j/peek/${ID}`);
        expect(fetch.calls[0]?.init.credentials).toBe('omit');
        expect(fetch.calls[0]?.init.cache).toBe('no-store');
        const card = need('div.peek', HTMLElement);
        expect(card.querySelector('img')).toBeNull();
        expect(need('pre.peek-head', HTMLElement).textContent).toBe('<img src=x onerror=alert(1)>\nbread');
        expect(link.getAttribute('aria-describedby')).toBe('doxland-peek');
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        expect(document.querySelector('div.peek')).toBeNull();
        expect(link.hasAttribute('aria-describedby')).toBe(false);
    });

    it('shows nothing for a paste that left the lists and keeps at most 50 answers', async () => {
        const fetch = scriptedFetch(() => new Response(null, { status: 404 }));
        const peeker = createPeeker(document, fetch.fetcher);
        await peeker.show(need('#gone', HTMLAnchorElement));
        await peeker.show(need('#gone', HTMLAnchorElement));
        expect(document.querySelector('div.peek')).toBeNull();
        expect(fetch.calls).toHaveLength(1);
        await peeker.show(need('#bad', HTMLAnchorElement));
        expect(fetch.calls).toHaveLength(1);
        const many = scriptedFetch(() => jsonResponse({ ...BODY, id: 'xxxxxxxxxxxx' }));
        const second = createPeeker(document, many.fetcher);
        const links: HTMLAnchorElement[] = [];
        for (let i = 0; i < 52; i += 1) {
            const id = `p${String(i).padStart(11, '0')}`;
            const anchor = document.createElement('a');
            anchor.dataset['peek'] = id;
            document.body.append(anchor);
            links.push(anchor);
            await second.show(anchor);
        }
        await second.show(links[51] as HTMLAnchorElement);
        expect(many.calls).toHaveLength(52);
        await second.show(links[0] as HTMLAnchorElement);
        expect(many.calls).toHaveLength(53);
    });

    it('stays off for touch and coarse pointers', () => {
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        vi.useFakeTimers();
        const fetch = scriptedFetch();
        createPeeker(document, fetch.fetcher);
        need('#link', HTMLAnchorElement).dispatchEvent(new PointerEvent('pointerover', { bubbles: true, pointerType: 'mouse' }));
        vi.advanceTimersByTime(1000);
        expect(fetch.calls).toHaveLength(0);
    });
});
