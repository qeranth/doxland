import { animateThread, bubbleStates } from './bubbles';
import { el, query, queryAll } from './dom';
import { DmError, runDm, type DmEnvironment } from './dm-client';
import { dmEnvironment } from './dm-setup';
import { pinnedWorkerFactory, type PinnedScript } from './e2e-client';
import { GROUP_ID, MAX_TEXT_CHARS, type GroupMessage, type GroupMemberAction, type DmResult } from './dm-protocol';
import { bracketed, currentLocale, t, tn } from './i18n';
import { readIsland } from './islands';
import { readKeyring, unlockOrPrompt } from './keyring';
import { codeText, followLive, markedNodes, POLL_MS, GROUP_MS, readText } from './messages-page';
import { browserClock, browserPage, Poller } from './poller';
import { toast } from './toast';

const BOTTOM_SLACK = 48;
const LINES = ['records_failed', 'waiting_keys', 'setting_up', 'offline', 'too_fast', 'device_removed', 'devices_full', 'full', 'suspended', 'off'] as const;

type Line = (typeof LINES)[number];

export interface GroupHost {
    readonly signal: AbortSignal;
    navigate(path: string): void;
    reload(): void;
}

function words(): Record<string, string> {
    const value = readIsland('doxland-group-words');
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return {};
    }
    return Object.fromEntries(Object.entries(value).filter((entry): entry is [string, string] => typeof entry[1] === 'string'));
}

