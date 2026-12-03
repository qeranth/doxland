import { decodeBase64Url } from './base64url';
import { Countdown } from './countdown';
import { el, linkButton, query, queryAll, setNotice } from './dom';
import { parseFlatObject } from './flat-json';
import { browserFetch, getJson, sameOriginPath, type Fetcher, type JsonOutcome } from './http';
import { formatClock, t } from './i18n';
import { AGAIN, browserClock, browserPage, Poller, STOP, type PageSignals, type PollClock, type PollPlan, type PollStep } from './poller';

export interface TelegramEnvironment {
    readonly fetcher: Fetcher;
    readonly clock: PollClock;
    readonly page: PageSignals;
    readonly navigate: (path: string) => void;
    readonly origin: string;
}

export interface WidgetEnvironment {
    readonly origin: string;
    readonly hash: () => string;
    readonly clearHash: () => void;
    readonly submit: (form: HTMLFormElement) => void;
    readonly storage: () => Storage | null;
    readonly now: () => number;
}

export type PendingState = 'waiting' | 'linked' | 'expired' | 'failed';
export type WidgetOutcome = 'submitted' | 'confirm' | 'invalid';

export const LINK_LIFETIME_SECONDS = 600;
export const MAX_LINK_STATE_BYTES = 1024;
export const TELEGRAM_PLAN: PollPlan = { visibleMs: 3000, hiddenMs: 15_000, failureMaxMs: 60_000, minGapMs: 1000, lifetimeMs: LINK_LIFETIME_SECONDS * 1000 };
export const WIDGET_PREFIX = '#tgAuthResult=';
export const MAX_WIDGET_FRAGMENT_CHARS = 2048;
export const MAX_WIDGET_FIELDS = 10;
export const MAX_WIDGET_VALUE_BYTES = 512;
export const WIDGET_STARTED_KEY = 'doxland:telegram-widget-started';
export const WIDGET_START_LIFETIME_MS = 600_000;
export const WIDGET_ORIGIN = 'https://oauth.telegram.org';

const STATE_PATH = /^\/account\/telegram\/state$/;
const WIDGET_PATH = /^\/account\/telegram\/widget$/;
const STATE_SUFFIX = '/state';
const SECONDS = /^(?:0|[1-9][0-9]{0,3})$/;
const WIDGET_KEY = /^[a-z_]{1,32}$/;
const FIELD_NAME = /^tg_[a-z_]{1,32}$/;
const BASE64URL = /^[A-Za-z0-9_-]+$/;
const BASE64 = /^[A-Za-z0-9+/]+$/;
const POSITIVE = /^[1-9][0-9]{0,15}$/;
const HASH = /^[0-9a-f]{64}$/;
const USERNAME = /^[A-Za-z][A-Za-z0-9_]{3,31}$/;
const STAMP = /^[1-9][0-9]{0,15}$/;
const TELEGRAM_ID_MAX = 2n ** 53n;
const widgets = new WeakMap<HTMLFormElement, WidgetOutcome>();

export function parseLinkState(value: unknown): boolean | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value) || !Object.hasOwn(value, 'linked')) {
        return null;
    }
    const linked: unknown = Reflect.get(value, 'linked');
    return typeof linked === 'boolean' ? linked : null;
}

function statusNode(container: HTMLElement): HTMLElement {
    const found = query(container, '[data-telegram-status]', HTMLElement);
    if (found !== null) {
        return found;
    }
    const created = el('p', { className: 'hint', attrs: { role: 'status', 'aria-live': 'polite', 'data-telegram-status': '' } });
    container.append(created);
    return created;
}

function clockNode(container: HTMLElement, status: HTMLElement): HTMLElement {
    const found = query(container, '[data-telegram-countdown]', HTMLElement);
    if (found !== null) {
        return found;
    }
    const created = el('p', { className: 'meta', attrs: { 'data-telegram-countdown': '' } });
    status.before(created);
    return created;
}

function setText(node: HTMLElement, text: string): void {
    if (node.textContent !== text) {
        node.textContent = text;
    }
}

export class TelegramPending {
    private linked = false;
    private failed = false;
    private finished = false;
    private readonly countdown: Countdown;
    private readonly poller: Poller;

    constructor(
        seconds: number,
        private readonly statePath: string,
        private readonly container: HTMLElement,
        private readonly status: HTMLElement,
        private readonly clock: HTMLElement,
        private readonly env: TelegramEnvironment,
    ) {
        clock.setAttribute('aria-live', 'off');
        this.countdown = new Countdown(seconds, env.clock);
        this.poller = new Poller(() => this.poll(), { ...TELEGRAM_PLAN, lifetimeMs: seconds * 1000 }, env.clock, env.page, () => {
            void this.lastCheck();
        });
        this.countdown.run(
            () => {
                this.render();
            },
            () => {
                void this.lastCheck();
            },
        );
        if (!this.finished) {
            this.poller.start();
        }
    }

