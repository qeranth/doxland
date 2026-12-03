import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ManualClock, ManualPage, settle } from '../test/clock';
import { click, mount, need } from '../test/dom';
import { jsonResponse, scriptedFetch, type ScriptedFetch } from '../test/fetch';
import { MemoryStorage } from '../test/storage';
import { bindCopyButtons } from './clipboard';
import { bindOrderPage, MAX_STATUS_BYTES, ORDER_STATES, parseOrderStatus, RELOAD_KEY_PREFIX, validStarsLink, validWalletUri, type OrderPage } from './order';

const REF = '7kq2m9xd4hpazr1c';
const STATUS = `/ranks/orders/${REF}/status`;
const WALLET = `ton://transfer/UQBvW8Z5huBkMJYdnfAEM5JqTNkuWX3diqYENkWsIL0XggGG?amount=1250000000&text=dx${REF}`;
const STARS = 'https://t.me/$Xk2vQ9mPzR0aBcD';

interface Harness {
    readonly fetch: ScriptedFetch;
    readonly clock: ManualClock;
    readonly page: ManualPage;
    readonly navigated: string[];
    readonly times: number[];
    readonly order: OrderPage | null;
}

let current: Harness | null = null;

function invoice(state = 'open', confirmations = 0, needed = 19, seen = 0): Record<string, unknown> {
    return { state, confirmations, needed, seen };
}

function body(overrides: Record<string, unknown> = {}): Record<string, unknown> {
    return { state: 'open', seconds_left: 1700, invoice: invoice(), funded_cents: 0, due_cents: 2200, final: false, ...overrides };
}

function markup(options: { state?: string; seconds?: string; url?: string; links?: string } = {}): string {
    const links = options.links ?? `<a data-wallet-link href="${WALLET}">[ open in wallet ]</a>`;
    return (
        `<div data-order data-status-url="${options.url ?? STATUS}" data-state="${options.state ?? 'open'}" data-seconds-left="${options.seconds ?? '1781'}">` +
        '<p>status: <span data-order-status>waiting for payment</span> · <span data-order-countdown>expires at 10:30 UTC</span></p>' +
        '<p class="status-line" data-order-confirmations hidden>0 payments seen</p>' +
        '<section data-order-transfers hidden><h3>payments seen</h3><table><tbody></tbody></table></section>' +
        `<code id="order-amount" dir="ltr">22.000213</code> ${links}</div>`
    );
}

function start(html: string = markup(), storage: MemoryStorage | null = new MemoryStorage()): Harness {
    mount(html);
    const fetch = scriptedFetch(() => jsonResponse(body()));
    const clock = new ManualClock();
    const page = new ManualPage();
    const navigated: string[] = [];
    const times: number[] = [];
    const fetcher = fetch.fetcher;
    const timed = { ...fetch, fetcher: (url: string, init: RequestInit) => (times.push(clock.now()), fetcher(url, init)) };
    const order = bindOrderPage(document, {
        fetcher: timed.fetcher,
        clock,
        page,
        navigate: (path) => {
            navigated.push(path);
        },
        origin: location.origin,
        storage: () => storage?.asStorage() ?? null,
    });
    current = { fetch, clock, page, navigated, times, order };
    return current;
}

function text(selector: string): string {
    return need(selector, HTMLElement).textContent;
}

function hidden(selector: string): boolean {
    return need(selector, HTMLElement).hidden !== false;
}

beforeEach(() => {
    history.replaceState(null, '', `/ranks/orders/${REF}`);
});

afterEach(() => {
    current?.order?.stop();
    current = null;
    vi.useRealTimers();
});

