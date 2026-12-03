import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch, type ScriptedFetch } from '../test/fetch';
import { applyBannerFont, isHidden, MASCOT, runHidden, speech, wrapWords } from './eggs';
import { endsWith, watchEggs } from './egg-watch';
import { TITLE_KEY } from './handover';
import type { Me } from './islands';
import { loadPrefs } from './prefs';
import { COMMANDS, HISTORY_KEY, loadHistory, LOCALES, nextPath, openTarget, openTerminal, parseLine, rawUrlEncode, searchPath, storable, type Terminal } from './terminal';

const TOKEN = 'csrf-token-value-0123456789';

interface Run {
    readonly terminal: Terminal;
    readonly fetch: ScriptedFetch;
    readonly visits: string[];
    readonly reloads: number[];
}

function log(): string[] {
    return Array.from(document.querySelectorAll('.term-log .term-out'), (node) => node.textContent);
}

function start(me: Me | null = null): Run {
    const fetch = scriptedFetch();
    const visits: string[] = [];
    const reloads: number[] = [];
    loadPrefs({ theme: 'classic', themes: ['classic', 'green'], shortcuts: true }, fetch.fetcher);
    const terminal = openTerminal({ doc: document, me, fetcher: fetch.fetcher, navigate: (path) => visits.push(path), reload: () => reloads.push(1), random: () => 0 });
    return { terminal, fetch, visits, reloads };
}

beforeEach(() => {
    vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(function (this: HTMLDialogElement) {
        this.setAttribute('open', '');
    });
    vi.spyOn(HTMLDialogElement.prototype, 'close').mockImplementation(function (this: HTMLDialogElement) {
        this.removeAttribute('open');
        this.dispatchEvent(new Event('close'));
    });
    mount(`<meta name="csrf-token" content="${TOKEN}"><header><pre class="banner banner-lg">${'#'.repeat(76)}</pre><p class="tagline">plain text. no frills.</p></header><button id="opener">x</button><div id="toasts"></div>`);
    sessionStorage.clear();
    history.replaceState(null, '', '/');
});

afterEach(() => {
    document.querySelector('dialog.term')?.remove();
});

describe('terminal grammar', () => {
    it('splits at runs of spaces, lowercases the command only and gives quotes no meaning', () => {
        expect(parseLine('  SEARCH  "rain   storm"  ')).toEqual({ command: 'search', args: ['"rain', 'storm"'] });
        expect(parseLine('   ')).toBeNull();
        expect(parseLine('x'.repeat(300))?.command).toHaveLength(200);
    });

    it('never stores lines with secrets and reads stored history defensively', () => {
        expect(storable('open https://doxland.example/p/Ab3dE5gH9jK1#k2=abc')).toBe(false);
        expect(storable('say my password is x')).toBe(false);
        expect(storable('cat TOKEN')).toBe(false);
        expect(storable('search rain')).toBe(true);
        sessionStorage.setItem(HISTORY_KEY, JSON.stringify(['ls', 7, 'open x#k2=y', 'x'.repeat(201), 'theme green']));
        expect(loadHistory()).toEqual(['ls', 'theme green']);
        sessionStorage.setItem(HISTORY_KEY, '{oops');
        expect(loadHistory()).toEqual([]);
    });

    it('opens only paste ids and links of this site', () => {
        expect(openTarget('Ab3dE5gH9jK1', location.origin)).toBe('/p/Ab3dE5gH9jK1');
        expect(openTarget(`${location.origin}/p/Ab3dE5gH9jK1#k2=abc`, location.origin)).toBe('/p/Ab3dE5gH9jK1#k2=abc');
        expect(openTarget('/u/zoe_writes', location.origin)).toBe('/u/zoe_writes');
        for (const bad of ['https://evil.example/p/Ab3dE5gH9jK1', '//evil.example/x', '/\\evil.example/x', 'javascript:alert(1)', 'data:text/html,x', `${location.origin}/search?q=x`, 'Ab3dE5gH9jK', 'p/Ab3dE5gH9jK1', `https://user:pw@${location.host}/x`]) {
            expect(openTarget(bad, location.origin), bad).toBeNull();
        }
    });

    it('normalises searches like the site', () => {
        expect(searchPath(['rain', 'storm'])).toBe('/search/rain%20storm');
        expect(searchPath(['a/b\\c'])).toBe('/search/a%20b%20c');
        expect(searchPath(['it\'s', '(ok)*!'])).toBe('/search/it%27s%20%28ok%29%2A%21');
        expect(searchPath(['‮ab'])).toBe('/search/ab');
        expect(searchPath(['x'])).toBeNull();
        expect(searchPath(['..'])).toBeNull();
        expect(searchPath(['x'.repeat(101)])).toBeNull();
        expect(rawUrlEncode("!'()*")).toBe('%21%27%28%29%2A');
        expect(nextPath('/p/Ab3dE5gH9jK1')).toBe('/p/Ab3dE5gH9jK1/next');
        expect(nextPath('/p/Ab3dE5gH9jK1/as/code')).toBe('/p/Ab3dE5gH9jK1/next');
        expect(nextPath('/browse')).toBe('/random');
        expect(LOCALES).toHaveLength(27);
    });
});

