import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { installCatalog } from '../test/catalog';
import { ManualClock, ManualPage } from '../test/clock';
import { click, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch, type ScriptedFetch } from '../test/fetch';
import { MemoryStorage } from '../test/storage';
import { encodeBase64Url } from './base64url';
import {
    bindTelegramPending,
    bindTelegramWidget,
    bindWidgetLinks,
    LINK_LIFETIME_SECONDS,
    parseLinkState,
    parseWidgetResult,
    rememberWidgetStart,
    takeWidgetStart,
    WIDGET_START_LIFETIME_MS,
    WIDGET_STARTED_KEY,
    type TelegramPending,
    type WidgetEnvironment,
} from './telegram';

const STATE = '/account/telegram/state';
const DEEP_LINK = `https://t.me/doxlandnet_bot?start=lk_${'A'.repeat(43)}`;
const HASH = 'a'.repeat(64);

interface Pending {
    readonly fetch: ScriptedFetch;
    readonly clock: ManualClock;
    readonly page: ManualPage;
    readonly navigated: string[];
    readonly times: number[];
    readonly pending: TelegramPending | null;
}

let active: Pending | null = null;

function pendingMarkup(seconds = '600', url = STATE, status = true): string {
    return (
        `<div data-telegram-pending data-state-url="${url}" data-seconds-left="${seconds}">` +
        '<p>open this link on the device where telegram is installed:</p>' +
        `<code class="share-url" id="tg-deep-link" dir="ltr">${DEEP_LINK}</code>` +
        `<p class="actions"><a href="${DEEP_LINK}" rel="noopener noreferrer">[ open telegram ]</a> <button type="button" data-copy="#tg-deep-link" hidden>[ copy ]</button></p>` +
        '<figure class="qr-box"><pre class="qr">qr</pre></figure>' +
        `${status ? '<p class="status-line" data-telegram-status role="status">the link expires in 10 minutes. this page notices the link by itself.</p>' : ''}` +
        '<p class="hint">without javascript, refresh this page</p></div>'
    );
}

function clockText(): string {
    return need('[data-telegram-countdown]', HTMLElement).textContent;
}

function startPending(html: string = pendingMarkup()): Pending {
    mount(html);
    const fetch = scriptedFetch(() => jsonResponse({ linked: false }));
    const clock = new ManualClock();
    const page = new ManualPage();
    const navigated: string[] = [];
    const times: number[] = [];
    const pending = bindTelegramPending(document, {
        fetcher: (url, init) => (times.push(clock.now()), fetch.fetcher(url, init)),
        clock,
        page,
        navigate: (path) => {
            navigated.push(path);
        },
        origin: location.origin,
    });
    active = { fetch, clock, page, navigated, times, pending };
    return active;
}

function statusText(): string {
    return need('[data-telegram-status]', HTMLElement).textContent;
}

interface Widget {
    readonly env: WidgetEnvironment;
    readonly submitted: HTMLFormElement[];
    readonly cleared: string[];
    readonly storage: MemoryStorage;
    now: number;
    hash: string;
}

function widget(hash: string, storage: MemoryStorage | 'throws' | null = new MemoryStorage()): Widget {
    const state: Widget = {
        submitted: [],
        cleared: [],
        storage: storage instanceof MemoryStorage ? storage : new MemoryStorage(),
        now: 1_793_482_973_000,
        hash,
        env: {
            origin: location.origin,
            hash: () => state.hash,
            clearHash: () => {
                state.cleared.push(state.hash);
                state.hash = '';
            },
            submit: (form) => {
                state.submitted.push(form);
            },
            storage: () => {
                if (storage === 'throws') {
                    throw new DOMException('denied', 'SecurityError');
                }
                return storage === null ? null : state.storage.asStorage();
            },
            now: () => state.now,
        },
    };
    return state;
}

function fragment(payload: string, encode: (bytes: Uint8Array) => string = encodeBase64Url): string {
    return `#tgAuthResult=${encode(new TextEncoder().encode(payload))}`;
}

function standardBase64(bytes: Uint8Array): string {
    return btoa(String.fromCharCode(...bytes));
}

const VALID = `{"id":123456789,"first_name":"Ada","username":"ada_l","photo_url":"https://t.me/i/userpic/320/x.jpg","auth_date":1793482973,"hash":"${HASH}"}`;
const WIDGET_FORM = '<form method="post" action="/account/telegram/widget" data-telegram-widget><input type="hidden" name="_token" value="csrf"><input type="hidden" name="tg_id" value="stale"><input type="hidden" name="tg_last_name" value="stale"><input type="text" name="tg_hash" value="visible"><p class="status-line" data-telegram-widget-status role="status">finishing the telegram login…</p><noscript>no js</noscript></form>';

beforeEach(() => {
    history.replaceState(null, '', '/account/telegram');
});