    get state(): PendingState {
        if (this.linked) {
            return 'linked';
        }
        if (this.finished) {
            return 'expired';
        }
        return this.failed ? 'failed' : 'waiting';
    }

    stop(): void {
        this.poller.stop();
        this.countdown.stop();
    }

    private render(): void {
        setText(this.status, t(this.linked ? 'telegramLinked' : this.finished ? 'telegramExpired' : this.failed ? 'telegramPollFailed' : 'telegramWaiting'));
        const over = this.linked || this.finished;
        const left = this.countdown.remaining();
        this.clock.hidden = over || left === 0;
        if (!this.clock.hidden) {
            setText(this.clock, t('telegramCountdown', formatClock(left)));
        }
        if (this.finished) {
            for (const child of this.container.children) {
                if (child instanceof HTMLElement && !child.contains(this.status) && !child.contains(this.clock)) {
                    child.hidden = true;
                }
            }
        }
    }

    private apply(outcome: JsonOutcome): PollStep {
        if (outcome.kind === 'retry') {
            this.failed = true;
            this.render();
            return { kind: 'retry', afterMs: outcome.afterMs };
        }
        const linked = outcome.kind === 'ok' ? parseLinkState(outcome.body) : null;
        if (linked === null) {
            this.failed = true;
            this.render();
            return STOP;
        }
        this.failed = false;
        if (!linked) {
            this.render();
            return AGAIN;
        }
        this.linked = true;
        this.stop();
        this.render();
        this.env.navigate(this.statePath.slice(0, -STATE_SUFFIX.length));
        return STOP;
    }

    private async poll(): Promise<PollStep> {
        if (this.linked || this.finished) {
            return STOP;
        }
        return this.apply(await getJson(this.env.fetcher, this.statePath, MAX_LINK_STATE_BYTES, this.env.origin));
    }

    private async lastCheck(): Promise<void> {
        if (this.linked || this.finished) {
            return;
        }
        this.finished = true;
        this.poller.stop();
        this.render();
        const outcome = await getJson(this.env.fetcher, this.statePath, MAX_LINK_STATE_BYTES, this.env.origin);
        if (outcome.kind === 'ok' && parseLinkState(outcome.body) === true) {
            this.finished = false;
            this.apply(outcome);
        }
    }
}

export const browserTelegramEnvironment = (): TelegramEnvironment => ({
    fetcher: browserFetch,
    clock: browserClock,
    page: browserPage,
    navigate: (path) => {
        location.replace(path);
    },
    origin: location.origin,
});

export function bindTelegramPending(root: ParentNode, env: TelegramEnvironment = browserTelegramEnvironment()): TelegramPending | null {
    const node = query(root, '[data-telegram-pending]', HTMLElement);
    if (node === null) {
        return null;
    }
    const statePath = sameOriginPath(node.dataset['stateUrl'] ?? '', STATE_PATH, env.origin);
    const raw = node.dataset['secondsLeft'] ?? '';
    const seconds = SECONDS.test(raw) ? Number(raw) : null;
    if (statePath === null || seconds === null || seconds > LINK_LIFETIME_SECONDS) {
        return null;
    }
    const status = statusNode(node);
    return new TelegramPending(seconds, statePath, node, status, clockNode(node, status), env);
}

function decodeBase64(raw: string): Uint8Array | null {
    const unpadded = raw.replace(/={1,2}$/, '');
    if ((unpadded !== raw && raw.length % 4 !== 0) || (!BASE64URL.test(unpadded) && !BASE64.test(unpadded))) {
        return null;
    }
    return decodeBase64Url(unpadded.replaceAll('+', '-').replaceAll('/', '_'));
}

function positiveId(value: string | undefined): boolean {
    return value !== undefined && POSITIVE.test(value) && BigInt(value) <= TELEGRAM_ID_MAX;
}

export function parseWidgetResult(hash: string): ReadonlyMap<string, string> | null {
    if (!hash.startsWith(WIDGET_PREFIX) || hash.length - 1 > MAX_WIDGET_FRAGMENT_CHARS) {
        return null;
    }
    const bytes = decodeBase64(hash.slice(WIDGET_PREFIX.length));
    if (bytes === null) {
        return null;
    }
    let text: string;
    try {
        text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    } catch {
        return null;
    }
    const object = parseFlatObject(text, { maxChars: MAX_WIDGET_FRAGMENT_CHARS, maxMembers: MAX_WIDGET_FIELDS, key: WIDGET_KEY, maxStringBytes: MAX_WIDGET_VALUE_BYTES, maxIntegerDigits: 16 });
    if (object === null) {
        return null;
    }
    const fields = new Map<string, string>();
    for (const [key, value] of object) {
        fields.set(key, value.text);
    }
    const hashValue = fields.get('hash');
    const username = fields.get('username');
    if (!positiveId(fields.get('id')) || !positiveId(fields.get('auth_date')) || hashValue === undefined || !HASH.test(hashValue) || (username !== undefined && !USERNAME.test(username))) {
        return null;
    }
    return fields;
}

