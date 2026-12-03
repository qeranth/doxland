import { animateThread, bubbleStates } from './bubbles';
import { reveal, swapText } from './reveal';
import { closeDialog, openDialog } from './dialog';
import { el, query, queryAll } from './dom';
import { DmError, runDm, type DmEnvironment } from './dm-client';
import { dmEnvironment } from './dm-setup';
import { pinnedWorkerFactory, type PinnedScript } from './e2e-client';
import { MAX_TEXT_CHARS, UUID, type DmMessage, type DmResult } from './dm-protocol';
import { markerHex, proseKept } from './intel-markers';
import { bracketed, currentLocale, t, tn } from './i18n';
import { readKeyring, unlockOrPrompt } from './keyring';
import { browserClock, browserPage, Poller, type PageSignals, type PollClock } from './poller';
import { toast } from './toast';

export const POLL_MS = 30_000;
export const GROUP_MS = 300_000;
const BOTTOM_SLACK = 48;
const TOKEN = /^[A-Za-z0-9_-]{43}$/;
const LIVE_MAX_MS = 600_000;

export function markedNodes(text: string): Node[] {
    const chars = [...text];
    const kept = proseKept(chars);
    const nodes: Node[] = [];
    let run = '';
    chars.forEach((char, index) => {
        if (kept[index] === true || char === '\n' || char === '\t') {
            run += char;
            return;
        }
        if (run !== '') {
            nodes.push(document.createTextNode(run));
            run = '';
        }
        nodes.push(el('span', { className: 't-cc', text: `[U+${markerHex(char)}]` }));
    });
    if (run !== '') {
        nodes.push(document.createTextNode(run));
    }
    return nodes;
}

function clock(at: number): string {
    try {
        return new Intl.DateTimeFormat(currentLocale(), { hour: '2-digit', minute: '2-digit' }).format(at);
    } catch {
        return new Date(at).toISOString().slice(11, 16);
    }
}

function dayText(at: number): string {
    try {
        return new Intl.DateTimeFormat(currentLocale(), { day: 'numeric', month: 'short', year: 'numeric' }).format(at);
    } catch {
        return new Date(at).toISOString().slice(0, 10);
    }
}

function stamp(message: DmMessage): number {
    return message.minute !== null ? message.minute * 1000 : message.sentAt;
}

export function codeText(code: string): string {
    switch (code) {
        case 'dm_not_allowed':
            return t('messagesCannot');
        case 'dm_request_pending':
            return t('messagesRequestPending');
        case 'dm_limit':
        case 'rate_limited':
            return t('messagesLimit');
        case 'dm_too_long':
            return t('messagesTooLong');
        case 'dm_devices_changed':
            return t('messagesDevicesChanged');
        case 'dm_paused':
            return t('messagesPaused');
        case 'dm_locked':
            return t('messagesLocked');
        case 'unsupported':
            return t('messagesUnavailable');
        case 'dm_no_device':
            return t('messagesDevicesFull');
        case 'dm_deferred_full':
            return t('messagesDeferredFull');
        case 'messages_off':
            return t('messagesOff');
        case 'dm_device_removed':
            return t('messagesDeviceRemoved');
        case 'network':
            return t('messagesOfflineWait');
        default:
            return t('messagesFailed');
    }
}

export function readText(code: string, fallback: (code: string) => string = codeText): string {
    return code === 'rate_limited' ? t('toastFailed') : fallback(code);
}

export interface ThreadOptions {
    readonly name: HTMLElement | null;
    readonly peerName?: string;
    readonly retry?: (message: DmMessage) => void;
    readonly drop?: (message: DmMessage) => void;
}

