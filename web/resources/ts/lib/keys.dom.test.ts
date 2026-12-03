import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { messages } from '../test/catalog';
import type { Me } from './islands';
import { ACTIONS, bindKeys, KEYMAP, parseKeymap, SCOPES, type KeyHost } from './keys';
import { actionKey, keysTable, openKeysHelp } from './keys-help';

interface Host extends KeyHost {
    readonly visits: string[];
    readonly terminal: ReturnType<typeof vi.fn>;
    readonly help: ReturnType<typeof vi.fn>;
    readonly previews: HTMLAnchorElement[];
}

function host(me: Me | null = null, shortcuts = true): Host {
    const visits: string[] = [];
    const previews: HTMLAnchorElement[] = [];
    const terminal = vi.fn();
    const help = vi.fn();
    return { me, shortcuts: () => shortcuts, navigate: (path) => visits.push(path), openTerminal: terminal, openHelp: help, preview: (link) => previews.push(link), visits, terminal, help, previews };
}

function press(key: string, init: KeyboardEventInit = {}, target: EventTarget = document.body): KeyboardEvent {
    const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
    target.dispatchEvent(event);
    return event;
}

const ME: Me = { username: 'ayla_dev', rank: 'rich', joined: null, staff: false };
const PASTE =
    '<main><h2 id="paste-title">grocery list</h2><div class="actions"><button type="button" data-copy="#paste-text" id="copy">[ copy ]</button><a href="/p/Ab3dE5gH9jK1/qr" data-share id="share">[ share ]</a>' +
    '<details class="menu"><summary>[ more v ]</summary><ul class="menu-list"><li><a href="/raw/Ab3dE5gH9jK1">raw text</a></li><li><a href="/p/Ab3dE5gH9jK1/edit">edit</a></li><li><a href="/p/Ab3dE5gH9jK1/as/code">show as code</a></li></ul></details></div>' +
    '<div data-reactions data-react-url="/p/Ab3dE5gH9jK1/react" data-can="1"><details class="picker"><summary>[ + ]</summary><form><button data-reaction="plus">+1 0</button></form></details></div>' +
    '<a href="/p/Ab3dE5gH9jK1/next" data-next>[ next paste -> ]</a><textarea id="field"></textarea></main>';
const LIST = '<main><input type="search" id="q"><ol class="plist"><li><a href="/p/aaaaaaaaaaaa" data-peek="aaaaaaaaaaaa">one</a></li><li><a href="/p/bbbbbbbbbbbb" data-peek="bbbbbbbbbbbb">two</a><button type="button" id="inner">x</button></li></ol></main>';

let current: Host = host();

function bindOn(markup: string, h: Host): void {
    mount(markup);
    current = h;
}

beforeAll(() => {
    bindKeys(document, {
        get me() {
            return current.me;
        },
        shortcuts: () => current.shortcuts(),
        navigate: (path) => {
            current.navigate(path);
        },
        openTerminal: () => {
            current.openTerminal();
        },
        openHelp: () => {
            current.openHelp();
        },
        preview: (link) => {
            current.preview(link);
        },
    });
});

beforeEach(() => {
    document.body.replaceChildren();
    current = host();
});

describe('keyboard map', () => {
    it('is valid, binds every action once and names every action in both catalogues', () => {
        const raw: unknown = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../data/keyboard.json'), 'utf8'));
        expect(parseKeymap(raw)).toEqual(KEYMAP);
        expect(KEYMAP.map((binding) => binding.action).sort()).toEqual([...ACTIONS].sort());
        expect(new Set(KEYMAP.map((binding) => binding.action)).size).toBe(ACTIONS.length);
        expect(KEYMAP.every((binding) => (SCOPES as readonly string[]).includes(binding.scope))).toBe(true);
        const seen = new Set<string>();
        for (const binding of KEYMAP) {
            for (const sequence of binding.keys) {
                const id = `${binding.scope}:${sequence.join(' ')}`;
                expect(seen.has(id), id).toBe(false);
                seen.add(id);
            }
        }
        for (const locale of ['en', 'tr'] as const) {
            const catalog = messages(locale);
            for (const action of ACTIONS) {
                expect(typeof catalog[actionKey(action)], `${locale} ${action}`).toBe('string');
            }
        }
        expect(parseKeymap({ version: 2, rows: [] })).toEqual([]);
        expect(parseKeymap({ version: 1, rows: [{ keys: [['g', 'h', 'x']], scope: 'everywhere', action: 'go_home' }, { keys: [['<script>']], scope: 'everywhere', action: 'help' }, { keys: [['?']], scope: 'nowhere', action: 'help' }, { keys: [['?']], scope: 'everywhere', action: 'eval' }] })).toEqual([]);
    });
});