afterEach(() => {
    active?.pending?.stop();
    active = null;
});

describe('telegram link state', () => {
    it('reads only a boolean linked member', () => {
        expect(parseLinkState({ linked: true })).toBe(true);
        expect(parseLinkState({ linked: false, extra: 1 })).toBe(false);
        for (const value of [null, [], 'true', {}, { linked: 'true' }, { linked: 1 }, { linked: null }, JSON.parse('{"__proto__":{"linked":true}}')]) {
            expect(parseLinkState(value), JSON.stringify(value)).toBeNull();
        }
    });
});

describe('deep-link polling', () => {
    it('refuses hooks it cannot trust and never contacts another origin', async () => {
        for (const html of [pendingMarkup('600', `https://evil.example${STATE}`), pendingMarkup('600', `${STATE}?x=1`), pendingMarkup('600', '/account/telegram'), pendingMarkup('601'), pendingMarkup('-1'), pendingMarkup('abc')]) {
            const h = startPending(html);
            expect(h.pending, html).toBeNull();
            await h.clock.advance(10_000);
            expect(h.fetch.calls).toEqual([]);
        }
        expect(LINK_LIFETIME_SECONDS).toBe(600);
    });

    it('polls every 3 s, slower while hidden, and replaces the page once when linked', async () => {
        const h = startPending();
        expect(statusText()).toBe('waiting for you to press [ link ] in the bot...');
        const clock = need('[data-telegram-countdown]', HTMLElement);
        expect(clock.nextElementSibling).toBe(need('[data-telegram-status]', HTMLElement));
        expect(clock.getAttribute('aria-live')).toBe('off');
        expect(clockText()).toBe('expires in 10:00');
        await h.clock.advance(6000);
        expect(h.times).toEqual([3000, 6000]);
        expect(clockText()).toBe('expires in 9:54');
        h.page.hide();
        await h.clock.advance(20_000);
        expect(h.times).toEqual([3000, 6000, 9000, 24_000]);
        h.fetch.reply(jsonResponse({ linked: true }));
        h.page.show();
        await h.clock.advance(0);
        expect(h.navigated).toEqual(['/account/telegram']);
        expect(statusText()).toBe('linked; loading your telegram settings...');
        await h.clock.advance(60_000);
        expect(h.navigated).toHaveLength(1);
        expect(h.times).toHaveLength(5);
        for (const call of h.fetch.calls) {
            expect(call.url).toBe(STATE);
            expect(call.init).toMatchObject({ mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
        }
    });

    it('stops when the link expires, checks once more and hides the dead link', async () => {
        const h = startPending(pendingMarkup('7'));
        await h.clock.advance(6000);
        expect(h.times).toEqual([3000, 6000]);
        await h.clock.advance(1000);
        expect(h.times).toEqual([3000, 6000, 7000]);
        expect(statusText()).toBe('this link has expired; make a new one below');
        const container = need('[data-telegram-pending]', HTMLElement);
        expect(Array.from(container.children, (child) => [child.tagName.toLowerCase(), (child as HTMLElement).hidden])).toEqual([
            ['p', true],
            ['code', true],
            ['p', true],
            ['figure', true],
            ['p', true],
            ['p', false],
            ['p', true],
        ]);
        await h.clock.advance(60_000);
        expect(h.times).toHaveLength(3);
        expect(h.navigated).toEqual([]);
    });

    it('still notices a link confirmed in the last seconds', async () => {
        const h = startPending(pendingMarkup('4'));
        h.fetch.reply(jsonResponse({ linked: false }), jsonResponse({ linked: true }));
        await h.clock.advance(4000);
        expect(h.times).toEqual([3000, 4000]);
        expect(h.navigated).toEqual(['/account/telegram']);
        expect(h.pending?.state).toBe('linked');
    });

    it('caps polling at ten minutes', async () => {
        const h = startPending(pendingMarkup('600'));
        await h.clock.advance(600_000);
        expect(h.times.at(-1)).toBe(600_000);
        const count = h.times.length;
        await h.clock.advance(60_000);
        expect(h.times).toHaveLength(count);
        expect(h.pending?.state).toBe('expired');
    }, 60_000);

    it('stops on a malformed answer, backs off on errors and creates its own status line', async () => {
        const h = startPending(pendingMarkup('600', STATE, false));
        h.fetch.reply(new Response('', { status: 502 }), jsonResponse({ linked: 'yes' }));
        await h.clock.advance(3000);
        expect(statusText()).toBe('the link state could not be checked; reload this page after you pressed [ link ] in the bot');
        expect(need('[data-telegram-status]', HTMLElement).getAttribute('role')).toBe('status');
        await h.clock.advance(6000);
        expect(h.times).toEqual([3000, 9000]);
        await h.clock.advance(60_000);
        expect(h.times).toHaveLength(2);
        expect(h.pending?.state).toBe('failed');
    });

    it('speaks Turkish on Turkish pages', () => {
        installCatalog('tr');
        startPending(pendingMarkup('65'));
        expect(statusText()).toBe('botta [ bağla ] düğmesine basmanız bekleniyor...');
        expect(clockText()).toBe('1:05 içinde sona eriyor');
    });
});

describe('login widget fragment', () => {
    it('reads url-safe and standard base64 with and without padding', () => {
        const expected = new Map([
            ['id', '123456789'],
            ['first_name', 'Ada'],
            ['username', 'ada_l'],
            ['photo_url', 'https://t.me/i/userpic/320/x.jpg'],
            ['auth_date', '1793482973'],
            ['hash', HASH],
        ]);
        expect(parseWidgetResult(fragment(VALID))).toEqual(expected);
        expect(parseWidgetResult(fragment(VALID, standardBase64))).toEqual(expected);
        const unicode = `{"id":9007199254740992,"first_name":"Şule 😀","auth_date":1,"hash":"${HASH}"}`;
        expect(parseWidgetResult(fragment(unicode, standardBase64))?.get('first_name')).toBe('Şule 😀');
        expect(parseWidgetResult(fragment(unicode))?.get('id')).toBe('9007199254740992');
    });

    it('refuses hostile fragments', () => {
        const encoded = encodeBase64Url(new TextEncoder().encode(VALID));
        const hostile = [
            '',
            '#',
            '#tgAuthResult=',
            `#tgauthresult=${encoded}`,
            `#x&tgAuthResult=${encoded}`,
            `#tgAuthResult=${encoded}&x=1`,
            `#tgAuthResult=${encoded}=`,
            `#tgAuthResult=${encoded.slice(0, -1)}`,
            `#tgAuthResult=${encoded}%3D`,
            `#tgAuthResult=${encoded.replace(/[A-Za-z]/, '-')}+`,
            `#tgAuthResult=${'A'.repeat(2050)}`,
            fragment(VALID.replace('{', '[')),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","nested":{"a":1}}`),
            fragment(`{"id":1.0,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":-1,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":0,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":9007199254740993,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH.toUpperCase()}"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH.slice(1)}"}`),
            fragment(`{"id":123,"auth_date":1}`),
            fragment(`{"id":123,"hash":"${HASH}"}`),
            fragment(`{"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":123,"id":124,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","Bad":"x"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","username":"a b"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","username":"1abc"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","note":"${'x'.repeat(513)}"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}",${Array.from({ length: 8 }, (_, i) => `"f_${'abcdefgh'.charAt(i)}":1`).join(',')}}`),
            fragment(`{"id":true,"auth_date":1,"hash":"${HASH}"}`),
            fragment(`{"id":123,"auth_date":1,"hash":"${HASH}","x":null}`),
            `#tgAuthResult=${encodeBase64Url(new Uint8Array([0x7b, 0xff, 0xfe, 0x7d]))}`,
        ];
        for (const hash of hostile) {
            expect(parseWidgetResult(hash), hash.slice(0, 80)).toBeNull();
        }
    });
});

describe('login widget page', () => {
    it('fills the hidden fields and submits once when this browser started the login', () => {
        mount(WIDGET_FORM);
        const w = widget(fragment(VALID));
        rememberWidgetStart(w.env);
        expect(bindTelegramWidget(document, w.env)).toBe('submitted');
        expect(w.cleared).toHaveLength(1);
        expect(w.submitted).toHaveLength(1);
        const form = need('form', HTMLFormElement);
        const data = new FormData(form);
        expect(data.get('_token')).toBe('csrf');
        expect(data.get('tg_id')).toBe('123456789');
        expect(data.get('tg_username')).toBe('ada_l');
        expect(data.get('tg_auth_date')).toBe('1793482973');
        expect(data.get('tg_hash')).toBe(HASH);
        expect(data.getAll('tg_hash')).toEqual([HASH]);
        expect(data.has('tg_last_name')).toBe(false);
        expect([...data.keys()].filter((key) => key.startsWith('tg_')).sort()).toEqual(['tg_auth_date', 'tg_first_name', 'tg_hash', 'tg_id', 'tg_photo_url', 'tg_username']);
        expect(need('[data-telegram-widget-status]', HTMLElement).textContent).toBe('[*] checking your telegram login...');
        expect(bindTelegramWidget(document, w.env)).toBe('submitted');
        expect(w.submitted).toHaveLength(1);
        expect(w.storage.getItem(WIDGET_STARTED_KEY)).toBeNull();
    });

    it('asks before linking a result it did not ask for', () => {
        mount(WIDGET_FORM);
        const w = widget(fragment(VALID));
        expect(bindTelegramWidget(document, w.env)).toBe('confirm');
        expect(w.submitted).toEqual([]);
        const status = need('[data-telegram-widget-status]', HTMLElement);
        expect(status.textContent).toContain('link the telegram account @ada_l to this doxland account?');
        const button = need('[data-telegram-widget-status] button', HTMLButtonElement);
        click(button);
        click(button);
        expect(w.submitted).toHaveLength(1);
        expect(status.textContent).toBe('[*] checking your telegram login...');
    });

    it('names the account by id when the result has no username', () => {
        mount(WIDGET_FORM);
        const w = widget(fragment(`{"id":42,"auth_date":1793482973,"hash":"${HASH}"}`));
        expect(bindTelegramWidget(document, w.env)).toBe('confirm');
        expect(need('[data-telegram-widget-status]', HTMLElement).textContent).toContain('link the telegram account with the id 42 to this doxland account?');
    });

    it('treats an old, foreign or unreadable start mark as no mark', () => {
        for (const [mark, storage] of [
            [String(1_793_482_973_000 - WIDGET_START_LIFETIME_MS - 1), new MemoryStorage()],
            [String(1_793_482_973_000 + 5000), new MemoryStorage()],
            ['soon', new MemoryStorage()],
            [null, 'throws'],
            [null, null],
        ] as const) {
            mount(WIDGET_FORM);
            const w = widget(fragment(VALID), storage);
            if (mark !== null) {
                w.storage.setItem(WIDGET_STARTED_KEY, mark);
            }
            expect(bindTelegramWidget(document, w.env), String(mark)).toBe('confirm');
            expect(w.submitted).toEqual([]);
        }
        const w = widget('', new MemoryStorage());
        rememberWidgetStart(w.env);
        w.now += WIDGET_START_LIFETIME_MS;
        expect(takeWidgetStart(w.env)).toBe(true);
        expect(takeWidgetStart(w.env)).toBe(false);
    });

    it('shows the failure, clears the fragment and submits nothing for a bad result or a foreign form', () => {
        for (const [hash, form] of [
            ['', WIDGET_FORM],
            ['#tgAuthResult=%%%', WIDGET_FORM],
            [fragment(VALID), WIDGET_FORM.replace('/account/telegram/widget', 'https://evil.example/account/telegram/widget')],
            [fragment(VALID), WIDGET_FORM.replace('method="post"', 'method="get"')],
        ] as const) {
            mount(form);
            const w = widget(hash);
            rememberWidgetStart(w.env);
            expect(bindTelegramWidget(document, w.env)).toBe('invalid');
            expect(w.submitted).toEqual([]);
            expect(w.hash).toBe('');
            expect(need('[data-telegram-widget-status]', HTMLElement).textContent).toBe('[!] the telegram login result is missing or malformed; try again, or link through the bot instead');
        }
    });

    it('places its own notice before the form when the page has none', () => {
        mount('<form method="post" action="/account/telegram/widget" data-telegram-widget></form>');
        const w = widget('#nothing');
        expect(bindTelegramWidget(document, w.env)).toBe('invalid');
        const notice = need('form', HTMLFormElement).previousElementSibling;
        expect(notice?.getAttribute('role')).toBe('alert');
        expect(bindTelegramWidget(document, w.env)).toBe('invalid');
        expect(document.querySelectorAll('[data-telegram-widget-status]')).toHaveLength(1);
    });

    it('does nothing on pages without the widget form', () => {
        mount('<p>account</p>');
        expect(bindTelegramWidget(document, widget(fragment(VALID)).env)).toBeNull();
    });

    it('marks the start when a widget link is followed', () => {
        mount(
            '<a href="https://oauth.telegram.org/auth?bot_id=1&origin=x&return_to=y" rel="noopener noreferrer">[ link with telegram login ]</a>' +
                '<a href="/account/telegram/start" data-telegram-widget-link>[ marked ]</a>' +
                '<a href="https://oauth.telegram.org.evil.example/auth?x">[ not ours ]</a><a href="https://t.me/doxlandnet">[ channel ]</a>',
        );
        const w = widget('');
        expect(bindWidgetLinks(document, w.env)).toBe(2);
        const links = Array.from(document.querySelectorAll('a'));
        for (const link of links) {
            link.addEventListener('click', (event) => {
                event.preventDefault();
            });
        }
        click(links[2] as HTMLAnchorElement);
        click(links[3] as HTMLAnchorElement);
        expect(w.storage.getItem(WIDGET_STARTED_KEY)).toBeNull();
        click(links[0] as HTMLAnchorElement);
        expect(w.storage.getItem(WIDGET_STARTED_KEY)).toBe(String(w.now));
        w.storage.removeItem(WIDGET_STARTED_KEY);
        click(links[1] as HTMLAnchorElement);
        expect(w.storage.getItem(WIDGET_STARTED_KEY)).toBe(String(w.now));
    });
});
