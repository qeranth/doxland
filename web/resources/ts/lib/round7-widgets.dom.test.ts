import { describe, expect, it, vi } from 'vitest';

import { instantAnimations } from '../test/animation';
import { flush, mount, need } from '../test/dom';
import { ManualClock } from '../test/clock';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { readCrew, stateText } from './crew-client';
import { handOverArt, receiveArt, validArt, ART, READY } from './handover';
import { parseVaultIsland } from './keyring-readback';
import { bindLive, readDelta } from './live';
import { markedNodes, renderThread } from './messages-page';
import { gridVariant, parsePhotoIsland, slotVariant } from './photo-island';
import { bindScrollCues, markOverflow } from './scroll-cue';
import { applyPreview, bindStylePreview, styleClasses } from './style-preview';

const page = { visible: () => true, onReturn: () => () => undefined };

describe('the live feed poll', () => {
    it('counts only events after the page sequence and refuses malformed answers', () => {
        expect(readDelta({ seq: 12, items: [{ seq: 11 }, { seq: 12 }] }, 10)).toEqual({ seq: 12, fresh: 2 });
        expect(readDelta({ seq: 12, items: [{ seq: 9 }, { seq: 12 }] }, 10)).toEqual({ seq: 12, fresh: 1 });
        expect(readDelta({ seq: 9, items: [] }, 10)).toBeNull();
        expect(readDelta({ seq: 12, items: [{ seq: 13 }] }, 10)).toBeNull();
        expect(readDelta({ seq: 12, items: Array.from({ length: 51 }, () => ({ seq: 11 })) }, 10)).toBeNull();
        expect(readDelta({ items: [] }, 10)).toBeNull();
    });

    it('shows one button with the number of new events and reloads the first page when pressed', async () => {
        const restore = instantAnimations();
        history.replaceState(null, '', '/live');
        mount('<section data-live data-seq="40"><ol class="plist"><li>one</li></ol></section>');
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ seq: 41, items: [{ seq: 41 }] }), jsonResponse({ seq: 43, items: [{ seq: 42 }, { seq: 43 }] }));
        const clock = new ManualClock();
        const navigate = vi.fn<(path: string) => void>();
        const poller = bindLive(document, { fetcher: fetch.fetcher, clock, page, navigate });
        expect(poller).not.toBeNull();
        const button = need('button.live-new', HTMLButtonElement);
        expect(button.hidden).toBe(true);
        await clock.advance(20_000);
        await flush();
        expect(fetch.calls[0]?.url).toBe('/j/live/after/40');
        expect(button.hidden).toBe(false);
        expect(button.textContent).toContain('1');
        await clock.advance(20_000);
        await flush();
        await flush();
        expect(fetch.calls[1]?.url).toBe('/j/live/after/41');
        expect(button.textContent).toContain('3');
        restore();
        button.click();
        expect(navigate).toHaveBeenCalledWith('/live');
        poller?.stop();
        history.replaceState(null, '', '/live/after/abc');
        expect(bindLive(document, { fetcher: fetch.fetcher, clock, page, navigate })).toBeNull();
    });
});

describe('scroll cues', () => {
    it('marks a box only while its content is wider than the box', () => {
        mount('<div data-scroll-box tabindex="0"><pre>wide</pre></div>');
        const box = need('[data-scroll-box]', HTMLElement);
        let scrollWidth = 400;
        Object.defineProperty(box, 'scrollWidth', { get: () => scrollWidth });
        Object.defineProperty(box, 'clientWidth', { get: () => 300 });
        bindScrollCues(document, null);
        expect(box.hasAttribute('data-overflow')).toBe(true);
        scrollWidth = 300;
        markOverflow(box);
        expect(box.hasAttribute('data-overflow')).toBe(false);
    });
});