function stateLine(message: DmMessage, options: ThreadOptions): HTMLElement {
    if (message.state === 'waiting') {
        return el('span', { className: 'dm-state', text: t('messagesQueued', { name: options.peerName ?? '' }), attrs: { 'data-state': message.state } });
    }
    if (message.state !== 'failed') {
        return el('span', { className: 'dm-state', text: message.state === 'sending' ? t('messagesSending') : t('messagesSent'), attrs: { 'data-state': message.state } });
    }
    const line = el('span', { className: 'dm-state', attrs: { 'data-state': message.state } }, [el('span', { text: t('messagesNotSent') })]);
    for (const [label, act] of [
        [t('messagesRetry'), options.retry],
        [t('messagesDelete'), options.drop],
    ] as const) {
        if (act !== undefined) {
            const button = el('button', { className: 'linkish', text: bracketed(label), attrs: { type: 'button' } });
            button.addEventListener('click', () => {
                button.disabled = true;
                act(message);
            });
            line.append(document.createTextNode(' '), button);
        }
    }
    return line;
}

export function renderThread(list: HTMLElement, messages: readonly DmMessage[], options: ThreadOptions): void {
    const nodes: HTMLElement[] = [];
    let lastDay = '';
    let last: DmMessage | null = null;
    for (const message of messages) {
        const at = stamp(message);
        const day = dayText(at);
        if (day !== lastDay) {
            nodes.push(el('li', { className: 'dm-day', text: day, attrs: { role: 'separator' } }));
            lastDay = day;
            last = null;
        }
        const grouped = last !== null && last.mine === message.mine && at - stamp(last) < GROUP_MS;
        const item = el('li', { className: 'dm-msg', attrs: { 'data-id': message.id } });
        item.toggleAttribute('data-mine', message.mine);
        if (!grouped) {
            const who = message.mine ? el('span', { text: t('messagesYou') }) : (options.name?.cloneNode(true) as HTMLElement | undefined) ?? el('span');
            for (const animated of who.querySelectorAll('.nm')) {
                animated.classList.add('nm-still');
            }
            item.append(el('p', { className: 'dm-head' }, [who, document.createTextNode(` \u00b7 ${clock(at)}`)]));
        }
        if (message.state === 'unreadable' || message.text === null) {
            item.append(el('p', { className: 'dm-text hint', text: t('messagesUnreadable') }));
        } else {
            item.append(el('p', { className: 'dm-text', attrs: { dir: 'auto' } }, markedNodes(message.text)));
        }
        if (message.mine && message.state !== 'received') {
            item.append(stateLine(message, options));
        }
        nodes.push(item);
        last = message;
    }
    list.replaceChildren(...nodes);
}

export interface ConversationParts {
    readonly root: HTMLElement;
    readonly peer: string;
    readonly peerName: string;
    readonly thread: HTMLElement;
    readonly form: HTMLFormElement | null;
    readonly input: HTMLTextAreaElement | null;
    readonly status: HTMLElement | null;
    readonly name: HTMLElement | null;
}

export function conversationParts(doc: Document): ConversationParts | null {
    const root = query(doc, '[data-messages][data-with][data-with-name]', HTMLElement);
    const peer = root?.dataset['with'] ?? '';
    const peerName = root?.dataset['withName'] ?? '';
    if (root === null || !UUID.test(peer) || !/^[A-Za-z0-9_]{3,24}$/.test(peerName)) {
        return null;
    }
    let thread = query(root, '[data-dm-thread]', HTMLElement);
    if (thread === null) {
        thread = el('ol', { className: 'dm-thread', attrs: { 'data-dm-thread': '', 'aria-live': 'polite' } });
        root.prepend(thread);
    }
    const form = query(root, 'form[data-dm-compose]', HTMLFormElement);
    const input = form === null ? null : query(form, 'textarea[data-dm-text]', HTMLTextAreaElement);
    if (input !== null) {
        input.removeAttribute('name');
        input.spellcheck = false;
        input.setAttribute('autocorrect', 'off');
        input.setAttribute('autocapitalize', 'off');
        input.maxLength = MAX_TEXT_CHARS;
    }
    return { root, peer, peerName, thread, form, input, status: query(root, '[data-dm-status]', HTMLElement), name: query(doc, '[data-dm-name] .nm-wrap, [data-dm-name]', HTMLElement) };
}

function nearBottom(): boolean {
    const scroller = document.scrollingElement ?? document.documentElement;
    return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < BOTTOM_SLACK;
}

function randomUuid(): string {
    return crypto.randomUUID();
}