function word(key: string, fallback: string): string {
    return words()[key] ?? fallback;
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

function stamp(message: GroupMessage): number {
    return message.minute !== null ? message.minute * 1000 : message.sentAt;
}

export function groupCode(code: string): string {
    switch (code) {
        case 'group_full':
            return word('full', t('messagesFailed'));
        case 'group_limit':
        case 'group_too_many':
            return word('too_many', t('messagesLimit'));
        case 'groups_suspended':
            return word('suspended', t('messagesFailed'));
        case 'group_cannot_add':
        case 'not_found':
        case 'dm_not_allowed':
            return word('cannot_add', t('messagesCannot'));
        case 'group_rotation_due':
            return word('waiting_keys', t('messagesFailed'));
        case 'group_log':
        case 'group_epoch':
        case 'group_state':
            return word('records_failed', t('messagesFailed'));
        default:
            return codeText(code);
    }
}

function errorOf(error: unknown): string {
    return error instanceof DmError ? error.code : 'failed';
}

export function renderGroupThread(list: HTMLElement, messages: readonly GroupMessage[], retry: (message: GroupMessage) => void, drop: (message: GroupMessage) => void): void {
    const nodes: HTMLElement[] = [];
    let lastDay = '';
    let last: GroupMessage | null = null;
    for (const message of messages) {
        const at = stamp(message);
        const day = dayText(at);
        if (day !== lastDay) {
            nodes.push(el('li', { className: 'dm-day', text: day, attrs: { role: 'separator' } }));
            lastDay = day;
            last = null;
        }
        const grouped = last !== null && last.mine === message.mine && last.from === message.from && at - stamp(last) < GROUP_MS;
        const item = el('li', { className: 'dm-msg', attrs: { 'data-id': message.id } });
        item.toggleAttribute('data-mine', message.mine);
        if (!grouped) {
            const who = message.mine ? t('messagesYou') : (message.from ?? '');
            item.append(el('p', { className: 'dm-head' }, [el('span', { text: who, attrs: { dir: 'ltr' } }), document.createTextNode(` · ${clock(at)}`)]));
        }
        if (message.state === 'unreadable' || message.text === null) {
            item.append(el('p', { className: 'dm-text hint', text: t('messagesUnreadable') }));
        } else {
            item.append(el('p', { className: 'dm-text', attrs: { dir: 'auto' } }, markedNodes(message.text)));
        }
        if (message.mine && message.state !== 'received') {
            item.append(stateLine(message, retry, drop));
        }
        nodes.push(item);
        last = message;
    }
    list.replaceChildren(...nodes);
}

function stateLine(message: GroupMessage, retry: (message: GroupMessage) => void, drop: (message: GroupMessage) => void): HTMLElement {
    if (message.state !== 'failed') {
        return el('span', { className: 'dm-state', text: message.state === 'sending' ? t('messagesSending') : t('messagesSent'), attrs: { 'data-state': message.state } });
    }
    const line = el('span', { className: 'dm-state', attrs: { 'data-state': message.state } }, [el('span', { text: t('messagesNotSent') })]);
    for (const [label, act] of [
        [t('messagesRetry'), retry],
        [t('messagesDelete'), drop],
    ] as const) {
        const button = el('button', { className: 'linkish', text: bracketed(label), attrs: { type: 'button' } });
        button.addEventListener('click', () => {
            button.disabled = true;
            act(message);
        });
        line.append(document.createTextNode(' '), button);
    }
    return line;
}

function afterConfirm(event: Event, run: () => void): void {
    setTimeout(() => {
        if (!event.defaultPrevented) {
            run();
        }
    }, 0);
}

function nearBottom(): boolean {
    const scroller = document.scrollingElement ?? document.documentElement;
    return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < BOTTOM_SLACK;
}

function enterSends(): boolean {
    return typeof matchMedia === 'function' && matchMedia('(pointer: fine)').matches;
}

function fillNames(doc: Document | HTMLElement, name: string | null, topic: string | null): void {
    if (name !== null) {
        for (const node of queryAll(doc, '[data-group-name]', HTMLElement)) {
            node.replaceChildren(...markedNodes(name));
            node.setAttribute('dir', 'auto');
        }
    }
    for (const node of queryAll(doc, '[data-group-topic]', HTMLElement)) {
        node.hidden = topic === null || topic === '';
        node.replaceChildren(...markedNodes(topic ?? ''));
        node.setAttribute('dir', 'auto');
    }
}

class GroupChat {
    private messages: readonly GroupMessage[] = [];
    private busy = false;
    private stopped = false;
    private poller: Poller | null = null;
    private live: AbortController | null = null;
    private readonly gid: string;
    private readonly thread: HTMLElement;
    private readonly form: HTMLFormElement | null;
    private readonly input: HTMLTextAreaElement | null;
    private readonly status: HTMLElement | null;

    constructor(
        private readonly root: HTMLElement,
        private readonly env: DmEnvironment,
        private readonly host: GroupHost,
    ) {
        this.gid = root.dataset['gid'] ?? '';
        this.thread = query(root, '[data-group-thread]', HTMLElement) ?? el('ol', { className: 'dm-thread' });
        this.form = query(root, 'form[data-dm-compose]', HTMLFormElement);
        this.input = this.form === null ? null : query(this.form, 'textarea[data-dm-text]', HTMLTextAreaElement);
        this.status = this.form === null ? null : query(this.form, '[data-dm-status]', HTMLElement);
        for (const button of queryAll(root, 'button[data-dm-photos]', HTMLButtonElement)) {
            button.disabled = true;
        }
        host.signal.addEventListener('abort', () => {
            this.stop();
        });
    }

    private line(shown: Line | null): void {
        for (const node of queryAll(this.root, '[data-dm-line]', HTMLElement)) {
            node.hidden = node.dataset['dmLine'] !== shown;
        }
    }

    private say(text: string, kind: 'info' | 'error' = 'info'): void {
        if (this.status !== null) {
            this.status.textContent = text;
            this.status.dataset['kind'] = kind;
        }
    }

    private lock(on: boolean): void {
        if (this.input !== null) {
            this.input.disabled = on;
        }
        for (const button of queryAll(this.form ?? this.root, 'button[type=submit]', HTMLButtonElement)) {
            button.disabled = on;
        }
    }

    async start(): Promise<void> {
        this.line('setting_up');
        await this.refresh();
        this.bindComposer();
        this.bindLeave();
        if (this.stopped) {
            return;
        }
        const poller = new Poller(
            async () => {
                await this.refresh();
                return { kind: 'again' };
            },
            { visibleMs: POLL_MS, hiddenMs: POLL_MS * 20, failureMaxMs: 300_000, minGapMs: 2_000, lifetimeMs: null },
            browserClock,
            browserPage,
        );
        this.poller = poller;
        poller.start();
        void followLive(
            this.env,
            () => this.root.isConnected && !this.stopped,
            () => {
                poller.poke();
            },
            (controller) => {
                this.live = controller;
            },
        );
    }

    private async refresh(): Promise<void> {
        let result: DmResult;
        try {
            result = await runDm(this.env, { kind: 'group_open', gid: this.gid });
        } catch (error) {
            const code = errorOf(error);
            this.line(code === 'messages_off' ? 'off' : code === 'dm_device_removed' ? 'device_removed' : code === 'network' ? 'offline' : null);
            if (code !== 'network' && code !== 'messages_off' && code !== 'dm_device_removed') {
                this.say(readText(code, groupCode), 'error');
            }
            return;
        }
        if (this.stopped || result.kind !== 'group') {
            return;
        }
        this.line(result.state === 'failed' ? 'records_failed' : result.state === 'waiting_key' ? 'waiting_keys' : result.state === 'no_device' ? 'devices_full' : null);
        this.lock(result.state === 'failed' || result.state === 'no_device');
        fillNames(document, result.name, result.topic);
        this.show(result.messages);
    }

    private show(messages: readonly GroupMessage[]): void {
        const atBottom = nearBottom();
        const fresh = this.messages.length === 0;
        const states = fresh ? null : bubbleStates(this.thread);
        this.messages = messages;
        renderGroupThread(
            this.thread,
            messages,
            (message) => {
                void this.send(message.text ?? '', message);
            },
            (message) => {
                void runDm(this.env, { kind: 'group_drop', gid: this.gid, id: message.id })
                    .catch(() => null)
                    .then(() => this.refresh());
            },
        );
        animateThread(this.thread, states, atBottom || fresh);
    }

    private bindComposer(): void {
        const form = this.form;
        const input = this.input;
        if (form === null || input === null) {
            return;
        }
        input.removeAttribute('name');
        input.maxLength = MAX_TEXT_CHARS;
        form.addEventListener('submit', (event) => {
            event.preventDefault();
            void this.send(input.value, null);
        });
        input.addEventListener('keydown', (event) => {
            if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && enterSends()) {
                event.preventDefault();
                void this.send(input.value, null);
            }
        });
        const counter = query(form, '[data-dm-left]', HTMLElement);
        input.addEventListener('input', () => {
            const left = MAX_TEXT_CHARS - [...input.value].length;
            if (counter !== null) {
                counter.hidden = left > 400;
                counter.textContent = tn('messagesLeft', Math.max(left, 0));
            }
        });
    }

    private bindLeave(): void {
        for (const button of queryAll(this.root, 'button[data-group-leave]', HTMLButtonElement)) {
            button.addEventListener('click', (event) => {
                afterConfirm(event, () => {
                    void runDm(this.env, { kind: 'group_member', gid: this.gid, action: 'leave', username: this.me() }).then(
                        () => {
                            this.host.navigate('/groups');
                        },
                        (error: unknown) => {
                            toast(groupCode(errorOf(error)), 'error');
                        },
                    );
                });
            });
        }
    }

    private me(): string {
        return this.root.dataset['me'] ?? '';
    }

    async send(raw: string, retry: GroupMessage | null): Promise<void> {
        const input = this.input;
        const text = raw.trim();
        if (this.busy || text === '' || (retry === null && input === null)) {
            return;
        }
        if ([...text].length > MAX_TEXT_CHARS) {
            this.say(t('messagesTooLong'), 'error');
            return;
        }
        this.busy = true;
        if (retry === null && input !== null) {
            input.value = '';
            input.dispatchEvent(new Event('input'));
        }
        this.say(t('messagesSending'));
        try {
            const result = await runDm(this.env, { kind: 'group_send', gid: this.gid, text, clientId: retry?.clientId ?? crypto.randomUUID() });
            this.say(result.kind === 'sent' && result.state === 'failed' ? groupCode(result.code ?? 'failed') : '', result.kind === 'sent' && result.state === 'failed' ? 'error' : 'info');
        } catch (error) {
            if (retry === null && input !== null) {
                input.value = text;
            }
            this.say(groupCode(errorOf(error)), 'error');
        } finally {
            this.busy = false;
        }
        await this.refresh();
    }

    stop(): void {
        this.stopped = true;
        this.live?.abort();
        this.live = null;
        this.poller?.stop();
        this.poller = null;
        this.messages = [];
        this.thread.replaceChildren();
        if (this.input !== null) {
            this.input.value = '';
        }
    }
}