describe('single keys', () => {
    it('opens help, the terminal, search and a new paste', () => {
        const h = host();
        bindOn(LIST, h);
        expect(press('?', { shiftKey: true }).defaultPrevented).toBe(true);
        expect(h.help).toHaveBeenCalledTimes(1);
        press('`');
        press(':');
        expect(h.terminal).toHaveBeenCalledTimes(2);
        press('/');
        expect(document.activeElement?.id).toBe('q');
        press('c', {}, need('#q', HTMLInputElement));
        expect(h.visits).toEqual([]);
        need('#q', HTMLInputElement).blur();
        press('c');
        expect(h.visits).toEqual(['/new']);
    });

    it('never fires in fields, with modifiers, on repeat, while a menu or dialog is open, or when switched off', () => {
        const h = host();
        bindOn(PASTE, h);
        press('c', {}, need('#field', HTMLTextAreaElement));
        press('c', { ctrlKey: true });
        press('c', { altKey: true });
        press('c', { metaKey: true });
        press('c', { repeat: true });
        need('main details.menu', HTMLDetailsElement).open = true;
        press('c');
        need('main details.menu', HTMLDetailsElement).open = false;
        const dialog = document.createElement('dialog');
        dialog.setAttribute('open', '');
        document.body.append(dialog);
        press('c');
        dialog.remove();
        expect(h.visits).toEqual([]);
        const off = host(null, false);
        bindOn(PASTE, off);
        press('c');
        press('?');
        expect(off.visits).toEqual([]);
        expect(off.help).not.toHaveBeenCalled();
    });

    it('follows two-key sequences within 1.5 s and respects who may use them', () => {
        vi.useFakeTimers({ toFake: ['Date'] });
        try {
            const guest = host();
            bindOn(LIST, guest);
            press('g');
            press('h');
            press('g');
            press('i');
            press('g');
            vi.advanceTimersByTime(1600);
            press('t');
            press('g');
            press('m');
            expect(guest.visits).toEqual(['/']);
            const member = host(ME);
            bindOn(LIST, member);
            press('g');
            press('i');
            press('g');
            press('p');
            press('g');
            press('m');
            expect(member.visits).toEqual(['/inbox', '/account/pastes']);
            const staff = host({ ...ME, staff: true });
            bindOn(LIST, staff);
            press('g');
            press('m');
            expect(staff.visits).toEqual(['/admin']);
        } finally {
            vi.useRealTimers();
        }
    });

    it('walks list items, opens them and asks for a preview', () => {
        const h = host();
        bindOn(LIST, h);
        press('j');
        expect(document.activeElement?.textContent).toBe('one');
        press('j');
        expect(document.activeElement?.textContent).toBe('two');
        press('j');
        expect(document.activeElement?.textContent).toBe('two');
        press('p');
        expect(h.previews.map((link) => link.dataset['peek'])).toEqual(['bbbbbbbbbbbb']);
        press('k');
        expect(document.activeElement?.textContent).toBe('one');
        press('o');
        expect(h.visits).toEqual(['/p/aaaaaaaaaaaa']);
        expect(press('Enter').defaultPrevented).toBe(false);
        need('#inner', HTMLButtonElement).focus();
        expect(press('Enter').defaultPrevented).toBe(false);
        expect(h.visits).toEqual(['/p/aaaaaaaaaaaa']);
    });

    it('walks the rows of a paste table and skips the copy of the list the layout hides', () => {
        const h = host();
        bindOn(
            '<style>.archive-items{display:none}</style><main><div class="archive-table"><table class="paste-list"><tbody>' +
                '<tr><td><a href="/p/aaaaaaaaaaaa">row one</a></td><td><a href="/u/ayla">ayla</a></td></tr>' +
                '<tr><td><a href="/p/bbbbbbbbbbbb">row two</a></td></tr></tbody></table></div>' +
                '<div class="archive-items"><ol class="plist"><li><a href="/p/aaaaaaaaaaaa">item one</a></li></ol></div></main>',
            h,
        );
        press('j');
        expect(document.activeElement?.textContent).toBe('row one');
        press('j');
        expect(document.activeElement?.textContent).toBe('row two');
        press('j');
        expect(document.activeElement?.textContent).toBe('row two');
        press('o');
        expect(h.visits).toEqual(['/p/bbbbbbbbbbbb']);
    });

    it('runs the paste page actions on the controls the page offers', () => {
        const h = host(ME);
        bindOn(PASTE, h);
        const copied = vi.fn((event: Event) => {
            event.preventDefault();
        });
        need('#copy', HTMLButtonElement).addEventListener('click', copied);
        const shared = vi.fn((event: Event) => {
            event.preventDefault();
        });
        need('#share', HTMLAnchorElement).addEventListener('click', shared);
        press('y');
        press('s');
        expect(copied).toHaveBeenCalledTimes(1);
        expect(shared).toHaveBeenCalledTimes(1);
        press('n');
        press('r');
        press('e');
        press('.');
        expect(h.visits).toEqual(['/p/Ab3dE5gH9jK1/next', '/raw/Ab3dE5gH9jK1', '/p/Ab3dE5gH9jK1/edit', '/p/Ab3dE5gH9jK1/as/code']);
        press('+', { shiftKey: true });
        expect(need('details.picker', HTMLDetailsElement).open).toBe(true);
        expect(document.activeElement?.getAttribute('data-reaction')).toBe('plus');
        need('details.picker', HTMLDetailsElement).open = false;
        document.body.focus();
        press('m');
        expect(need('main details.menu', HTMLDetailsElement).open).toBe(true);
    });

    it('sends a form from its text area with Ctrl or Meta and Enter, even with shortcuts off', () => {
        const h = host(null, false);
        bindOn('<form><textarea id="area"></textarea><button type="submit" id="send">[ post ]</button></form>', h);
        const clicked = vi.fn((event: Event) => {
            event.preventDefault();
        });
        need('#send', HTMLButtonElement).addEventListener('click', clicked);
        const area = need('#area', HTMLTextAreaElement);
        expect(press('Enter', { ctrlKey: true }, area).defaultPrevented).toBe(true);
        press('Enter', { metaKey: true }, area);
        press('Enter', { ctrlKey: true, shiftKey: true }, area);
        press('Enter', {}, area);
        area.readOnly = true;
        press('Enter', { ctrlKey: true }, area);
        expect(clicked).toHaveBeenCalledTimes(2);
    });
});