describe('terminal', () => {
    it('opens as a modal dialog, focuses the input, prints only text and returns focus', async () => {
        need('#opener', HTMLButtonElement).focus();
        const { terminal } = start();
        const dialog = need('dialog.term', HTMLDialogElement);
        expect(dialog.hasAttribute('open')).toBe(true);
        expect(document.activeElement).toBe(need('input.term-input', HTMLInputElement));
        expect(need('.term-log', HTMLElement).getAttribute('role')).toBe('log');
        expect(need('input.term-input', HTMLInputElement).maxLength).toBe(200);
        await terminal.run('<img src=x onerror=alert(1)>');
        expect(document.querySelector('.term-log img')).toBeNull();
        expect(log().slice(-2)).toEqual(['> <img src=x onerror=alert(1)>', 'unknown command. type help.']);
        await terminal.run('exit');
        expect(dialog.hasAttribute('open')).toBe(false);
        expect(document.activeElement?.id).toBe('opener');
    });

    it('lists the commands without the hidden ones and explains one', async () => {
        const { terminal } = start();
        await terminal.run('help');
        const lines = log();
        for (const command of COMMANDS) {
            expect(lines.some((line) => line.startsWith(command)), command).toBe(true);
        }
        expect(lines.some((line) => /^(sudo|fortune|say|xyzzy|rm)\b/.test(line))).toBe(false);
        expect(lines.at(-1)).toBe('and a few more you may find.');
        await terminal.run('help cat');
        expect(log().at(-1)).toBe('cat ID · show the first lines of a paste here');
    });

    it('closes before it navigates and hands a new title over once', async () => {
        const { terminal, visits } = start();
        await terminal.run('new my grocery list');
        expect(sessionStorage.getItem(TITLE_KEY)).toBe('my grocery list');
        expect(visits).toEqual(['/new']);
        expect(need('dialog.term', HTMLDialogElement).hasAttribute('open')).toBe(false);
        for (const line of ['next', 'random', 'open Ab3dE5gH9jK1', 'search two words', 'browse best', 'browse']) {
            await terminal.run(line);
        }
        expect(visits).toEqual(['/new', '/random', '/random', '/p/Ab3dE5gH9jK1', '/search/two%20words', '/best', '/browse']);
        await terminal.run('open https://evil.example/');
        expect(log().at(-1)).toBe('that is not a paste id or a doxland link.');
        await terminal.run('browse elsewhere');
        expect(log().at(-1)).toBe('browse [newest, trending, best or following] · go to a list');
        expect(visits).toHaveLength(7);
    });

    it('walks history with the arrows, keeps it per tab without secrets and completes commands', async () => {
        const { terminal } = start();
        await terminal.run('ls');
        await terminal.run('open x#k2=secret');
        await terminal.run('date');
        expect(JSON.parse(sessionStorage.getItem(HISTORY_KEY) ?? '[]')).toEqual(['ls', 'date']);
        const input = need('input.term-input', HTMLInputElement);
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
        expect(input.value).toBe('date');
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true }));
        expect(input.value).toBe('ls');
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
        expect(input.value).toBe('');
        input.value = 'wh';
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
        expect(input.value).toBe('whoami ');
        input.value = 'b';
        input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
        expect(log().at(-1)).toBe('browse  banner');
        await terminal.run('history');
        expect(log().slice(-3)).toEqual(['  1  ls', '  2  date', '  3  history']);
    });

    it('lists the newest pastes and shows the first lines of one, all as text', async () => {
        const { terminal, fetch } = start();
        fetch.reply(jsonResponse({ items: [{ id: 'Ab3dE5gH9jK1', title: '<b>list</b>', author: null, rank: null, at: new Date(Date.now() - 7_200_000).toISOString(), lines: 4 }] }));
        await terminal.run('ls');
        expect(fetch.calls[0]?.url).toBe('/j/recent');
        expect(fetch.calls[0]?.init.redirect).toBe('error');
        expect(fetch.calls[0]?.init.credentials).toBe('same-origin');
        expect(log().at(-1)).toMatch(/^Ab3dE5gH9jK1 {2}<b>list<\/b> +anonymous +2 hours ago$/);
        fetch.reply(jsonResponse({ id: 'Ab3dE5gH9jK1', title: 'list', author: 'zoe_writes', rank: 'elite', at: '2026-11-04T10:00:00Z', lines: 40, head: ['eggs', 'bread'] }));
        await terminal.run('cat Ab3dE5gH9jK1');
        expect(log().slice(-5)).toEqual([':: list', expect.stringMatching(/^zoe_writes \[elite\] · /) as unknown as string, 'eggs', 'bread', '… open it to read the rest (40 lines).']);
        fetch.reply(new Response(null, { status: 404 }));
        await terminal.run('cat zzzzzzzzzzzz');
        expect(log().at(-1)).toBe("that paste can't be shown here. open it instead.");
        await terminal.run('cat ../../admin');
        expect(fetch.calls).toHaveLength(3);
    });

    it('answers whoami and inbox for guests and members', async () => {
        const guest = start();
        await guest.terminal.run('whoami');
        await guest.terminal.run('inbox');
        expect(log().filter((line) => !line.startsWith('> ')).slice(-2)).toEqual(['guest', 'sign in first.']);
        expect(guest.visits).toEqual([]);
        document.querySelector('dialog.term')?.remove();
        const member = start({ username: 'ayla_dev', rank: 'rich', joined: new Date('2026-10-01T00:00:00Z'), staff: false });
        await member.terminal.run('whoami');
        expect(log().at(-1)).toMatch(/^ayla_dev \[rich\] · joined /);
        await member.terminal.run('inbox');
        expect(member.visits).toEqual(['/inbox']);
    });

    it('switches themes and shortcuts through the same forms and refuses premium themes without a rank', async () => {
        const { terminal, fetch } = start();
        await terminal.run('theme');
        expect(log().slice(-2)).toEqual(['* classic', '  green']);
        await terminal.run('theme amber');
        expect(log().at(-1)).toBe('that theme comes with the rich and elite ranks.');
        fetch.reply(new Response(null, { status: 303 }));
        await terminal.run('theme green');
        await flush();
        expect(String(fetch.calls[0]?.init.body)).toBe(`theme=green&return_to=%2F`);
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(document.documentElement.dataset['theme']).toBe('green');
        fetch.reply(new Response(null, { status: 303 }));
        await terminal.run('keys off');
        expect(log().at(-1)).toBe('shortcuts off');
        await terminal.run('keys maybe');
        expect(log().at(-1)).toBe('keys on or off · turn single-key shortcuts on or off');
    });

    it('changes the language through the language form and reloads', async () => {
        const { terminal, fetch, reloads } = start();
        await terminal.run('lang');
        expect(log().filter((line) => /^[a-z]{2,3}(?:-[A-Z]{2})? /.test(line))).toHaveLength(27);
        fetch.reply(new Response(null, { status: 303 }));
        await terminal.run('lang TR');
        expect(String(fetch.calls[0]?.init.body)).toBe(`locale=tr&return_to=%2F`);
        expect(new Headers(fetch.calls[0]?.init.headers).get('X-CSRF-Token')).toBe(TOKEN);
        expect(reloads).toEqual([1]);
    });

    it('prints banners, keeps at most 500 lines and clears', async () => {
        const { terminal } = start();
        await terminal.run('banner dox --font thin');
        expect(log().slice(-3)).toEqual(['|\\  .-. \\ /', '| ) | |  X', "|/  '-' / \\"]);
        await terminal.run('banner x --font figlet');
        expect(log().at(-1)).toBe('block  slab  small  thin');
        await terminal.run(`banner ${'w'.repeat(25)}`);
        expect(log().at(-1)).toBe('at most 24 characters.');
        for (let i = 0; i < 300; i += 1) {
            await terminal.run('date');
        }
        expect(document.querySelectorAll('.term-log > *').length).toBeLessThanOrEqual(500);
        await terminal.run('clear');
        expect(log()).toEqual([]);
    });
});