function storageOf(env: WidgetEnvironment): Storage | null {
    try {
        return env.storage();
    } catch {
        return null;
    }
}

export function rememberWidgetStart(env: WidgetEnvironment): void {
    try {
        storageOf(env)?.setItem(WIDGET_STARTED_KEY, String(Math.floor(env.now())));
    } catch {
        return;
    }
}

export function takeWidgetStart(env: WidgetEnvironment): boolean {
    const storage = storageOf(env);
    if (storage === null) {
        return false;
    }
    try {
        const raw = storage.getItem(WIDGET_STARTED_KEY);
        storage.removeItem(WIDGET_STARTED_KEY);
        if (raw === null || !STAMP.test(raw)) {
            return false;
        }
        const age = env.now() - Number(raw);
        return age >= 0 && age <= WIDGET_START_LIFETIME_MS;
    } catch {
        return false;
    }
}

export const browserWidgetEnvironment = (): WidgetEnvironment => ({
    origin: location.origin,
    hash: () => location.hash,
    clearHash: () => {
        history.replaceState(history.state, '', location.pathname);
    },
    submit: (form) => {
        form.requestSubmit();
    },
    storage: () => localStorage,
    now: () => Date.now(),
});

export function bindWidgetLinks(root: ParentNode, env: WidgetEnvironment = browserWidgetEnvironment()): number {
    const links = queryAll(root, `a[data-telegram-widget-link], a[href^="${WIDGET_ORIGIN}/auth?"]`, HTMLAnchorElement);
    for (const link of links) {
        link.addEventListener('click', () => {
            rememberWidgetStart(env);
        });
    }
    return links.length;
}

function postsHere(form: HTMLFormElement, origin: string): boolean {
    return form.method.toLowerCase() === 'post' && sameOriginPath(form.getAttribute('action') ?? '', WIDGET_PATH, origin) !== null;
}

function fill(form: HTMLFormElement, fields: ReadonlyMap<string, string>): void {
    const existing = new Map<string, HTMLInputElement>();
    for (const input of queryAll(form, 'input', HTMLInputElement)) {
        if (!FIELD_NAME.test(input.name)) {
            continue;
        }
        if (input.type !== 'hidden' || existing.has(input.name)) {
            input.disabled = true;
            continue;
        }
        existing.set(input.name, input);
    }
    for (const [name, input] of existing) {
        if (!fields.has(name.slice(3))) {
            input.value = '';
            input.disabled = true;
        }
    }
    for (const [key, value] of fields) {
        const name = `tg_${key}`;
        const input = existing.get(name) ?? form.appendChild(el('input', { attrs: { type: 'hidden', name } }));
        input.value = value;
        input.disabled = false;
    }
}

function widgetStatus(root: ParentNode, form: HTMLFormElement): HTMLElement {
    const found = query(form, '[data-telegram-widget-status]', HTMLElement) ?? query(root, '[data-telegram-widget-status]', HTMLElement);
    if (found !== null) {
        return found;
    }
    const created = el('p', { attrs: { 'data-telegram-widget-status': '' } });
    form.before(created);
    return created;
}

export function bindTelegramWidget(root: ParentNode, env: WidgetEnvironment = browserWidgetEnvironment()): WidgetOutcome | null {
    const form = query(root, 'form[data-telegram-widget]', HTMLFormElement);
    if (form === null) {
        return null;
    }
    const previous = widgets.get(form);
    if (previous !== undefined) {
        return previous;
    }
    const hash = env.hash();
    if (hash !== '') {
        env.clearHash();
    }
    const started = takeWidgetStart(env);
    const status = widgetStatus(root, form);
    const fields = postsHere(form, env.origin) ? parseWidgetResult(hash) : null;
    if (fields === null) {
        widgets.set(form, 'invalid');
        setNotice(status, 'error', t('widgetInvalid'));
        return 'invalid';
    }
    fill(form, fields);
    const send = (): void => {
        if (widgets.get(form) === 'submitted') {
            return;
        }
        widgets.set(form, 'submitted');
        setNotice(status, 'info', t('widgetSending'));
        env.submit(form);
    };
    if (started) {
        send();
        return 'submitted';
    }
    widgets.set(form, 'confirm');
    const username = fields.get('username');
    const account = username === undefined ? t('widgetAccountId', { id: fields.get('id') ?? '' }) : `@${username}`;
    setNotice(status, 'info', t('widgetConfirm', { account }), [linkButton(t('widgetConfirmButton'), send)]);
    return 'confirm';
}
