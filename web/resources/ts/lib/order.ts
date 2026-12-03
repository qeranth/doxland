import { Countdown, MAX_COUNTDOWN_SECONDS } from './countdown';
import { query, queryAll } from './dom';
import { browserFetch, getJson, sameOriginPath, type Fetcher } from './http';
import { formatClock, formatNumber, t, tn, type MessageKey } from './i18n';
import { AGAIN, browserClock, browserPage, Poller, STOP, type PageSignals, type PollClock, type PollPlan, type PollStep } from './poller';

export const ORDER_STATES = ['open', 'underpaid', 'review', 'fulfilled', 'expired', 'cancelled', 'credited', 'refunded', 'reversed'] as const;
export const INVOICE_STATES = ['open', 'confirming', 'paid', 'partial', 'expired', 'cancelled'] as const;

export type OrderState = (typeof ORDER_STATES)[number];
export type InvoiceState = (typeof INVOICE_STATES)[number];

export interface InvoiceStatus {
    readonly state: InvoiceState;
    readonly confirmations: number;
    readonly needed: number;
    readonly seen: number;
}

export interface OrderStatus {
    readonly state: OrderState;
    readonly secondsLeft: number;
    readonly invoice: InvoiceStatus | null;
    readonly fundedCents: number;
    readonly dueCents: number;
    readonly final: boolean;
}

export interface OrderEnvironment {
    readonly fetcher: Fetcher;
    readonly clock: PollClock;
    readonly page: PageSignals;
    readonly navigate: (path: string) => void;
    readonly origin: string;
    readonly storage: () => Storage | null;
}

const LEFT_TO_RIGHT_ISOLATE = '⁦';
const POP_DIRECTIONAL_ISOLATE = '⁩';

export const RELOAD_KEY_PREFIX = 'doxland:order-reload:';
export const MAX_STATUS_BYTES = 16_384;
export const MAX_CONFIRMATIONS = 1_000_000_000;
export const MAX_SEEN = 10_000;
export const MAX_DUE_CENTS = 100_000_000;
export const HANDOFF_BOOST_MS = 300_000;
export const ORDER_PLAN: PollPlan = { visibleMs: 3000, hiddenMs: 15_000, failureMaxMs: 60_000, minGapMs: 1000, lifetimeMs: 86_400_000 };

const STATUS_PATH = /^\/ranks\/orders\/[0-9a-hjkmnp-tv-z]{16}\/status$/;
const STATUS_SUFFIX = '/status';
const SECONDS = /^(?:0|[1-9][0-9]{0,7})$/;
const WALLET_URI = /^(?:(?:bitcoin|litecoin|ethereum|solana):[A-Za-z0-9]|ton:\/\/transfer\/[A-Za-z0-9_-])[\x21-\x7e]{0,500}$/;
const STARS_LINK = /^https:\/\/t\.me\/[A-Za-z0-9_$/?=.-]{1,200}$/;
const POLLED: ReadonlySet<OrderState> = new Set<OrderState>(['open', 'underpaid', 'review']);
const TERMINAL: ReadonlySet<OrderState> = new Set<OrderState>(['expired', 'cancelled', 'credited', 'refunded', 'reversed']);
const RELOAD: ReadonlySet<OrderState> = new Set<OrderState>(['fulfilled', 'underpaid', 'review', 'credited', 'refunded', 'reversed']);
const STATE_TEXT: Readonly<Record<Exclude<OrderState, 'open' | 'underpaid'>, MessageKey>> = {
    review: 'orderReview',
    fulfilled: 'orderPaid',
    credited: 'orderCredited',
    refunded: 'orderRefunded',
    reversed: 'orderReversed',
    expired: 'orderExpired',
    cancelled: 'orderCancelled',
};

type Fields = Readonly<Record<string, unknown>>;

function record(value: unknown): Fields | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Fields) : null;
}

function member(fields: Fields, key: string): unknown {
    return Object.hasOwn(fields, key) ? fields[key] : undefined;
}

function integer(value: unknown, min: number, max: number): number | null {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max ? value : null;
}

function oneOf<T extends string>(list: readonly T[], value: unknown): T | null {
    return list.find((item) => item === value) ?? null;
}

export function parseInvoiceStatus(value: unknown): InvoiceStatus | null {
    const fields = record(value);
    if (fields === null) {
        return null;
    }
    const state = oneOf(INVOICE_STATES, member(fields, 'state'));
    const confirmations = integer(member(fields, 'confirmations'), 0, MAX_CONFIRMATIONS);
    const needed = integer(member(fields, 'needed'), 0, MAX_CONFIRMATIONS);
    const seen = integer(member(fields, 'seen'), 0, MAX_SEEN);
    if (state === null || confirmations === null || needed === null || seen === null) {
        return null;
    }
    return { state, confirmations, needed, seen };
}