describe('easter eggs', () => {
    it('answers the hidden commands without any network', async () => {
        const { terminal, fetch } = start();
        for (const line of ['sudo rm -rf /', 'xyzzy', 'rm everything', 'fortune', 'say hello there']) {
            await terminal.run(line);
        }
        expect(fetch.calls).toEqual([]);
        expect(log()).toContain('nice try. this incident will not be reported.');
        expect(log()).toContain('nothing happens.');
        expect(log()).toContain('nothing was deleted. nothing ever is, from here.');
        expect(log()).toContain('plain text outlives every format that was invented to replace it.');
        expect(log()).toContain('| hello there |');
        expect(isHidden('fortune')).toBe(true);
        expect(isHidden('help')).toBe(false);
        expect(runHidden('fortune', [], () => 0.999)).toEqual(['ascii art is patience, one character at a time.']);
    });

    it('wraps speech in a bubble above the mascot', () => {
        expect(wrapWords('aaa bbb ccc', 7)).toEqual(['aaa bbb', 'ccc']);
        expect(wrapWords('x'.repeat(12), 5)).toEqual(['xxxxx', 'xxxxx', 'xx']);
        expect(wrapWords('a b c d e f g', 1, 3)).toEqual(['a', 'b', 'c']);
        const bubble = speech('hi');
        expect(bubble.slice(0, 3)).toEqual(['.----.', '| hi |', "'----'"]);
        expect(bubble.slice(-MASCOT.length)).toEqual(MASCOT.map((row) => `    ${row}`));
        expect(MASCOT).toHaveLength(5);
    });

    it('rewrites the header banner for the konami code and the tagline for the name, for this tab only', async () => {
        const fetch = vi.fn(() => Promise.reject(new Error('no network')));
        vi.stubGlobal('fetch', fetch);
        watchEggs(document);
        const keys = ['ArrowUp', 'ArrowUp', 'ArrowDown', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'ArrowLeft', 'ArrowRight', 'b', 'a'];
        for (const key of keys) {
            document.body.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
        }
        await vi.waitFor(() => {
            expect(need('header pre.banner', HTMLElement).textContent).not.toBe('#'.repeat(76));
        });
        expect(sessionStorage.getItem('doxland:egg:font')).not.toBeNull();
        expect(need('#toasts .toast-text', HTMLElement).textContent).toBe('[+] secret found. +30 lives.');
        for (const key of 'doxland') {
            document.body.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
        }
        await vi.waitFor(() => {
            expect(need('header .tagline', HTMLElement).textContent).toBe("you typed the name. that's the whole secret.");
        });
        expect(fetch).not.toHaveBeenCalled();
        expect(localStorage.length).toBe(0);
        expect(endsWith(['x', 'a', 'b'], ['a', 'b'])).toBe(true);
        expect(endsWith(['b'], ['a', 'b'])).toBe(false);
    });

    it('keeps a banner that would not fit where it is shown', () => {
        mount('<header><pre class="banner banner-sm">' + '#'.repeat(30) + '</pre></header>');
        expect(applyBannerFont(document, 'slab')).toBe(false);
        expect(need('pre.banner', HTMLElement).textContent).toBe('#'.repeat(30));
        expect(applyBannerFont(document, 'thin')).toBe(true);
        expect(need('pre.banner', HTMLElement).dataset['eggOriginal']).toBe('#'.repeat(30));
    });
});