function enterSends(): boolean {
    return typeof matchMedia === 'function' && matchMedia('(pointer: fine)').matches;
}

export interface ConversationOptions {
    readonly clock?: PollClock;
    readonly page?: PageSignals;
    readonly signal?: AbortSignal;
}

export type PeerState = 'ready' | 'waiting' | 'closed' | 'request' | 'cannot';

export function peerState(root: HTMLElement): PeerState {
    const state = root.dataset['state'];
    return state === 'waiting' || state === 'closed' || state === 'request' || state === 'cannot' ? state : 'ready';
}

const COUNTER_FROM = 400;

async function liveToken(env: DmEnvironment, device: string): Promise<string | null> {
    const csrf = env.csrf();
    if (csrf === null) {
        return null;
    }
    try {
        const response = await env.fetcher('/j/dm/live-token', { method: 'POST', mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer', headers: { 'Content-Type': 'application/json', Accept: 'application/json', 'X-CSRF-Token': csrf }, body: JSON.stringify({ device }), signal: AbortSignal.timeout(15_000) });
        const body: unknown = response.ok ? await response.json() : null;
        const token: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'token') : null;
        return typeof token === 'string' && TOKEN.test(token) ? token : null;
    } catch {
        return null;
    }
}

export async function followLive(env: DmEnvironment, alive: () => boolean, poke: () => void, track: (controller: AbortController) => void): Promise<void> {
    const device = await runDm(env, { kind: 'setup' }).catch(() => null);
    if (device?.kind !== 'ready' || device.device === null) {
        return;
    }
    for (let attempt = 0; attempt < 20 && alive(); attempt += 1) {
        const token = await liveToken(env, device.device);
        if (token === null || !alive()) {
            return;
        }
        const controller = new AbortController();
        track(controller);
        const timer = setTimeout(() => {
            controller.abort();
        }, LIVE_MAX_MS);
        try {
            const response = await fetch('/dm/live', { method: 'GET', mode: 'same-origin', credentials: 'omit', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer', headers: { Authorization: `Bearer ${token}`, Accept: 'text/event-stream' }, signal: controller.signal });
            const body = response.body;
            if (!response.ok || body === null) {
                return;
            }
            const reader = body.getReader();
            for (;;) {
                const { done } = await reader.read();
                if (done) {
                    break;
                }
                poke();
            }
        } catch {
            if (controller.signal.aborted && !alive()) {
                return;
            }
        } finally {
            clearTimeout(timer);
        }
    }
}

export class Conversation {
    private messages: readonly DmMessage[] = [];
    private busy = false;
    private unseen = 0;
    private readonly newButton: HTMLButtonElement;
    private live: AbortController | null = null;
    private paused = false;
    private poller: Poller | null = null;
    private stopped = false;

    constructor(
        private readonly parts: ConversationParts,
        private readonly env: DmEnvironment,
        private readonly options: ConversationOptions = {},
    ) {
        this.newButton = el('button', { className: 'linkish dm-new', attrs: { type: 'button' } });
        this.newButton.hidden = true;
        this.newButton.addEventListener('click', () => {
            this.unseen = 0;
            this.newButton.hidden = true;
            parts.thread.lastElementChild?.scrollIntoView({ block: 'end' });
        });
        parts.thread.after(this.newButton);
        addEventListener(
            'scroll',
            () => {
                if (nearBottom()) {
                    this.unseen = 0;
                    this.newButton.hidden = true;
                }
            },
            options.signal === undefined ? {} : { signal: options.signal },
        );
        options.signal?.addEventListener('abort', () => {
            this.stop();
        });
    }

    private state(): PeerState {
        return peerState(this.parts.root);
    }

    private say(text: string, kind: 'info' | 'error' = 'info'): void {
        const status = this.parts.status;
        if (status !== null) {
            status.textContent = text;
            status.dataset['kind'] = kind;
        }
    }

    async start(): Promise<void> {
        try {
            this.say(t('messagesSettingUp'));
            const ready = await runDm(this.env, { kind: 'setup' });
            this.say('');
            if (ready.kind === 'ready' && ready.notice === 'full') {
                this.say(t('messagesDevicesFull'), 'error');
                this.offerLink('/account/messages', t('messagesManageDevices'));
            } else if (ready.kind === 'ready' && ready.notice === 'removed') {
                this.say(t('messagesDeviceRemovedSetup'), 'error');
                this.offerSetup();
            }
            await this.refresh(true);
            if (ready.kind === 'ready' && ready.device !== null && this.messages.length === 0) {
                this.say(t('messagesNoHistory'));
            }
            this.bindComposer();
            this.watch();
        } catch (error) {
            this.say(readText(error instanceof DmError ? error.code : 'failed'), 'error');
            this.lockComposer(true);
        }
    }

    private offerLink(path: string, label: string): void {
        const status = this.parts.status;
        if (status === null) {
            return;
        }
        const link = el('a', { className: 'nowrap', text: bracketed(label) });
        link.setAttribute('href', path);
        status.append(document.createTextNode(' '), link);
    }

    private offerSetup(): void {
        const status = this.parts.status;
        if (status === null) {
            return;
        }
        const button = el('button', { className: 'linkish nowrap', text: bracketed(t('messagesSetUpDevice')), attrs: { type: 'button' } });
        button.addEventListener('click', () => {
            button.disabled = true;
            void this.start();
        });
        status.append(document.createTextNode(' '), button);
    }

    private lockComposer(on: boolean): void {
        const input = this.parts.input;
        if (input !== null) {
            input.disabled = on;
        }
        for (const button of queryAll(this.parts.form ?? this.parts.root, 'button[type=submit]', HTMLButtonElement)) {
            button.disabled = on;
        }
    }

    async refresh(receive: boolean): Promise<void> {
        if (receive) {
            await runDm(this.env, { kind: 'receive' }).catch((error: unknown) => {
                if (error instanceof DmError && error.code === 'dm_device_removed') {
                    this.say(t('messagesDeviceRemoved'), 'error');
                }
            });
        }
        const result = await runDm(this.env, { kind: 'history', peer: this.parts.peer, with: this.parts.peerName });
        if (result.kind !== 'history') {
            return;
        }
        this.show(result);
    }

    private show(result: Extract<DmResult, { kind: 'history' }>): void {
        if (this.stopped) {
            return;
        }
        const before = new Set(this.messages.map((message) => message.id));
        const states = before.size === 0 ? null : bubbleStates(this.parts.thread);
        const atBottom = nearBottom();
        this.messages = result.messages;
        renderThread(this.parts.thread, this.messages, {
            name: this.parts.name,
            peerName: this.parts.peerName,
            retry: (message) => {
                void this.retry(message);
            },
            drop: (message) => {
                void this.drop(message);
            },
        });
        const fresh = this.messages.filter((message) => !before.has(message.id) && !message.mine).length;
        if (result.changed) {
            this.say(t('messagesSafetyChanged', { name: this.parts.peerName }), result.paused ? 'error' : 'info');
        }
        this.paused = result.paused;
        if (before.size > 0 && fresh > 0 && !atBottom) {
            this.unseen += fresh;
            const text = bracketed(tn('messagesNewBelow', this.unseen));
            if (this.newButton.hidden) {
                this.newButton.textContent = text;
                reveal(this.newButton);
            } else {
                swapText(this.newButton, text);
            }
            animateThread(this.parts.thread, states, false);
        } else {
            animateThread(this.parts.thread, states, atBottom || before.size === 0);
        }
    }

    private bindComposer(): void {
        const form = this.parts.form;
        const input = this.parts.input;
        if (form === null || input === null) {
            return;
        }
        for (const button of queryAll(form, 'button[data-dm-photos]', HTMLButtonElement)) {
            button.disabled = true;
        }
        form.addEventListener('submit', (event) => {
            event.preventDefault();
            void this.send(input.value);
        });
        this.bindCounter(form, input);
        input.addEventListener('keydown', (event) => {
            if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && enterSends()) {
                event.preventDefault();
                void this.send(input.value);
            }
        });
        input.addEventListener('focus', () => {
            if (!enterSends()) {
                form.scrollIntoView({ block: 'end' });
            }
        });
    }

    private bindCounter(form: HTMLFormElement, input: HTMLTextAreaElement): void {
        const reserved = query(form, '[data-dm-left]', HTMLElement);
        const counter = reserved ?? el('small', { className: 'hint counter', attrs: { 'aria-live': 'polite' } });
        counter.hidden = true;
        if (reserved === null) {
            input.after(counter);
        }
        const submit = queryAll(form, 'button[type=submit]', HTMLButtonElement);
        const update = (): void => {
            const left = MAX_TEXT_CHARS - [...input.value].length;
            counter.hidden = left > COUNTER_FROM;
            counter.classList.toggle('over', left < 0);
            counter.textContent = tn('messagesLeft', Math.max(left, 0));
            for (const button of submit) {
                button.disabled = left < 0;
            }
        };
        input.addEventListener('input', update);
        update();
    }

    private async online(): Promise<void> {
        if (typeof navigator !== 'object' || navigator.onLine) {
            return;
        }
        this.say(t('messagesOfflineWait'));
        await new Promise<void>((resolve) => {
            addEventListener('online', () => resolve(), { once: true });
        });
    }

    async retry(message: DmMessage): Promise<void> {
        if (message.clientId === null || this.busy) {
            return;
        }
        this.busy = true;
        try {
            await this.online();
            const result = await runDm(this.env, { kind: 'resend', to: this.parts.peerName, clientId: message.clientId });
            this.say(result.kind === 'sent' && result.state === 'failed' ? codeText(result.code ?? 'failed') : '', result.kind === 'sent' && result.state === 'failed' ? 'error' : 'info');
        } catch (error) {
            this.say(codeText(error instanceof DmError ? error.code : 'failed'), 'error');
        } finally {
            this.busy = false;
        }
        await this.refresh(false).catch(() => undefined);
    }

    async drop(message: DmMessage): Promise<void> {
        await runDm(this.env, { kind: 'drop', peer: this.parts.peer, id: message.id }).catch(() => null);
        await this.refresh(false).catch(() => undefined);
    }

    async send(raw: string): Promise<void> {
        const input = this.parts.input;
        const text = raw.trim();
        if (this.busy || input === null || text === '' || this.state() === 'closed' || this.state() === 'cannot') {
            return;
        }
        if ([...text].length > MAX_TEXT_CHARS) {
            this.say(t('messagesTooLong'), 'error');
            return;
        }
        if (this.paused) {
            this.say(t('messagesPaused'), 'error');
            return;
        }
        this.busy = true;
        input.value = '';
        input.dispatchEvent(new Event('input'));
        try {
            const waiting = this.state() === 'waiting';
            if (!waiting) {
                await this.online();
            }
            this.say(waiting ? '' : t('messagesSending'));
            const clientId = randomUuid();
            const result = waiting
                ? await runDm(this.env, { kind: 'defer', to: this.parts.peerName, peer: this.parts.peer, text, clientId, limit: this.parts.root.dataset['first'] === 'request' ? 1 : 20 })
                : await runDm(this.env, { kind: 'send', to: this.parts.peerName, text, photoSet: null, photos: [], clientId });
            if (result.kind === 'sent' && result.state === 'failed') {
                this.say(codeText(result.code ?? 'failed'), 'error');
            } else {
                this.say('');
            }
        } catch (error) {
            input.value = text;
            this.say(codeText(error instanceof DmError ? error.code : 'failed'), 'error');
        } finally {
            this.busy = false;
        }
        await this.refresh(false).catch(() => undefined);
    }

    private watch(): void {
        if (this.stopped) {
            return;
        }
        const poller = new Poller(
            async () => {
                await this.refresh(true);
                return { kind: 'again' };
            },
            { visibleMs: POLL_MS, hiddenMs: POLL_MS * 20, failureMaxMs: 300_000, minGapMs: 2_000, lifetimeMs: null },
            this.options.clock ?? browserClock,
            this.options.page ?? browserPage,
        );
        this.poller = poller;
        poller.start();
        void this.listen(poller);
    }

    private async listen(poller: Poller): Promise<void> {
        await followLive(
            this.env,
            () => this.parts.root.isConnected && !this.stopped,
            () => {
                poller.poke();
            },
            (controller) => {
                this.live = controller;
            },
        );
    }

    stop(): void {
        this.stopped = true;
        this.live?.abort();
        this.live = null;
        this.poller?.stop();
        this.poller = null;
        this.messages = [];
        this.parts.thread.replaceChildren();
        if (this.parts.input !== null) {
            this.parts.input.value = '';
        }
    }
}

export function bindSafety(doc: Document, env: DmEnvironment, peerName: string): void {
    for (const button of queryAll(doc, '[data-dm-safety]', HTMLElement)) {
        button.addEventListener('click', (event) => {
            event.preventDefault();
            void openSafety(doc, env, peerName, button);
        });
    }
}

function groups(number: string): string {
    return number.match(/.{5}/g)?.join(' ') ?? number;
}

export async function openSafety(doc: Document, env: DmEnvironment, peerName: string, opener: HTMLElement): Promise<void> {
    let result: DmResult;
    try {
        result = await runDm(env, { kind: 'safety', with: peerName });
    } catch (error) {
        toast(codeText(error instanceof DmError ? error.code : 'failed'), 'error');
        return;
    }
    if (result.kind !== 'safety') {
        return;
    }
    const numberNode = el('pre', { className: 'dm-safety-number', text: groups(result.number), attrs: { dir: 'ltr' } });
    const state = el('p', { className: 'hint', text: result.verified && !result.changed ? t('messagesVerified') : t('messagesSafetyHint', { name: peerName }) });
    const action = el('button', { className: 'button primary', text: bracketed(result.changed ? t('messagesConfirmSafety') : t('messagesMarkVerified')), attrs: { type: 'button' } });
    action.hidden = result.verified && !result.changed;
    const close = el('button', { className: 'linkish', text: bracketed(t('lightboxClose')), attrs: { type: 'button' } });
    const dialog = el('dialog', { className: 'dm-safety', attrs: { 'aria-labelledby': 'dm-safety-title' } }, [el('h2', { text: t('messagesSafetyTitle'), attrs: { id: 'dm-safety-title' } }), numberNode, state, el('p', {}, [action, doc.createTextNode(' '), close])]);
    action.addEventListener('click', () => {
        action.disabled = true;
        void runDm(env, { kind: result.kind === 'safety' && result.changed ? 'confirm' : 'verify', with: peerName }).then(
            () => {
                state.textContent = t('messagesVerified');
                action.hidden = true;
            },
            () => {
                action.disabled = false;
                toast(t('messagesFailed'), 'error');
            },
        );
    });
    close.addEventListener('click', () => {
        void closeDialog(dialog);
    });
    dialog.addEventListener('cancel', (event) => {
        event.preventDefault();
        void closeDialog(dialog);
    });
    dialog.addEventListener('close', () => {
        dialog.remove();
        if (opener.isConnected) {
            opener.focus();
        }
    });
    doc.body.append(dialog);
    dialog.showModal();
    void openDialog(dialog, opener);
}

export async function fillPreviews(doc: Document, env: DmEnvironment): Promise<void> {
    const rows = queryAll(doc, '[data-dm-row][data-peer]', HTMLElement).filter((row) => UUID.test(row.dataset['peer'] ?? '')).slice(0, 30);
    if (rows.length === 0) {
        return;
    }
    await runDm(env, { kind: 'receive' }).catch(() => undefined);
    const result = await runDm(env, { kind: 'previews', peers: rows.map((row) => row.dataset['peer'] ?? '') }).catch(() => null);
    if (result?.kind !== 'previews') {
        return;
    }
    rows.forEach((row, index) => {
        const target = row.querySelector('[data-dm-preview]');
        const text = result.texts[index] ?? null;
        if (target instanceof HTMLElement && text !== null) {
            target.replaceChildren(...markedNodes(text));
            target.setAttribute('dir', 'auto');
        }
    });
}

export function bindReportForm(doc: Document, env: DmEnvironment, peer: string): void {
    const form = query(doc, 'form[data-dm-report]', HTMLFormElement);
    const list = form === null ? null : query(form, '[data-dm-report-list]', HTMLElement);
    const hidden = form === null ? null : query(form, 'input[type=hidden][name=items]', HTMLInputElement);
    if (form === null || list === null || hidden === null) {
        return;
    }
    void runDm(env, { kind: 'history', peer, with: form.dataset['with'] ?? '' }).then((result) => {
        if (result.kind !== 'history') {
            return;
        }
        const received = result.messages.filter((message) => !message.mine && message.state === 'received' && message.text !== null).slice(-50);
        list.replaceChildren(
            ...received.map((message) => {
                const id = `dm-report-${message.id}`;
                const box = el('input', { attrs: { type: 'checkbox', id, value: message.id } });
                return el('li', {}, [box, el('label', { attrs: { for: id } }, [el('span', { className: 'hint', text: `${clock(stamp(message))} ` }), el('span', { attrs: { dir: 'auto' } }, markedNodes(message.text ?? ''))])]);
            }),
        );
    });
    let ready = false;
    form.addEventListener('submit', (event) => {
        if (ready) {
            return;
        }
        event.preventDefault();
        const ids = queryAll(list, 'input[type=checkbox]:checked', HTMLInputElement).map((box) => box.value);
        if (ids.length === 0) {
            toast(t('messagesReportSelect'), 'error');
            return;
        }
        if (ids.length > 10) {
            toast(t('messagesReportTooMany'), 'error');
            return;
        }
        toast(t('messagesReportSending'), 'info');
        void runDm(env, { kind: 'report', peer, ids }).then(
            (result) => {
                if (result.kind !== 'report') {
                    return;
                }
                hidden.value = JSON.stringify(result.items);
                ready = true;
                form.requestSubmit();
            },
            () => {
                toast(t('messagesReportFailed'), 'error');
            },
        );
    });
}

export function bindDeviceActions(doc: Document, env: DmEnvironment, reload: () => void = () => location.reload()): void {
    for (const [selector, kind, message] of [
        ['button[data-dm-forget]', 'forget', 'messagesForgotten'],
        ['button[data-dm-reset]', 'reset', 'messagesResetDone'],
    ] as const) {
        for (const button of queryAll(doc, selector, HTMLButtonElement)) {
            button.addEventListener('click', (event) => {
                if (event.defaultPrevented) {
                    return;
                }
                event.preventDefault();
                button.disabled = true;
                void runDm(env, { kind }).then(
                    () => {
                        toast(t(message), 'ok');
                        reload();
                    },
                    (error: unknown) => {
                        button.disabled = false;
                        toast(codeText(error instanceof DmError ? error.code : 'failed'), 'error');
                    },
                );
            });
        }
    }
}

export interface MessagesHost {
    readonly signal: AbortSignal;
    readonly reload: () => void;
}

function bindMessages(doc: Document, env: DmEnvironment, host: MessagesHost): void {
    const parts = conversationParts(doc);
    if (parts !== null && !host.signal.aborted) {
        bindSafety(doc, env, parts.peerName);
        void new Conversation(parts, env, { signal: host.signal }).start();
    }
    const report = doc.querySelector('form[data-dm-report]');
    const peer = report instanceof HTMLElement ? (report.closest('[data-messages]') as HTMLElement | null)?.dataset['with'] : undefined;
    if (peer !== undefined) {
        bindReportForm(doc, env, peer);
    }
    bindDeviceActions(doc, env, host.reload);
    void fillPreviews(doc, env);
}

export function startMessages(doc: Document, e2eScript: PinnedScript, dmScript: PinnedScript, host: MessagesHost): void {
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    const page = readKeyring();
    if (env === null || page === null) {
        return;
    }
    const e2e = pinnedWorkerFactory(e2eScript, 'doxland-e2e');
    const run = (): void => {
        bindMessages(doc, env, host);
    };
    void unlockOrPrompt(doc, e2e, page, run);
}