function armSubmit(form: HTMLFormElement | null): void {
    for (const button of form === null ? [] : queryAll(form, 'button[type=submit]', HTMLButtonElement)) {
        button.disabled = false;
    }
}

function bindCreate(root: HTMLElement, env: DmEnvironment, host: GroupHost): void {
    const form = query(root, 'form[data-group-create]', HTMLFormElement);
    if (form === null) {
        return;
    }
    const status = query(form, '[data-group-status]', HTMLElement);
    const name = query(form, '[data-group-field="name"]', HTMLInputElement);
    const topic = query(form, '[data-group-field="topic"]', HTMLTextAreaElement);
    for (const picture of queryAll(form, 'button[data-group-picture-add]', HTMLButtonElement)) {
        picture.disabled = true;
    }
    let busy = false;
    form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (busy || name === null || name.value.trim() === '') {
            name?.focus();
            return;
        }
        busy = true;
        const friends = queryAll(form, 'input[data-group-friend]:checked', HTMLInputElement)
            .map((box) => box.value)
            .slice(0, 99);
        if (status !== null) {
            status.textContent = t('messagesWorking');
        }
        void runDm(env, { kind: 'group_create', name: name.value, topic: topic?.value ?? '', friends }).then(
            (result) => {
                if (result.kind === 'group_created') {
                    host.navigate(`/groups/${result.gid}`);
                }
            },
            (error: unknown) => {
                busy = false;
                if (status !== null) {
                    status.textContent = groupCode(errorOf(error));
                }
            },
        );
    });
    armSubmit(form);
}

