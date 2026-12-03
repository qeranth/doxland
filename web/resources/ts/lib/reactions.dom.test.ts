import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { instantAnimations } from '../test/animation';
import { flush, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch } from '../test/fetch';
import { bindReactions, parseReactionState, toggled } from './reactions';

const TOKEN = 'csrf-token-value-0123456789';
const URL_PASTE = '/p/Ab3dE5gH9jK1/react';
const NAMES: Readonly<Record<string, readonly [string, string]>> = { plus: ['+1', 'agree'], lol: ['lol', 'funny'], heart: ['<3', 'love it'], wow: ['wow', 'wow'] };

function button(code: string, count: number, pressed: boolean): string {
    const [glyph, name] = NAMES[code] ?? ['?', '?'];
    const safeGlyph = glyph.replace('<', '&lt;');
    return (
        `<form method="post" action="${URL_PASTE}"><input type="hidden" name="_token" value="${TOKEN}"><input type="hidden" name="reaction" value="${code}"><input type="hidden" name="on" value="${pressed ? '0' : '1'}">` +
        `<button type="submit" class="chip" data-reaction="${code}" data-glyph="${safeGlyph}" data-name="${name}" data-count="${String(count)}" aria-pressed="${pressed ? 'true' : 'false'}" title="${name}, ${String(count)}" aria-label="${name}, ${String(count)}"><bdi>${safeGlyph}</bdi> <span data-n>${String(count)}</span></button></form>`
    );
}

function bar(can = true): string {
    return (
        `<meta name="csrf-token" content="${TOKEN}"><div id="toasts" role="status"></div>` +
        `<div class="reactions" data-reactions data-react-url="${URL_PASTE}" data-target="paste:Ab3dE5gH9jK1" data-can="${can ? '1' : '0'}">` +
        button('plus', 3, false) +
        button('heart', 2, true) +
        '<details class="picker"><summary>[ + ]</summary><div class="picker-list">' +
        button('plus', 3, false) +
        button('lol', 0, false) +
        button('heart', 2, true) +
        button('wow', 0, false) +
        '</div></details></div>'
    );
}

function shown(node: Node): string {
    return Array.from(node.childNodes, (child) => (child instanceof Element ? (child.hasAttribute('aria-hidden') || child.classList.contains('ink-flash') ? '' : shown(child)) : (child.textContent ?? ''))).join('');
}

function chips(): string[] {
    return Array.from(document.querySelectorAll('[data-reactions] > form button[data-reaction]'), (node) => `${shown(node)}|${node.getAttribute('aria-pressed') ?? ''}`);
}

function chip(code: string): HTMLButtonElement {
    return need(`[data-reactions] > form button[data-reaction=${code}]`, HTMLButtonElement);
}

let restore: () => void = () => undefined;

beforeEach(() => {
    restore = instantAnimations();
});

afterEach(() => {
    restore();
});

describe('reaction state', () => {
    it('reads only known codes with real counts', () => {
        expect(parseReactionState({ counts: { plus: 3, lol: 0 }, mine: ['plus'] })).toEqual({ counts: new Map([['plus', 3]]), mine: new Set(['plus']) });
        for (const bad of [null, { counts: [], mine: [] }, { counts: { boom: 1 }, mine: [] }, { counts: { plus: -1 }, mine: [] }, { counts: { plus: 1.5 }, mine: [] }, { counts: {}, mine: ['evil'] }, { counts: {}, mine: 'plus' }]) {
            expect(parseReactionState(bad), JSON.stringify(bad)).toBeNull();
        }
        const state = { counts: new Map([['plus', 1] as const]), mine: new Set(['plus'] as const) };
        expect(toggled(state, 'plus')).toEqual({ counts: new Map(), mine: new Set() });
        expect(toggled(toggled(state, 'plus'), 'plus')).toEqual(state);
    });
});