describe('the name style preview', () => {
    it('applies only the closed classes a rank may use', () => {
        expect(styleClasses('rich', { colour: 'sky', effect: 'glow' })).toEqual(['nm-col', 'nm-c-sky', 'nm-fx-glow']);
        expect(styleClasses('rich', { colour: 'lemon', effect: 'none' })).toBeNull();
        expect(styleClasses('rich', { colour: null, effect: 'glitch' })).toBeNull();
        expect(styleClasses('elite', { colour: 'nebula', effect: 'shimmer' })).toEqual(['nm-col', 'nm-g-nebula', 'nm-fx-shimmer']);
        expect(styleClasses('elite', { colour: null, effect: 'sparkle' })).toEqual(['nm-r-elite', 'nm-fx-sparkle']);
        expect(styleClasses('elite', { colour: 'red;x', effect: 'none' })).toBeNull();
    });

    it('updates the preview name when a select changes and never sets a style attribute', () => {
        mount(
            '<form><select data-style-preview="colour"><option value="default">default</option><option value="mint">mint</option></select><select data-style-preview="effect"><option value="none">none</option><option value="glitch">glitch</option></select><span class="nm-wrap" data-style-target><a class="nm nm-col nm-c-sky" href="/u/zoe_writes"><bdi>zoe_writes</bdi></a> <span class="rank rank-elite">[elite]</span></span></form>',
        );
        bindStylePreview(document);
        const colour = need('select[data-style-preview="colour"]', HTMLSelectElement);
        const effect = need('select[data-style-preview="effect"]', HTMLSelectElement);
        colour.value = 'mint';
        effect.value = 'glitch';
        colour.dispatchEvent(new Event('change'));
        const name = need('a.nm', HTMLAnchorElement);
        expect([...name.classList]).toEqual(['nm', 'nm-col', 'nm-c-mint', 'nm-fx-glitch']);
        expect(name.dataset['n']).toBe('zoe_writes');
        expect(name.hasAttribute('style')).toBe(false);
        expect(applyPreview(name, 'rich', { colour: 'frost', effect: 'none' })).toBe(false);
    });
});

describe('the ASCII hand-over', () => {
    it('accepts only plain art and talks only to the window it opened, on the same origin', () => {
        expect(validArt('##\n##')).toBe(true);
        expect(validArt('')).toBe(false);
        expect(validArt('a\u202eb')).toBe(false);
        expect(validArt('a\u0000b')).toBe(false);
        const target = { postMessage: vi.fn<(message: unknown, origin: string) => void>() };
        const listeners: ((event: MessageEvent) => void)[] = [];
        const opener = {
            location: { origin: 'https://doxland.test' },
            open: vi.fn(() => target),
            addEventListener: (_type: string, listener: (event: MessageEvent) => void) => listeners.push(listener),
            removeEventListener: vi.fn(),
            setTimeout: vi.fn(),
        } as unknown as Window;
        expect(handOverArt('#\n#', opener)).toBe(true);
        const listener = listeners[0];
        listener?.(new MessageEvent('message', { data: { type: READY }, origin: 'https://evil.test', source: target as unknown as Window }));
        expect(target.postMessage).not.toHaveBeenCalled();
        listener?.(new MessageEvent('message', { data: { type: READY }, origin: 'https://doxland.test', source: target as unknown as Window }));
        expect(target.postMessage).toHaveBeenCalledWith({ type: ART, text: '#\n#' }, 'https://doxland.test');
    });

    it('fills the new paste from its opener only', () => {
        mount('<textarea id="content"></textarea>');
        const area = need('#content', HTMLTextAreaElement);
        const parent = { postMessage: vi.fn() };
        const listeners: ((event: MessageEvent) => void)[] = [];
        const self = {
            opener: parent,
            location: { origin: 'https://doxland.test', pathname: '/new' },
            addEventListener: (_type: string, listener: (event: MessageEvent) => void) => listeners.push(listener),
            removeEventListener: vi.fn(),
            setTimeout: vi.fn(),
        } as unknown as Window;
        expect(receiveArt(area, self)).toBe(true);
        expect(parent.postMessage).toHaveBeenCalledWith({ type: READY }, 'https://doxland.test');
        listeners[0]?.(new MessageEvent('message', { data: { type: ART, text: 'x' }, origin: 'https://doxland.test', source: {} as Window }));
        expect(area.value).toBe('');
        listeners[0]?.(new MessageEvent('message', { data: { type: ART, text: '/\\_/\\' }, origin: 'https://doxland.test', source: parent as unknown as Window }));
        expect(area.value).toBe('/\\_/\\\n');
        expect(receiveArt(area, { ...self, opener: null } as unknown as Window)).toBe(false);
    });
});