function memberAction(env: DmEnvironment, gid: string, action: GroupMemberAction, username: string, status: HTMLElement | null, host: GroupHost): Promise<void> {
    if (status !== null) {
        status.textContent = t('messagesWorking');
    }
    return runDm(env, { kind: 'group_member', gid, action, username })
        .then(() => runDm(env, { kind: 'group_open', gid }))
        .then(
            () => {
                host.reload();
            },
            (error: unknown) => {
                if (status !== null) {
                    status.textContent = groupCode(errorOf(error));
                }
                toast(groupCode(errorOf(error)), 'error');
            },
        );
}

function bindMembers(root: HTMLElement, env: DmEnvironment, host: GroupHost): void {
    const gid = root.dataset['gid'] ?? '';
    const status = query(root, '[data-group-status]', HTMLElement);
    const confirmThen = (button: HTMLButtonElement, run: () => Promise<void>): void => {
        button.addEventListener('click', (event) => {
            afterConfirm(event, () => {
                button.disabled = true;
                void run().finally(() => {
                    button.disabled = false;
                });
            });
        });
    };
    for (const button of queryAll(root, 'button[data-group-role][data-user]', HTMLButtonElement)) {
        const role = button.dataset['groupRole'] === 'admin' ? 'admin' : 'member';
        confirmThen(button, () => memberAction(env, gid, role, button.dataset['user'] ?? '', status, host));
    }
    for (const [selector, action] of [
        ['button[data-group-transfer]', 'transfer'],
        ['button[data-group-remove]', 'remove'],
        ['button[data-group-reaffirm]', 'reaffirm'],
        ['button[data-group-add]', 'add'],
    ] as const) {
        for (const button of queryAll(root, selector, HTMLButtonElement)) {
            const key = action === 'transfer' ? 'groupTransfer' : action === 'remove' ? 'groupRemove' : action === 'reaffirm' ? 'groupReaffirm' : 'groupAdd';
            confirmThen(button, () => memberAction(env, gid, action, button.dataset[key] ?? '', status, host));
        }
    }
    const invite = query(root, 'form[data-group-invite]', HTMLFormElement);
    const field = invite === null ? null : query(invite, 'input[type=text]', HTMLInputElement);
    invite?.addEventListener('submit', (event) => {
        event.preventDefault();
        const name = field?.value.trim().toLowerCase() ?? '';
        if (!/^[a-z0-9_]{3,24}$/.test(name)) {
            field?.focus();
            return;
        }
        void memberAction(env, gid, 'add', name, query(invite, '[data-group-status]', HTMLElement), host);
    });
    armSubmit(invite);
    for (const button of queryAll(root, 'button[data-group-cancel]', HTMLButtonElement)) {
        button.addEventListener('click', () => {
            button.disabled = true;
            void jsonPost(env, `/j/dm/groups/${gid}/invites/${button.dataset['groupCancel'] ?? ''}/cancel`, {}).then((ok) => {
                if (ok) {
                    host.reload();
                } else {
                    button.disabled = false;
                    toast(t('messagesFailed'), 'error');
                }
            });
        });
    }
    void runDm(env, { kind: 'group_open', gid }).then(
        (result) => {
            if (result.kind === 'group') {
                fillNames(document, result.name, null);
            }
        },
        () => undefined,
    );
}

