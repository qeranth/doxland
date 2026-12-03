import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { instantAnimations } from '../test/animation';
import { click, flush, mount, need } from '../test/dom';
import { bindDisclosures } from './disclose';
import { bindMenus, menuItems, openMenu } from './menu';

const MENUS =
    '<p><a href="/elsewhere" id="outside">outside</a></p>' +
    '<details class="menu" id="one"><summary>[ more v ]</summary><ul class="menu-list">' +
    '<li><a href="/raw/Ab3dE5gH9jK1">raw text</a></li><li><form><button type="submit" class="linkish">save</button></form></li><li hidden><a href="/x">hidden</a></li>' +
    '<li class="sep" role="separator"></li><li><a class="danger" href="/p/Ab3dE5gH9jK1/delete">delete</a></li></ul></details>' +
    '<details class="menu" id="two"><summary>[ me v ]</summary><ul class="menu-list"><li><a href="/account">settings</a></li></ul></details>';

function key(target: Element, name: string): KeyboardEvent {
    const event = new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true });
    target.dispatchEvent(event);
    return event;
}

function toggle(menu: HTMLDetailsElement, open: boolean): void {
    menu.open = open;
    menu.dispatchEvent(new Event('toggle'));
}

let restore: () => void = () => undefined;

beforeEach(() => {
    restore = instantAnimations();
    mount(MENUS);
    bindMenus(document);
    bindDisclosures(document);
});

afterEach(() => {
    restore();
});

describe('menus', () => {
    it('reflects the state on the summary and keeps one menu open', async () => {
        const one = need('#one', HTMLDetailsElement);
        const two = need('#two', HTMLDetailsElement);
        expect(need('#one summary', HTMLElement).getAttribute('aria-expanded')).toBe('false');
        expect(need('#one summary', HTMLElement).getAttribute('aria-haspopup')).toBe('true');
        toggle(one, true);
        expect(need('#one summary', HTMLElement).getAttribute('aria-expanded')).toBe('true');
        toggle(two, true);
        expect(need('#one summary', HTMLElement).getAttribute('aria-expanded')).toBe('false');
        await flush();
        expect(one.open).toBe(false);
        expect(need('#one summary', HTMLElement).getAttribute('aria-expanded')).toBe('false');
        expect(two.open).toBe(true);
    });

    it('moves between visible items with the arrows, wraps, and jumps with Home and End', () => {
        const one = need('#one', HTMLDetailsElement);
        expect(menuItems(one).map((item) => item.textContent)).toEqual(['raw text', 'save', 'delete']);
        openMenu(one);
        expect(document.activeElement?.textContent).toBe('raw text');
        key(document.activeElement ?? one, 'ArrowDown');
        expect(document.activeElement?.textContent).toBe('save');
        key(document.activeElement ?? one, 'End');
        expect(document.activeElement?.textContent).toBe('delete');
        key(document.activeElement ?? one, 'ArrowDown');
        expect(document.activeElement?.textContent).toBe('raw text');
        key(document.activeElement ?? one, 'ArrowUp');
        expect(document.activeElement?.textContent).toBe('delete');
        key(document.activeElement ?? one, 'Home');
        expect(document.activeElement?.textContent).toBe('raw text');
    });

    it('opens from the summary with ArrowDown and closes with Escape, returning focus', async () => {
        const one = need('#one', HTMLDetailsElement);
        const summary = need('#one summary', HTMLElement);
        summary.focus();
        expect(key(summary, 'ArrowDown').defaultPrevented).toBe(true);
        expect(one.open).toBe(true);
        const escape = key(document.activeElement ?? one, 'Escape');
        expect(escape.defaultPrevented).toBe(true);
        await flush();
        expect(one.open).toBe(false);
        expect(document.activeElement).toBe(summary);
    });

    it('closes on a click outside and when focus leaves it', async () => {
        const one = need('#one', HTMLDetailsElement);
        toggle(one, true);
        click(need('#one a', HTMLAnchorElement), {});
        expect(one.open).toBe(true);
        click(need('#outside', HTMLAnchorElement));
        await flush();
        expect(one.open).toBe(false);
        toggle(one, true);
        one.dispatchEvent(new FocusEvent('focusout', { relatedTarget: need('#outside', HTMLAnchorElement) }));
        await flush();
        expect(one.open).toBe(false);
    });

    it('opens and closes from a tap on the summary through the disclosure engine', async () => {
        const one = need('#one', HTMLDetailsElement);
        const summary = need('#one summary', HTMLElement);
        const event = click(summary);
        expect(event.defaultPrevented).toBe(true);
        expect(one.open).toBe(true);
        expect(summary.getAttribute('aria-expanded')).toBe('true');
        click(summary);
        expect(summary.getAttribute('aria-expanded')).toBe('false');
        await flush();
        expect(one.open).toBe(false);
    });

    it('flips above the summary and to the inline start only when it would leave the viewport', () => {
        vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('min-width'), media: query }));
        const one = need('#one', HTMLDetailsElement);
        const list = need('#one ul', HTMLElement);
        const summary = need('#one summary', HTMLElement);
        vi.spyOn(summary, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 700, 80, 24));
        vi.spyOn(list, 'getBoundingClientRect').mockReturnValue(new DOMRect(-50, 724, 200, 160));
        vi.stubGlobal('innerHeight', 800);
        toggle(one, true);
        expect(one.classList.contains('menu-up')).toBe(true);
        expect(one.classList.contains('menu-start')).toBe(true);
        toggle(one, false);
        vi.spyOn(list, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 100, 200, 160));
        toggle(one, true);
        expect(one.classList.contains('menu-up')).toBe(false);
        expect(one.classList.contains('menu-start')).toBe(false);
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        vi.spyOn(list, 'getBoundingClientRect').mockReturnValue(new DOMRect(-50, 724, 200, 160));
        toggle(one, false);
        toggle(one, true);
        expect(one.classList.contains('menu-up')).toBe(false);
    });

    it('scrolls a menu that opens past the bottom of the screen into view when it opens, never on resize', async () => {
        vi.stubGlobal('innerHeight', 568);
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        const list = need('#two ul', HTMLElement);
        const scroll = vi.fn();
        list.scrollIntoView = scroll;
        const rect = vi.spyOn(list, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 400, 320, 300));
        click(need('#two summary', HTMLElement));
        await flush();
        expect(scroll).toHaveBeenLastCalledWith({ block: 'nearest', inline: 'nearest', behavior: 'smooth' });
        click(need('#two summary', HTMLElement));
        await flush();
        vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('reduce'), media: query }));
        click(need('#two summary', HTMLElement));
        await flush();
        expect(scroll).toHaveBeenLastCalledWith({ block: 'nearest', inline: 'nearest', behavior: 'auto' });
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        const opened = scroll.mock.calls.length;
        dispatchEvent(new Event('resize'));
        expect(scroll).toHaveBeenCalledTimes(opened);
        click(need('#two summary', HTMLElement));
        await flush();
        rect.mockReturnValue(new DOMRect(0, 100, 320, 300));
        click(need('#two summary', HTMLElement));
        await flush();
        expect(scroll).toHaveBeenCalledTimes(opened);
    });
});