describe('order status JSON', () => {
    it('accepts every state with and without an invoice', () => {
        for (const state of ORDER_STATES) {
            const final = state !== 'open';
            expect(parseOrderStatus(body({ state, final })), state).toMatchObject({ state, final });
            expect(parseOrderStatus(body({ state, final, invoice: null }))?.invoice, state).toBeNull();
        }
        expect(parseOrderStatus(body({ extra: { nested: true } }))).toEqual({ state: 'open', secondsLeft: 1700, invoice: { state: 'open', confirmations: 0, needed: 19, seen: 0 }, fundedCents: 0, dueCents: 2200, final: false });
        expect(parseOrderStatus(body({ funded_cents: Number.MAX_SAFE_INTEGER }))?.fundedCents).toBe(Number.MAX_SAFE_INTEGER);
    });

    it('refuses hostile and inconsistent answers', () => {
        const hostile: unknown[] = [
            null,
            [],
            'open',
            42,
            body({ state: 'paid' }),
            body({ state: 'OPEN' }),
            body({ state: ['open'] }),
            body({ seconds_left: -1 }),
            body({ seconds_left: 1.5 }),
            body({ seconds_left: '60' }),
            body({ seconds_left: 31_622_401 }),
            body({ seconds_left: Number.NaN }),
            body({ funded_cents: -1 }),
            body({ funded_cents: 2 ** 53 }),
            body({ due_cents: 100_000_001 }),
            body({ due_cents: null }),
            body({ final: 'false' }),
            body({ final: 0 }),
            body({ final: true }),
            body({ state: 'expired', final: false }),
            body({ state: 'refunded', final: false }),
            body({ invoice: {} }),
            body({ invoice: [] }),
            body({ invoice: 'open' }),
            body({ invoice: invoice('settled') }),
            body({ invoice: invoice('open', -1) }),
            body({ invoice: invoice('open', 0, 1_000_000_001) }),
            body({ invoice: invoice('open', 0, 19, 10_001) }),
            body({ invoice: invoice('open', 0.5) }),
            body({ invoice: { ...invoice(), seen: undefined } }),
        ];
        const missing = ['state', 'seconds_left', 'invoice', 'funded_cents', 'due_cents', 'final'].map((key) => {
            const copy = body();
            Reflect.deleteProperty(copy, key);
            return copy;
        });
        for (const value of [...hostile, ...missing]) {
            expect(parseOrderStatus(value), JSON.stringify(value)).toBeNull();
        }
        const polluted: unknown = JSON.parse('{"__proto__":{"state":"open"},"seconds_left":1,"invoice":null,"funded_cents":0,"due_cents":0,"final":false}');
        expect(parseOrderStatus(polluted)).toBeNull();
        expect(Object.prototype).not.toHaveProperty('state');
    });
});

describe('payment links', () => {
    it('accepts only the documented wallet schemes and t.me links', () => {
        for (const uri of [
            WALLET,
            'bitcoin:bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu?amount=0.00012345',
            'litecoin:ltc1qg42tkwuuxefutzxezdkdel39gfstuap288mfea?amount=0.5',
            'ethereum:0x8ba1f109551bD432803012645Ac136ddd64DBA72@1?value=1000000000000000',
            'ethereum:0xdAC17F958D2ee523a2206206994597C13D831ec7@56/transfer?address=0x8ba1f109551bD432803012645Ac136ddd64DBA72&uint256=22000213',
            'solana:7v91N7iZ9mNicL8WfG6cgSCKyRXydQjLh6UYBWwm6y1Q?amount=1.5&reference=82ZJ7nbGpixjeDCmEhUcmwXYfvurzAgGdtSMuHnUgyny&label=doxland',
        ]) {
            expect(validWalletUri(uri), uri).toBe(true);
        }
        for (const uri of ['', 'javascript:alert(1)', 'http://evil.example/', 'data:text/html,x', 'tron:TXyz', 'bitcoin:', 'ton://transfer/', 'ton://evil/x', 'BITCOIN:bc1q', 'bitcoin: bc1q', `bitcoin:bc1q${'a'.repeat(600)}`, 'ethereum:0x1 2', 'solana:abc\n']) {
            expect(validWalletUri(uri), uri).toBe(false);
        }
        expect(validStarsLink(STARS)).toBe(true);
        expect(validStarsLink('https://t.me/doxlandnet_bot?start=x')).toBe(true);
        for (const link of ['http://t.me/$x', 'https://t.me.evil.example/x', 'https://evil.example/t.me/x', 'https://t.me/', 'https://t.me/x y', 'https://telegram.me/x', 'https://t.me/x#y', `https://t.me/${'a'.repeat(201)}`]) {
            expect(validStarsLink(link), link).toBe(false);
        }
    });

    it('hides and disarms malformed links the server rendered', () => {
        start(markup({ links: '<a data-wallet-link href="javascript:alert(1)">[ wallet ]</a><a data-stars-link href="https://evil.example/pay">[ stars ]</a><a data-stars-link href="' + STARS + '">[ ok ]</a>' }));
        const [wallet, evil, good] = Array.from(document.querySelectorAll('a'));
        expect(wallet?.hasAttribute('href')).toBe(false);
        expect(wallet?.hidden).toBe(true);
        expect(evil?.hasAttribute('href')).toBe(false);
        expect(evil?.hidden).toBe(true);
        expect(good?.getAttribute('href')).toBe(STARS);
        expect(good?.hidden).toBe(false);
        expect(good?.getAttribute('rel')).toBe('noopener noreferrer');
    });
});