function bindSettings(root: HTMLElement, env: DmEnvironment, host: GroupHost): void {
    const gid = root.dataset['gid'] ?? '';
    const form = query(root, 'form[data-group-edit]', HTMLFormElement);
    const status = form === null ? null : query(form, '[data-group-status]', HTMLElement);
    const name = form === null ? null : query(form, '[data-group-field="name"]', HTMLInputElement);
    const topic = form === null ? null : query(form, '[data-group-field="topic"]', HTMLTextAreaElement);
    for (const picture of queryAll(root, 'button[data-group-picture-add]', HTMLButtonElement)) {
        picture.disabled = true;
    }
    void runDm(env, { kind: 'group_open', gid }).then(
        (result) => {
            if (result.kind !== 'group') {
                return;
            }
            fillNames(document, result.name, null);
            if (name !== null && name.value === '') {
                name.value = result.name ?? '';
            }
            if (topic !== null && topic.value === '') {
                topic.value = result.topic ?? '';
                topic.dispatchEvent(new Event('input'));
            }
        },
        () => undefined,
    );
    form?.addEventListener('submit', (event) => {
        event.preventDefault();
        if (name === null || name.value.trim() === '') {
            name?.focus();
            return;
        }
        if (status !== null) {
            status.textContent = t('messagesWorking');
        }
        void runDm(env, { kind: 'group_edit', gid, name: name.value, topic: topic?.value ?? '' }).then(
            () => {
                host.navigate(`/groups/${gid}`);
            },
            (error: unknown) => {
                if (status !== null) {
                    status.textContent = groupCode(errorOf(error));
                }
            },
        );
    });
    armSubmit(form);
    for (const button of queryAll(root, 'button[data-group-delete]', HTMLButtonElement)) {
        button.addEventListener('click', (event) => {
            afterConfirm(event, () => {
                void runDm(env, { kind: 'group_member', gid, action: 'delete', username: root.dataset['me'] ?? '' }).then(
                    () => {
                        host.navigate('/groups');
                    },
                    (error: unknown) => {
                        toast(groupCode(errorOf(error)), 'error');
                    },
                );
            });
        });
    }
}