describe('keyboard overlay', () => {
    it('lists every shortcut with its words and opens as a dialog that returns focus', () => {
        const staff = { username: 'mod_one', rank: null, joined: null, staff: true };
        const table = keysTable(staff);
        expect(table.querySelectorAll('tr')).toHaveLength(KEYMAP.length);
        expect(table.textContent).toContain('go home');
        const guest = keysTable(null).textContent;
        expect(guest).toContain('go home');
        expect(guest).not.toContain('go to the inbox');
        expect(guest).not.toContain('go to moderation');
        expect(guest).not.toContain('add a reaction');
        const member = keysTable({ ...staff, staff: false }).textContent;
        expect(member).toContain('go to the inbox');
        expect(member).not.toContain('go to moderation');
        expect([...table.querySelectorAll('kbd')].some((node) => node.textContent === 'Ctrl+Enter')).toBe(true);
        mount('<button id="opener">x</button>');
        const showModal = vi.fn(function (this: HTMLDialogElement) {
            this.setAttribute('open', '');
        });
        vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(showModal);
        need('#opener', HTMLButtonElement).focus();
        openKeysHelp(document, null);
        const dialog = need('dialog.keys-help', HTMLDialogElement);
        expect(dialog.getAttribute('aria-labelledby')).toBe('keys-help-title');
        expect(need('#keys-help-title', HTMLElement).textContent).toBe('keyboard shortcuts');
        expect(need('dialog.keys-help a', HTMLAnchorElement).getAttribute('href')).toBe('/keyboard');
        openKeysHelp(document, null);
        expect(document.querySelectorAll('dialog.keys-help')).toHaveLength(1);
        dialog.removeAttribute('open');
        dialog.dispatchEvent(new Event('close'));
        expect(document.activeElement?.id).toBe('opener');
    });
});