describe('order page binding', () => {
    it('binds only to well-formed hooks and then never asks another origin', async () => {
        const bad = [
            markup({ url: `https://evil.example${STATUS}` }),
            markup({ url: `//evil.example${STATUS}` }),
            markup({ url: `${STATUS}?poll=1` }),
            markup({ url: `/ranks/orders/${REF.toUpperCase()}/status` }),
            markup({ url: '/account/telegram/state' }),
            markup({ state: 'paid' }),
            markup({ seconds: '-1' }),
            markup({ seconds: '1.5' }),
            markup({ seconds: '31622401' }),
            markup({ seconds: '' }),
        ];
        for (const html of bad) {
            const h = start(html);
            expect(h.order, html).toBeNull();
            await h.clock.advance(10_000);
            expect(h.fetch.calls).toEqual([]);
        }
        const h = start(markup({ url: `${location.origin}${STATUS}` }));
        await h.clock.advance(6000);
        expect(h.fetch.calls.map((call) => call.url)).toEqual([STATUS, STATUS, STATUS]);
        for (const call of h.fetch.calls) {
            expect(call.init).toMatchObject({ mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
        }
    });

    it('does not poll an order that the server rendered as settled', async () => {
        for (const state of ['fulfilled', 'expired', 'cancelled', 'credited', 'refunded', 'reversed']) {
            const h = start(markup({ state, seconds: '0' }));
            await h.clock.advance(10_000);
            expect(h.fetch.calls, state).toEqual([]);
        }
    });
});

describe('order polling', () => {
    it('polls at once, then every 3 s while visible and every 15 s while hidden', async () => {
        const h = start();
        await h.clock.advance(6000);
        expect(h.times).toEqual([0, 3000, 6000]);
        h.page.hide();
        await h.clock.advance(30_000);
        expect(h.times).toEqual([0, 3000, 6000, 9000, 24_000]);
        h.page.show();
        await h.clock.advance(0);
        expect(h.times.at(-1)).toBe(36_000);
    });

    it('follows waiting, confirming and paid, then reloads once when the rank is granted', async () => {
        const h = start();
        h.fetch.reply(
            jsonResponse(body()),
            jsonResponse(body({ invoice: invoice('confirming', 7, 19, 1) })),
            jsonResponse(body({ invoice: invoice('confirming', 25, 19, 2) })),
            jsonResponse(body({ invoice: invoice('paid', 19, 19, 2), funded_cents: 2200 })),
            jsonResponse(body({ state: 'fulfilled', final: true, invoice: invoice('paid', 19, 19, 2), funded_cents: 2200 })),
        );
        await h.clock.advance(0);
        expect(text('[data-order-status]')).toBe('waiting for payment');
        expect(text('[data-order-countdown]')).toBe('28:20 left');
        expect(hidden('a[data-wallet-link]')).toBe(false);
        expect(hidden('[data-order-confirmations]')).toBe(true);
        await h.clock.advance(3000);
        expect(text('[data-order-status]')).toBe('payment seen, waiting for confirmations');
        expect(text('[data-order-confirmations]')).toBe('1 payment seen · confirming \u20667 / 19\u2069');
        expect(hidden('[data-order-confirmations]')).toBe(false);
        expect(text('[data-order-transfers]')).toBe('payments seen');
        expect(need('[data-order-transfers] table', HTMLTableElement).isConnected).toBe(true);
        expect(hidden('[data-order-countdown]')).toBe(true);
        expect(hidden('a[data-wallet-link]')).toBe(true);
        await h.clock.advance(3000);
        expect(text('[data-order-confirmations]')).toBe('2 payments seen · confirming \u206619 / 19\u2069');
        await h.clock.advance(3000);
        expect(text('[data-order-status]')).toBe('payment received');
        expect(text('[data-order-confirmations]')).toBe('2 payments seen');
        await h.clock.advance(3000);
        expect(h.navigated).toEqual([`/ranks/orders/${REF}`]);
        await h.clock.advance(60_000);
        expect(h.fetch.calls).toHaveLength(5);
        expect(h.navigated).toHaveLength(1);
    });

    it('reloads for every outcome the server has to render', async () => {
        for (const state of ['fulfilled', 'underpaid', 'review', 'credited', 'refunded', 'reversed']) {
            const h = start();
            h.fetch.reply(jsonResponse(body({ state, final: state !== 'underpaid', invoice: invoice('partial') })));
            await h.clock.advance(10_000);
            expect(h.navigated, state).toEqual([`/ranks/orders/${REF}`]);
            expect(h.fetch.calls, state).toHaveLength(1);
            expect(hidden('a[data-wallet-link]'), state).toBe(true);
            h.order?.stop();
        }
    });

    it('reloads at most once per state, so an inconsistent server cannot loop the page', async () => {
        const storage = new MemoryStorage();
        const first = start(markup(), storage);
        first.fetch.reply(jsonResponse(body({ state: 'fulfilled', final: true })));
        await first.clock.advance(0);
        expect(first.navigated).toEqual([`/ranks/orders/${REF}`]);
        expect(storage.getItem(`${RELOAD_KEY_PREFIX}/ranks/orders/${REF}`)).toBe('fulfilled');
        first.order?.stop();
        const second = start(markup(), storage);
        second.fetch.reply(jsonResponse(body({ state: 'fulfilled', final: true })));
        await second.clock.advance(10_000);
        expect(second.navigated).toEqual([]);
        expect(second.fetch.calls).toHaveLength(1);
        expect(text('[data-order-status]')).toBe('payment received');
        expect(hidden('a[data-wallet-link]')).toBe(true);
        second.order?.stop();
        const third = start(markup(), null);
        third.fetch.reply(jsonResponse(body({ state: 'review', final: true })));
        await third.clock.advance(10_000);
        expect(third.navigated).toEqual([]);
        expect(text('[data-order-status]')).toBe('staff are checking this payment');
    });

    it('keeps polling the rendered underpaid state while a remainder invoice is open', async () => {
        const h = start(markup({ state: 'underpaid' }));
        h.fetch.reply(
            jsonResponse(body({ state: 'underpaid', invoice: invoice('open') })),
            jsonResponse(body({ state: 'underpaid', invoice: invoice('confirming', 1, 19, 1) })),
            jsonResponse(body({ state: 'fulfilled', final: true })),
        );
        await h.clock.advance(0);
        expect(text('[data-order-status]')).toBe('waiting for payment');
        expect(h.navigated).toEqual([]);
        await h.clock.advance(3000);
        expect(text('[data-order-status]')).toBe('payment seen, waiting for confirmations');
        await h.clock.advance(3000);
        expect(h.navigated).toEqual([`/ranks/orders/${REF}`]);
    });

    it('stops quietly when the server says the rendered state is final', async () => {
        const h = start(markup({ state: 'review', seconds: '0' }));
        h.fetch.reply(jsonResponse(body({ state: 'review', final: true, seconds_left: 0, invoice: invoice('partial') })));
        await h.clock.advance(60_000);
        expect(h.fetch.calls).toHaveLength(1);
        expect(h.navigated).toEqual([]);
        expect(text('[data-order-status]')).toBe('staff are checking this payment');
    });

    it('ends at expired and cancelled with their texts and without pay links', async () => {
        for (const [state, expected] of [
            ['expired', 'the time to pay has run out'],
            ['cancelled', 'this order was cancelled'],
        ] as const) {
            const h = start();
            h.fetch.reply(jsonResponse(body({ state, final: true, seconds_left: 0, invoice: invoice(state) })));
            await h.clock.advance(60_000);
            expect(text('[data-order-status]'), state).toBe(expected);
            expect(hidden('a[data-wallet-link]'), state).toBe(true);
            expect(h.fetch.calls, state).toHaveLength(1);
            expect(h.navigated, state).toEqual([]);
            h.order?.stop();
        }
    });

    it('shows the expiry at zero, hides the wallet link and asks the server at once', async () => {
        const h = start(markup({ seconds: '5' }));
        h.fetch.reply(jsonResponse(body({ seconds_left: 2 })), jsonResponse(body({ seconds_left: 0, invoice: invoice('expired') })), jsonResponse(body({ state: 'expired', final: true, seconds_left: 0, invoice: invoice('expired') })));
        await h.clock.advance(0);
        expect(text('[data-order-countdown]')).toBe('0:02 left');
        await h.clock.advance(2000);
        expect(text('[data-order-countdown]')).toBe('the time to pay has run out');
        expect(text('[data-order-status]')).toBe('the time to pay has run out');
        expect(hidden('a[data-wallet-link]')).toBe(true);
        expect(h.times).toEqual([0, 2000]);
        await h.clock.advance(3000);
        expect(h.times).toEqual([0, 2000, 5000]);
        await h.clock.advance(60_000);
        expect(h.times).toHaveLength(3);
    });

    it('keeps the countdown on the monotonic clock when the wall clock jumps', async () => {
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2026-11-03T10:00:00Z'));
        const h = start(markup({ seconds: '600' }));
        h.fetch.reply(jsonResponse(body({ seconds_left: 600 })));
        await h.clock.advance(0);
        vi.setSystemTime(new Date('2026-11-05T10:00:00Z'));
        h.fetch.reply(jsonResponse(body({ seconds_left: 597 })));
        await h.clock.advance(3000);
        expect(text('[data-order-countdown]')).toBe('9:57 left');
        vi.setSystemTime(new Date('2026-11-01T10:00:00Z'));
        await h.clock.advance(1000);
        expect(text('[data-order-countdown]')).toBe('9:56 left');
    });

    it('stops on any malformed answer and shows the failure text', async () => {
        const replies = [
            () => jsonResponse('{"state":'),
            () => jsonResponse(body({ state: 'bogus' })),
            () => jsonResponse(body({ invoice: invoice('open', -5) })),
            () => jsonResponse({ ...body(), padding: 'x'.repeat(MAX_STATUS_BYTES) }),
            () => new Response(JSON.stringify(body()), { headers: { 'content-type': 'text/html' } }),
            () => new Response('', { status: 404 }),
            () => new Response('', { status: 403 }),
            () => new Response('', { status: 400 }),
        ];
        for (const reply of replies) {
            const h = start();
            h.fetch.reply(reply());
            await h.clock.advance(10_000);
            expect(h.fetch.calls).toHaveLength(1);
            expect(text('[data-order-status]')).toBe('the live status is not available right now; reload the page to see the current state');
            expect(h.navigated).toEqual([]);
            h.order?.stop();
        }
    });

    it('backs off on transient errors, says so and recovers', async () => {
        const h = start();
        h.fetch.reply(new Response('', { status: 503 }), new TypeError('offline'), new Response('', { status: 429, headers: { 'retry-after': '90' } }), jsonResponse(body({ invoice: invoice('confirming', 3, 19, 1) })));
        await h.clock.advance(0);
        expect(text('[data-order-status]')).toBe('the live status is not available right now; reload the page to see the current state');
        await h.clock.advance(6000);
        await h.clock.advance(12_000);
        expect(h.times).toEqual([0, 6000, 18_000]);
        await h.clock.advance(89_999);
        expect(h.times).toHaveLength(3);
        await h.clock.advance(1);
        expect(h.times).toEqual([0, 6000, 18_000, 108_000]);
        expect(text('[data-order-status]')).toBe('payment seen, waiting for confirmations');
        await h.clock.advance(3000);
        expect(h.times.at(-1)).toBe(111_000);
    });
});

describe('telegram stars hand-off', () => {
    it('says where to finish, keeps the pace while telegram is in front and reloads on payment', async () => {
        const h = start(markup({ seconds: '3540', links: `<a data-stars-link href="${STARS}" target="_blank">[ pay in telegram ]</a>` }));
        h.fetch.reply(jsonResponse(body({ invoice: null, seconds_left: 3540 })), jsonResponse(body({ invoice: null, seconds_left: 3537 })));
        await h.clock.advance(0);
        expect(text('[data-order-status]')).toBe('waiting for payment');
        expect(text('[data-order-countdown]')).toBe('59:00 left');
        click(need('a[data-stars-link]', HTMLAnchorElement));
        h.page.hide();
        expect(text('[data-order-status]')).toBe('finish the payment in telegram; this page notices it by itself');
        await h.clock.advance(9000);
        expect(h.times).toEqual([0, 3000, 6000, 9000]);
        h.fetch.reply(jsonResponse(body({ state: 'fulfilled', final: true, invoice: null })));
        h.page.show();
        await h.clock.advance(1000);
        expect(h.navigated).toEqual([`/ranks/orders/${REF}`]);
    });
});

describe('copy buttons on the order page', () => {
    it('copy the exact amount without surrounding whitespace', async () => {
        const writes: string[] = [];
        vi.stubGlobal('navigator', { clipboard: { writeText: (value: string) => (writes.push(value), Promise.resolve()) } });
        mount('<code id="order-amount" dir="ltr">\n  22.000213\n</code><button type="button" data-copy="#order-amount" hidden>[ copy ]</button>');
        bindCopyButtons(document);
        const button = need('button', HTMLButtonElement);
        expect(button.hidden).toBe(false);
        click(button);
        await settle();
        expect(writes).toEqual(['22.000213']);
    });
});