async function jsonPost(env: DmEnvironment, path: string, body: unknown): Promise<boolean> {
    const csrf = env.csrf();
    if (csrf === null) {
        return false;
    }
    try {
        const response = await env.fetcher(path, { method: 'POST', mode: 'same-origin', credentials: 'same-origin', cache: 'no-store', redirect: 'error', referrerPolicy: 'no-referrer', headers: { 'Content-Type': 'application/json', Accept: 'application/json', 'X-CSRF-Token': csrf }, body: JSON.stringify(body), signal: AbortSignal.timeout(15_000) });
        await response.body?.cancel().catch(() => undefined);
        return response.ok;
    } catch {
        return false;
    }
}

function bindInvites(root: HTMLElement, env: DmEnvironment, host: GroupHost): void {
    for (const button of queryAll(root, 'button[data-group-join]', HTMLButtonElement)) {
        const gid = button.dataset['groupJoin'] ?? '';
        button.addEventListener('click', () => {
            button.disabled = true;
            void runDm(env, { kind: 'group_join', gid }).then(
                () => {
                    host.navigate(`/groups/${gid}`);
                },
                (error: unknown) => {
                    button.disabled = false;
                    toast(groupCode(errorOf(error)), 'error');
                },
            );
        });
    }
    for (const button of queryAll(root, 'button[data-group-decline]', HTMLButtonElement)) {
        const gid = button.dataset['groupDecline'] ?? '';
        button.addEventListener('click', () => {
            button.disabled = true;
            const never = queryAll(root, 'input[data-group-never]', HTMLInputElement).find((box) => box.dataset['groupNever'] === gid)?.checked === true;
            void jsonPost(env, `/j/dm/groups/invites/${gid}/decline`, { never_again: never }).then((ok) => {
                if (ok) {
                    host.reload();
                } else {
                    button.disabled = false;
                    toast(t('messagesFailed'), 'error');
                }
            });
        });
    }
}

function fillRows(root: HTMLElement, env: DmEnvironment): void {
    const rows = queryAll(root, 'li[data-group-row][data-gid]', HTMLElement)
        .filter((row) => GROUP_ID.test(row.dataset['gid'] ?? '') && row.dataset['family'] === 'group')
        .slice(0, 30);
    if (rows.length === 0) {
        return;
    }
    void runDm(env, { kind: 'group_names', gids: rows.map((row) => row.dataset['gid'] ?? '') }).then(
        (result) => {
            if (result.kind !== 'group_names') {
                return;
            }
            rows.forEach((row, index) => {
                const name = result.names[index] ?? null;
                if (name !== null) {
                    fillNames(row, name, null);
                }
            });
        },
        () => undefined,
    );
}