export function parseOrderStatus(value: unknown): OrderStatus | null {
    const fields = record(value);
    if (fields === null) {
        return null;
    }
    const state = oneOf(ORDER_STATES, member(fields, 'state'));
    const secondsLeft = integer(member(fields, 'seconds_left'), 0, MAX_COUNTDOWN_SECONDS);
    const fundedCents = integer(member(fields, 'funded_cents'), 0, Number.MAX_SAFE_INTEGER);
    const dueCents = integer(member(fields, 'due_cents'), 0, MAX_DUE_CENTS);
    const final = member(fields, 'final');
    const rawInvoice = member(fields, 'invoice');
    const invoice = rawInvoice === null ? null : parseInvoiceStatus(rawInvoice);
    if (state === null || secondsLeft === null || fundedCents === null || dueCents === null || typeof final !== 'boolean' || (rawInvoice !== null && invoice === null)) {
        return null;
    }
    if ((state === 'open' && final) || (TERMINAL.has(state) && !final)) {
        return null;
    }
    return { state, secondsLeft, invoice, fundedCents, dueCents, final };
}

export function validWalletUri(href: string): boolean {
    return href.length <= 512 && WALLET_URI.test(href);
}

export function validStarsLink(href: string): boolean {
    return STARS_LINK.test(href);
}

interface PayLink {
    readonly anchor: HTMLAnchorElement;
    readonly stars: boolean;
    readonly usable: boolean;
    readonly serverHidden: boolean;
}

function setText(node: HTMLElement, text: string): void {
    if (node.textContent !== text) {
        node.textContent = text;
    }
}

function show(node: HTMLElement | null, text: string | null): void {
    if (node === null) {
        return;
    }
    if (text !== null) {
        setText(node, text);
    }
    node.hidden = text === null;
}

export function progressText(invoice: InvoiceStatus): string | null {
    if (invoice.seen === 0) {
        return null;
    }
    const seen = tn('orderSeen', invoice.seen);
    if (invoice.state !== 'confirming' || invoice.needed === 0) {
        return seen;
    }
    const have = LEFT_TO_RIGHT_ISOLATE + formatNumber(Math.min(invoice.confirmations, invoice.needed));
    const need = formatNumber(invoice.needed) + POP_DIRECTIONAL_ISOLATE;
    return t('orderProgress', { seen, confirming: t('orderConfirmations', { have, need }) });
}

export class OrderPage {
    private state: OrderState;
    private invoice: InvoiceStatus | null = null;
    private polled = false;
    private failed = false;
    private handoff = false;
    private leaving = false;
    private readonly countdown: Countdown;
    private readonly poller: Poller;

    constructor(
        private readonly initial: OrderState,
        seconds: number,
        private readonly statusPath: string,
        private readonly status: HTMLElement | null,
        private readonly clock: HTMLElement | null,
        private readonly progress: HTMLElement | null,
        private readonly links: readonly PayLink[],
        private readonly env: OrderEnvironment,
    ) {
        this.state = initial;
        this.countdown = new Countdown(seconds, env.clock);
        this.poller = new Poller(() => this.poll(), ORDER_PLAN, env.clock, env.page, () => {
            this.failed = true;
            this.render();
        });
        clock?.setAttribute('aria-live', 'off');
        for (const link of links) {
            link.anchor.addEventListener('click', () => {
                this.handoff = this.handoff || link.stars;
                this.poller.boost(HANDOFF_BOOST_MS);
                this.render();
            });
        }
        this.countdown.run(
            () => {
                this.render();
            },
            () => {
                this.render();
                this.poller.poke();
            },
        );
        if (POLLED.has(initial)) {
            this.poller.start(0);
        }
    }

    stop(): void {
        this.poller.stop();
        this.countdown.stop();
    }

    private invoiceState(): InvoiceState | null {
        return this.polled ? (this.invoice?.state ?? null) : 'open';
    }

    private windowOpen(): boolean {
        const invoice = this.invoiceState();
        return (this.state === 'open' && (invoice === null || invoice === 'open')) || (this.state === 'underpaid' && invoice === 'open');
    }

    private statusKey(left: number): MessageKey {
        const invoice = this.invoiceState();
        switch (this.state) {
            case 'open':
                if (invoice === 'confirming') {
                    return 'orderConfirming';
                }
                if (invoice === 'paid') {
                    return 'orderPaid';
                }
                if (invoice === 'partial') {
                    return 'orderUnderpaid';
                }
                if (invoice === 'cancelled') {
                    return 'orderCancelled';
                }
                if (invoice === 'expired' || left === 0) {
                    return 'orderExpired';
                }
                return this.handoff && invoice === null ? 'orderStarsHandoff' : 'orderWaiting';
            case 'underpaid':
                if (invoice === 'confirming') {
                    return 'orderConfirming';
                }
                if (invoice === 'paid') {
                    return 'orderPaid';
                }
                return invoice === 'open' && left > 0 ? 'orderWaiting' : 'orderUnderpaid';
            default:
                return STATE_TEXT[this.state];
        }
    }