describe('islands of round 7', () => {
    it('reads the vault island strictly', () => {
        const root = 'A'.repeat(43);
        expect(parseVaultIsland({ root, entry: null, version: 0, paste: 'abcdefABCDEF' })).toEqual({ root, entry: null, version: 0, paste: 'abcdefABCDEF' });
        expect(parseVaultIsland({ root, entry: 'B'.repeat(842), version: 3, paste: 'abcdefABCDEF' })?.version).toBe(3);
        expect(parseVaultIsland({ root, entry: 'short', version: 0, paste: 'abcdefABCDEF' })).toBeNull();
        expect(parseVaultIsland({ root, entry: null, version: -1, paste: 'abcdefABCDEF' })).toBeNull();
        expect(parseVaultIsland({ root, entry: null, version: 0, paste: '../x' })).toBeNull();
    });

    it('reads the photo island of both worlds and refuses anything outside its shape', () => {
        const cap = 'C'.repeat(72);
        const att = 'a'.repeat(32);
        expect(parsePhotoIsland({ world: 'e2e', manifest: 'RFhNMQ', slots: [{ att, position: 0, variants: { display: { cap, len: 5000 }, thumb: { cap, len: 4219 } } }] })?.world).toBe('e2e');
        expect(parsePhotoIsland({ world: 'e2e', manifest: null, slots: [{ att, position: 0, variants: { thumb: { cap, len: 4219 } } }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'e2e', manifest: null, slots: [{ att, position: 0, variants: { display: { cap: 'x', len: 1 } } }] })).toBeNull();
        const variants = ['thumb', 'display'].map((name) => ({ name, width: 800, height: 600, url: `/i/${'S'.repeat(22)}/${name}` }));
        expect(parsePhotoIsland({ world: 'public', items: [{ att, position: 1, width: 800, height: 600, caption: '', state: 'public', variants }] })?.world).toBe('public');
        expect(parsePhotoIsland({ world: 'public', items: [{ att, position: 1, width: 800, height: 600, caption: '', state: 'hidden', variants }] })).toBeNull();
        expect(parsePhotoIsland({ world: 'other' })).toBeNull();
    });

    it('chooses grid variants from the tile width and the pixel ratio only', () => {
        expect(gridVariant(120, 2)).toBe('thumb');
        expect(gridVariant(180, 2)).toBe('medium');
        expect(gridVariant(180, 1)).toBe('thumb');
        expect(gridVariant(358, 2.75)).toBe('display');
        expect(gridVariant(358, 5)).toBe('display');
        expect(slotVariant({ att: 'a'.repeat(32), position: 0, variants: { display: { cap: 'c'.repeat(72), len: 1 } } }, 'thumb')).toBe('display');
    });

    it('reads the crew hook and names each crew key state', () => {
        mount('<section data-crew data-tag="ink" data-id="0b0e7b3c-5d1f-4a7e-9c2d-3f4e5a6b7c8d" data-role="member" data-rotation-due="1"></section>');
        expect(readCrew(document)).toEqual({ tag: 'ink', id: '0b0e7b3c-5d1f-4a7e-9c2d-3f4e5a6b7c8d', role: 'member', rotationDue: true });
        mount('<section data-crew data-tag="INK" data-id="x" data-role="member"></section>');
        expect(readCrew(document)).toBeNull();
        expect(stateText('ok')).toBeNull();
        expect(stateText('failed')).toBe("the crew's key records could not be verified.");
    });
});

describe('message rendering', () => {
    it('renders text with markers for invisible and direction characters, never as markup', () => {
        const nodes = markedNodes('hi <b>x</b>\u202e!');
        const holder = document.createElement('p');
        holder.append(...nodes);
        expect(holder.querySelector('b')).toBeNull();
        expect(holder.textContent).toBe('hi <b>x</b>[U+202E]!');
        expect(holder.querySelector('.t-cc')?.textContent).toBe('[U+202E]');
    });

    it('groups messages by author within five minutes and marks unreadable ones', () => {
        mount('<h1 data-dm-name><span class="nm-wrap"><a class="nm nm-fx-glitch" href="/u/zoe">zoe</a></span></h1><ol data-dm-thread></ol>');
        const list = need('[data-dm-thread]', HTMLElement);
        const base = Date.UTC(2026, 10, 8, 10, 0);
        renderThread(
            list,
            [
                { id: 'a'.repeat(32), mine: false, seq: 1, sentAt: base, minute: base / 1000, text: 'one', photoSet: null, state: 'received', clientId: null },
                { id: 'b'.repeat(32), mine: false, seq: 2, sentAt: base + 60_000, minute: (base + 60_000) / 1000, text: 'two', photoSet: null, state: 'received', clientId: null },
                { id: 'c'.repeat(32), mine: true, seq: 3, sentAt: base + 120_000, minute: (base + 120_000) / 1000, text: 'mine', photoSet: null, state: 'sent', clientId: null },
                { id: 'd'.repeat(32), mine: false, seq: 4, sentAt: base + 180_000, minute: null, text: null, photoSet: null, state: 'unreadable', clientId: null },
            ],
            { name: need('[data-dm-name] .nm-wrap', HTMLElement) },
        );
        const items = list.querySelectorAll('li.dm-msg');
        expect(items).toHaveLength(4);
        expect(items[0]?.querySelector('.dm-head .nm-still')).not.toBeNull();
        expect(items[1]?.querySelector('.dm-head')).toBeNull();
        expect(items[2]?.hasAttribute('data-mine')).toBe(true);
        expect(items[2]?.querySelector('.dm-state')?.textContent).toBe('sent');
        expect(items[3]?.querySelector('.dm-text')?.textContent).toBe('this message could not be read');
        expect(list.querySelectorAll('li.dm-day')).toHaveLength(1);
    });
});