function bindReport(form: HTMLFormElement, env: DmEnvironment, host: GroupHost): void {
    const gid = form.dataset['gid'] ?? '';
    const action = form.dataset['action'] ?? '';
    const list = query(form, '[data-group-report-list]', HTMLElement);
    const state = query(form, 'input[data-group-report-state]', HTMLInputElement);
    const status = query(form, '[data-form-status]', HTMLElement);
    if (!GROUP_ID.test(gid) || !action.startsWith(location.origin) || list === null) {
        return;
    }
    void runDm(env, { kind: 'group_open', gid }).then(
        (result) => {
            if (result.kind !== 'group') {
                return;
            }
            fillNames(document, result.name, null);
            const received = result.messages.filter((message) => !message.mine && message.state === 'received' && message.text !== null).slice(-50);
            list.replaceChildren(
                ...received.map((message) => {
                    const id = `group-report-${message.id}`;
                    const box = el('input', { attrs: { type: 'checkbox', id, value: message.id } });
                    return el('li', {}, [box, el('label', { attrs: { for: id } }, [el('span', { className: 'hint', text: `${message.from ?? ''} \u00b7 ${clock(stamp(message))} `, attrs: { dir: 'ltr' } }), el('span', { attrs: { dir: 'auto' } }, markedNodes(message.text ?? ''))])]);
                }),
            );
        },
        () => undefined,
    );
    let busy = false;
    form.addEventListener('submit', (event) => {
        event.preventDefault();
        if (busy) {
            return;
        }
        const ids = queryAll(list, 'input[type=checkbox]:checked', HTMLInputElement).map((box) => box.value);
        const reason = query(form, 'input[name=reason]:checked', HTMLInputElement)?.value ?? '';
        const note = query(form, 'textarea[name=note]', HTMLTextAreaElement)?.value ?? '';
        const wholeState = ids.length === 0 && state?.checked === true;
        if (ids.length === 0 && !wholeState) {
            toast(t('messagesReportSelect'), 'error');
            return;
        }
        if (ids.length > 10) {
            toast(t('messagesReportTooMany'), 'error');
            return;
        }
        if (reason === '') {
            query(form, 'input[name=reason]', HTMLInputElement)?.focus();
            return;
        }
        busy = true;
        if (status !== null) {
            status.textContent = t('messagesReportSending');
        }
        void runDm(env, { kind: 'group_report', gid, ids: wholeState ? [] : ids, state: wholeState })
            .then(async (result) => {
                if (result.kind !== 'group_report') {
                    throw new DmError('failed');
                }
                const sent = await jsonPost(env, action, { reason, note, kind: result.report, items: result.items });
                if (!sent) {
                    throw new DmError('failed');
                }
                host.navigate(`/groups/${gid}`);
            })
            .catch(() => {
                busy = false;
                if (status !== null) {
                    status.textContent = t('messagesReportFailed');
                }
            });
    });
    armSubmit(form);
}

export function startGroups(doc: Document, env: DmEnvironment, host: GroupHost): void {
    const report = query(doc, 'form[data-group-report]', HTMLFormElement);
    if (report !== null) {
        bindReport(report, env, host);
    }
    const chat = query(doc, '[data-group][data-gid]:not([data-view])', HTMLElement);
    if (chat !== null && GROUP_ID.test(chat.dataset['gid'] ?? '') && query(chat, '[data-group-thread]', HTMLElement) !== null) {
        void new GroupChat(chat, env, host).start();
    }
    const view = query(doc, '[data-group][data-gid][data-view]', HTMLElement);
    if (view !== null && GROUP_ID.test(view.dataset['gid'] ?? '')) {
        if (view.dataset['view'] === 'members') {
            bindMembers(view, env, host);
        } else if (view.dataset['view'] === 'settings') {
            bindSettings(view, env, host);
        }
    }
    const listing = query(doc, '[data-groups]', HTMLElement);
    if (listing?.dataset['groups'] === 'new') {
        bindCreate(listing, env, host);
    } else if (listing?.dataset['groups'] === 'invites') {
        bindInvites(listing, env, host);
    }
    const main = query(doc, 'main', HTMLElement);
    if (main !== null) {
        fillRows(main, env);
    }
}

export function bootGroups(doc: Document, e2eScript: PinnedScript, dmScript: PinnedScript, host: GroupHost): void {
    const env = dmEnvironment(pinnedWorkerFactory(dmScript, 'doxland-dm'));
    const page = readKeyring();
    if (env === null || page === null) {
        return;
    }
    const e2e = pinnedWorkerFactory(e2eScript, 'doxland-e2e');
    const run = (): void => {
        if (!host.signal.aborted) {
            startGroups(doc, env, host);
        }
    };
    void unlockOrPrompt(doc, e2e, page, run);
}