    private clockText(left: number): string | null {
        if (this.windowOpen()) {
            return left > 0 ? t('orderCountdown', formatClock(left)) : t('orderExpired');
        }
        return this.state === 'expired' || this.invoiceState() === 'expired' ? t('orderExpired') : null;
    }

    private render(): void {
        const left = this.countdown.remaining();
        if (this.status !== null && (this.polled || this.failed || this.handoff || left === 0)) {
            setText(this.status, t(this.failed ? 'orderPollFailed' : this.statusKey(left)));
        }
        show(this.clock, this.leaving ? null : this.clockText(left));
        if (this.polled) {
            show(this.progress, this.invoice === null ? null : progressText(this.invoice));
        }
        const payable = !this.leaving && this.windowOpen() && left > 0;
        for (const link of this.links) {
            link.anchor.hidden = link.serverHidden || !link.usable || !payable;
        }
    }

    private mayReload(path: string): boolean {
        try {
            const storage = this.env.storage();
            if (storage === null) {
                return false;
            }
            const key = `${RELOAD_KEY_PREFIX}${path}`;
            if (storage.getItem(key) === this.state) {
                return false;
            }
            storage.setItem(key, this.state);
            return true;
        } catch {
            return false;
        }
    }

    private leave(): void {
        this.leaving = true;
        this.countdown.stop();
        this.render();
        const path = this.statusPath.slice(0, -STATUS_SUFFIX.length);
        if (this.mayReload(path)) {
            this.env.navigate(path);
        }
    }

    private async poll(): Promise<PollStep> {
        const outcome = await getJson(this.env.fetcher, this.statusPath, MAX_STATUS_BYTES, this.env.origin);
        if (outcome.kind === 'retry') {
            this.failed = true;
            this.render();
            return { kind: 'retry', afterMs: outcome.afterMs };
        }
        const status = outcome.kind === 'ok' ? parseOrderStatus(outcome.body) : null;
        if (status === null) {
            this.failed = true;
            this.render();
            return STOP;
        }
        this.failed = false;
        this.polled = true;
        this.state = status.state;
        this.invoice = status.invoice;
        if (status.state !== this.initial && RELOAD.has(status.state)) {
            this.leave();
            return STOP;
        }
        this.countdown.reset(status.secondsLeft);
        this.render();
        return status.final || TERMINAL.has(status.state) ? STOP : AGAIN;
    }
}

export const browserOrderEnvironment = (): OrderEnvironment => ({
    fetcher: browserFetch,
    clock: browserClock,
    page: browserPage,
    navigate: (path) => {
        location.replace(path);
    },
    origin: location.origin,
    storage: () => sessionStorage,
});

function payLinks(root: ParentNode): PayLink[] {
    const out: PayLink[] = [];
    for (const [selector, stars] of [
        ['a[data-wallet-link]', false],
        ['a[data-stars-link]', true],
    ] as const) {
        for (const anchor of queryAll(root, selector, HTMLAnchorElement)) {
            const href = anchor.getAttribute('href') ?? '';
            const usable = stars ? validStarsLink(href) : validWalletUri(href);
            const serverHidden = anchor.hidden !== false;
            if (!usable) {
                anchor.removeAttribute('href');
                anchor.hidden = true;
            }
            if (stars) {
                anchor.setAttribute('rel', 'noopener noreferrer');
            }
            out.push({ anchor, stars, usable, serverHidden });
        }
    }
    return out;
}

export function bindOrderPage(root: ParentNode, env: OrderEnvironment = browserOrderEnvironment()): OrderPage | null {
    const node = query(root, '[data-order]', HTMLElement);
    if (node === null) {
        return null;
    }
    const statusPath = sameOriginPath(node.dataset['statusUrl'] ?? '', STATUS_PATH, env.origin);
    const state = oneOf(ORDER_STATES, node.dataset['state']);
    const rawSeconds = node.dataset['secondsLeft'] ?? '';
    const seconds = SECONDS.test(rawSeconds) ? Number(rawSeconds) : null;
    const links = payLinks(root);
    if (statusPath === null || state === null || seconds === null || seconds > MAX_COUNTDOWN_SECONDS) {
        return null;
    }
    const status = query(root, '[data-order-status]', HTMLElement);
    if (status !== null && !status.hasAttribute('role')) {
        status.setAttribute('role', 'status');
    }
    return new OrderPage(
        state,
        seconds,
        statusPath,
        status,
        query(root, '[data-order-countdown]', HTMLElement),
        query(root, '[data-order-confirmations]', HTMLElement),
        links,
        env,
    );
}