describe('reaction bars', () => {
    it('updates at once, posts the reaction, and takes the counts the server answers', async () => {
        mount(bar());
        const fetch = scriptedFetch();
        fetch.reply(jsonResponse({ counts: { plus: 5, heart: 2 }, mine: ['plus', 'heart'] }));
        bindReactions(document, fetch.fetcher);
        chip('plus').click();
        expect(chips()).toEqual(['+1 4|true', '<3 2|true']);
        expect(chip('plus').getAttribute('aria-label')).toBe('agree, 4');
        expect(chip('plus').dataset['tipText']).toBe('agree, 4');
        await flush();
        expect(String(fetch.calls[0]?.init.body)).toBe(`reaction=plus&on=1`);
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(fetch.calls[0]?.url).toBe(URL_PASTE);
        expect(new Headers(fetch.calls[0]?.init.headers).get('accept')).toBe('application/json');
        expect(chips()).toEqual(['+1 5|true', '<3 2|true']);
        expect(need('form input[name=on]', HTMLInputElement).value).toBe('0');
    });

    it('adds a chip in table order from the picker and removes one that reaches zero', async () => {
        mount(bar());
        const fetch = scriptedFetch(() => new Response(null, { status: 303 }));
        bindReactions(document, fetch.fetcher);
        const picker = need('details.picker', HTMLDetailsElement);
        picker.open = true;
        need('details.picker button[data-reaction=lol]', HTMLButtonElement).click();
        await flush();
        expect(picker.open).toBe(false);
        expect(chips()).toEqual(['+1 3|false', 'lol 1|true', '<3 2|true']);
        expect(document.activeElement).toBe(chip('lol'));
        expect(need('details.picker button[data-reaction=lol]', HTMLButtonElement).getAttribute('aria-pressed')).toBe('true');
        await flush();
        chip('heart').click();
        expect(chips()).toEqual(['+1 3|false', 'lol 1|true', '<3 1|false']);
        await flush();
        need('details.picker button[data-reaction=wow]', HTMLButtonElement).click();
        expect(chips()).toEqual(['+1 3|false', 'lol 1|true', '<3 1|false', 'wow 1|true']);
        await flush();
        expect(document.querySelector('[data-reactions] > form + details')).not.toBeNull();
    });

    it('puts everything back and says so when the request fails, and ignores clicks meanwhile', async () => {
        mount(bar());
        const fetch = scriptedFetch(() => jsonResponse({ error: 'blocked' }, { status: 403 }));
        bindReactions(document, fetch.fetcher);
        const before = chips();
        chip('heart').click();
        chip('plus').click();
        expect(fetch.calls).toHaveLength(1);
        await flush();
        expect(chips()).toEqual(before);
        expect(need('#toasts .toast-text', HTMLElement).textContent).toBe("[!] that didn't work. try again.");
        const offline = scriptedFetch(() => new TypeError('offline'));
        mount(bar());
        bindReactions(document, offline.fetcher);
        chip('plus').click();
        await flush();
        expect(chips()).toEqual(['+1 3|false', '<3 2|true']);
    });

    it('leaves bars alone that the viewer cannot use or that point elsewhere', () => {
        mount(bar(false));
        const fetch = scriptedFetch();
        bindReactions(document, fetch.fetcher);
        const event = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: chip('plus') });
        chip('plus').form?.dispatchEvent(event);
        expect(event.defaultPrevented).toBe(false);
        mount(bar().replace(`data-react-url="${URL_PASTE}"`, 'data-react-url="https://evil.example/p/Ab3dE5gH9jK1/react"'));
        bindReactions(document, fetch.fetcher);
        const other = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: chip('plus') });
        chip('plus').form?.dispatchEvent(other);
        expect(other.defaultPrevented).toBe(false);
        expect(fetch.calls).toHaveLength(0);
    });

    it('closes the picker on Escape and on a click outside', async () => {
        mount(`${bar()}<p id="away">away</p>`);
        bindReactions(document, scriptedFetch().fetcher);
        const picker = need('details.picker', HTMLDetailsElement);
        picker.open = true;
        need('details.picker button[data-reaction=wow]', HTMLButtonElement).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        await flush();
        expect(picker.open).toBe(false);
        expect(document.activeElement).toBe(need('details.picker summary', HTMLElement));
        picker.open = true;
        need('#away', HTMLElement).click();
        await flush();
        expect(picker.open).toBe(false);
    });
});
