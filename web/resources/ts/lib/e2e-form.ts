import { contentLimit, utf8Length } from './counter';
import { el, field, linkButton } from './dom';
import { cryptoAvailable, failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import type { TaskFailure, WireCost, WireInput, WireKeys, WireVault } from './e2e-protocol';
import { maxPlaintextBytes } from './e2e-size';
import { failureText, nowSeconds, plainControls, ProgressBox, show } from './e2e-ui';
import { readFormat, sealedHint, writeFormat } from './format-controls';
import { formatFragment, linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { t } from './i18n';
import { islandText } from './islands';
import type { Preparer } from './submit-gate';
import { findWho, WhoController, type WhoMode } from './who';

const ARMORED = /^RFhFMg[A-Za-z0-9_-]+$/;
const SEALED_FIELDS = 'data-sealed-fields';
const SEALED_NAME = 'data-sealed-name';
const SEALED_REPLACES = '[name=content], [name=title], [name=display], [name=syntax], [name=vault_entry]';

export const PASSWORD_COST: WireCost = { m: 65_536, t: 3 };

const EXPIRY_SECONDS: Readonly<Record<string, number>> = {
    never: 0,
    '10m': 600,
    '1h': 3600,
    '1d': 86_400,
    '1w': 604_800,
    '1M': 2_592_000,
    '1y': 31_536_000,
};

export function sealedExpiry(choice: string, now: number, previous: number): number {
    if (choice === 'keep') {
        return previous;
    }
    const seconds = EXPIRY_SECONDS[choice];
    return seconds === undefined || seconds === 0 ? 0 : now + seconds;
}

export function looksSealed(text: string): boolean {
    return text.startsWith('{"v":1,') || ARMORED.test(text);
}

interface Sealed {
    readonly key: string;
    readonly armored: string;
    readonly fragment: string;
    readonly entry: string | null;
    readonly keys: WireKeys;
    readonly id: string;
    readonly titleRecord: string;
}

export interface SealedRevision {
    readonly keys: WireKeys;
    readonly id: string;
    readonly fragment: string;
    readonly titleRecord: string;
    readonly revision: number;
}

export interface SealSource {
    sealedRevision(): SealedRevision | null;
}

function actionWithoutFragment(form: HTMLFormElement): string {
    const action = form.getAttribute('action') ?? '';
    const base = action === '' ? location.pathname : action;
    const hash = base.indexOf('#');
    return hash === -1 ? base : base.slice(0, hash);
}

function hidden(name: string, value: string): HTMLInputElement {
    return el('input', { attrs: { type: 'hidden', name, value } });
}

function expiryChoice(form: HTMLFormElement): string {
    return field(form, 'expiry', HTMLSelectElement)?.value ?? 'never';
}

export class EncryptController implements Preparer, SealSource {
    readonly order = 10;
    private prepared: Sealed | null = null;
    private applied: Sealed | null = null;
    private readonly baseAction: string;
    private readonly progress: ProgressBox;
    private readonly listeners: ((on: boolean) => void)[] = [];
    private readonly contentMax: number;
    private readonly encrypted: HTMLInputElement;
    private wasProtected: boolean | null = null;

    constructor(
        private readonly form: HTMLFormElement,
        private readonly content: HTMLTextAreaElement,
        private readonly title: HTMLInputElement | null,
        private readonly who: WhoController,
        private readonly statusLine: HTMLElement | null,
        private readonly worker: WorkerFactory,
        private readonly intel: WorkerFactory | null,
        private readonly vault: () => WireVault | null,
    ) {
        this.baseAction = actionWithoutFragment(form);
        this.contentMax = contentLimit(form);
        this.progress = new ProgressBox(null, null, null, statusLine);
        const existing = field(form, 'encrypted', HTMLInputElement);
        this.encrypted = existing !== null && existing.type === 'hidden' ? existing : hidden('encrypted', '0');
        if (this.encrypted !== existing) {
            form.append(this.encrypted);
        }
        this.encrypted.value = '0';
        for (const type of ['input', 'change']) {
            form.addEventListener(type, () => {
                this.prepared = null;
            });
        }
        who.onChange(() => {
            this.sync();
        });
    }

    get enabled(): boolean {
        return this.who.protected();
    }

    onToggle(listener: (on: boolean) => void): void {
        this.listeners.push(listener);
    }

    limit(): number {
        return this.enabled ? maxPlaintextBytes(this.contentMax) : this.contentMax;
    }

    status(): HTMLElement | null {
        return this.statusLine;
    }

    private fingerprint(): string {
        const format = readFormat(this.form);
        return JSON.stringify([this.content.value, this.title?.value ?? '', format.display, format.syntax, expiryChoice(this.form), this.who.choice(), this.who.password()?.value ?? null]);
    }

    ready(): boolean {
        return !this.enabled || (this.applied !== null && this.applied.key === this.fingerprint());
    }

    private passwordProblem(): boolean {
        const password = this.who.password();
        if (password === null) {
            return false;
        }
        if (password.value === '') {
            show(this.statusLine, 'error', t('e2ePassphraseNeeded'));
            this.who.focusPassword(false);
            return true;
        }
        if (password.repeat !== null && password.repeat !== password.value) {
            show(this.statusLine, 'error', t('e2ePassphraseMismatch'));
            this.who.focusPassword(true);
            return true;
        }
        return false;
    }

    async prepare(): Promise<boolean> {
        if (this.ready()) {
            return true;
        }
        const key = this.fingerprint();
        if (this.prepared !== null && this.prepared.key === key) {
            return true;
        }
        const plaintext = this.content.value;
        if (utf8Length(plaintext) > this.limit()) {
            show(this.statusLine, 'error', t('e2eTooLargeForRank'));
            this.content.focus();
            return false;
        }
        if (this.passwordProblem()) {
            return false;
        }
        const secret = this.who.password()?.value ?? null;
        const title = this.title?.value ?? '';
        this.content.readOnly = true;
        this.progress.update(t('e2eEncrypting'));
        const syntax = await sealedHint(readFormat(this.form), this.intel, plaintext, title);
        if (syntax === null || this.fingerprint() !== key) {
            this.content.readOnly = false;
            show(this.statusLine, 'info', t('e2eCancelledSeal'));
            return false;
        }
        const input: WireInput = { content: plaintext, title, syntax, expiresAt: sealedExpiry(expiryChoice(this.form), nowSeconds(), 0), burnAfterRead: this.who.choice().burn };
        const task = startTask(this.worker, { type: 'seal_first', input, mode: secret === null ? 1 : 2, passphrase: secret, cost: secret === null ? null : PASSWORD_COST, vault: this.vault() }, 'sealed', (message) => {
            this.progress.report(message);
        });
        this.progress.attach(task);
        this.progress.update(t('e2eEncrypting'));
        try {
            const result = await task.result;
            if (this.fingerprint() !== key) {
                return false;
            }
            this.prepared = { key, armored: result.armored, fragment: result.fragment, entry: result.entry, keys: result.keys, id: result.id, titleRecord: result.titleRecord };
            show(this.statusLine, 'info', t('e2eSealed'));
            return true;
        } catch (error) {
            this.describe(failureOfTask(error));
            return false;
        } finally {
            this.progress.done();
            this.content.readOnly = false;
        }
    }

    sealedRevision(): SealedRevision | null {
        const key = this.fingerprint();
        const sealed = this.prepared?.key === key ? this.prepared : this.applied?.key === key ? this.applied : null;
        return this.enabled && sealed !== null ? { keys: sealed.keys, id: sealed.id, fragment: sealed.fragment, titleRecord: sealed.titleRecord, revision: 0 } : null;
    }

    apply(): boolean {
        if (!this.enabled) {
            this.encrypted.value = '0';
            this.form.setAttribute('action', this.baseAction);
            return this.form.querySelector(`[${SEALED_FIELDS}]`) === null;
        }
        const sealed = this.applied !== null && this.applied.key === this.fingerprint() ? this.applied : this.prepared;
        if (sealed === null || sealed.key !== this.fingerprint()) {
            show(this.statusLine, 'error', t('e2eSealFailed'));
            return false;
        }
        this.form.querySelector(`[${SEALED_FIELDS}]`)?.remove();
        const box = el('div', { attrs: { [SEALED_FIELDS]: '' } }, [hidden('content', sealed.armored), hidden('title', ''), hidden('display', 'auto'), hidden('syntax', 'text'), ...(sealed.entry === null ? [] : [hidden('vault_entry', sealed.entry)])]);
        box.hidden = true;
        this.form.append(box);
        for (const control of this.form.querySelectorAll(SEALED_REPLACES)) {
            if (box.contains(control)) {
                continue;
            }
            const name = control.getAttribute('name') ?? '';
            if (name === 'display' || name === 'syntax') {
                control.setAttribute(`data-e2e-${name}`, '');
            }
            control.setAttribute(SEALED_NAME, name);
            control.removeAttribute('name');
        }
        this.encrypted.value = '1';
        this.form.setAttribute('action', `${this.baseAction}${formatFragment({ secret: [sealed.fragment], lines: null, hide: false })}`);
        if (!this.sealedOnly(sealed.armored)) {
            this.reset();
            show(this.statusLine, 'error', t('e2eSealFailed'));
            return false;
        }
        this.applied = sealed;
        this.prepared = null;
        this.who.clearPassword();
        return true;
    }

    private sealedOnly(armored: string): boolean {
        const data = new FormData(this.form);
        const contents = data.getAll('content');
        const titles = data.getAll('title');
        const single = ['display', 'syntax', 'encrypted'].every((name) => data.getAll(name).length === 1);
        return single && contents.length === 1 && contents[0] === armored && titles.length === 1 && titles[0] === '' && data.get('encrypted') === '1' && !data.has('password') && this.content.name === '' && (this.title === null || this.title.name === '');
    }

    reset(): void {
        this.form.querySelector(`[${SEALED_FIELDS}]`)?.remove();
        for (const control of this.form.querySelectorAll(`[${SEALED_NAME}]`)) {
            const name = control.getAttribute(SEALED_NAME) ?? '';
            control.removeAttribute(SEALED_NAME);
            control.removeAttribute(`data-e2e-${name}`);
            control.setAttribute('name', name);
        }
        this.encrypted.value = '0';
        this.form.setAttribute('action', this.baseAction);
        this.applied = null;
        this.sync();
    }

    fill(text: string, title: string, hint: string): void {
        this.content.value = text;
        if (this.title !== null) {
            this.title.value = title;
        }
        writeFormat(this.form, hint);
        this.content.dispatchEvent(new Event('input', { bubbles: true }));
    }

    sync(): void {
        const on = this.enabled;
        if (on) {
            this.content.removeAttribute('name');
            this.title?.removeAttribute('name');
            plainControls([this.content, this.title]);
        } else {
            this.content.name = 'content';
            if (this.title !== null) {
                this.title.name = 'title';
            }
        }
        this.prepared = null;
        if (on !== this.wasProtected) {
            this.wasProtected = on;
            for (const listener of this.listeners) {
                listener(on);
            }
        }
    }

    private describe(failure: TaskFailure | null): void {
        if (failure === null) {
            show(this.statusLine, 'info', t('e2eCancelledSeal'));
            return;
        }
        show(this.statusLine, 'error', failure.error === 'failed' ? t('e2eSealFailed') : failureText(failure, 'key_passphrase', maxPlaintextBytes(this.contentMax)));
    }
}

export interface EncryptOptions {
    readonly mode: WhoMode;
    readonly vault?: () => WireVault | null;
}

export function bindEncryptForm(form: HTMLFormElement, worker: WorkerFactory, intel: WorkerFactory | null, options: EncryptOptions): EncryptController | null {
    const parts = findWho(form);
    const content = form.querySelector('textarea#content');
    const title = form.querySelector('input#title');
    if (parts === null || !(content instanceof HTMLTextAreaElement)) {
        return null;
    }
    const who = new WhoController(parts, cryptoAvailable(), options.mode);
    const status = form.querySelector('[data-form-status]');
    const controller = new EncryptController(form, content, title instanceof HTMLInputElement ? title : null, who, status instanceof HTMLElement ? status : null, worker, intel, options.vault ?? (() => null));
    who.start();
    return controller;
}

function unlockRow(status: HTMLElement | null, onSubmit: (passphrase: string) => void): HTMLElement {
    const input = el('input', { attrs: { type: 'password', id: 'e2e-source-pass', autocomplete: 'off', spellcheck: 'false', autocapitalize: 'off', autocorrect: 'off', maxlength: '1024' } });
    const submit = linkButton(t('e2eDecrypt'), () => {
        const value = input.value;
        input.value = '';
        if (value === '') {
            input.focus();
            return;
        }
        onSubmit(value);
    });
    const row = el('div', { className: 'row', attrs: { 'data-e2e-source-unlock': '' } }, [el('label', { text: t('e2eSourcePassphrase'), attrs: { for: 'e2e-source-pass' } }), input, submit]);
    input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') {
            event.preventDefault();
            submit.click();
        }
    });
    status?.after(row);
    input.focus();
    return row;
}

export interface SourceOptions {
    readonly armored: string;
    readonly fragment: string;
    readonly onOpened: (content: string, title: string, syntax: string) => void;
    readonly busy: string;
    readonly done: string;
    readonly status: HTMLElement | null;
}

export function openSource(worker: WorkerFactory, options: SourceOptions): void {
    let row: HTMLElement | null = null;
    const attempt = (passphrase: string | null): void => {
        const progress = new ProgressBox(null, null, null, options.status);
        const task = startTask(
            worker,
            { type: 'open', envelopes: [options.armored], revisions: [null], fragment: options.fragment, passphrase, now: nowSeconds(), comments: [], history: null, keep: false, vault: null },
            'opened',
            (message) => {
                progress.report(message);
            },
        );
        progress.attach(task);
        progress.update(options.busy);
        task.result.then(
            (result) => {
                progress.done();
                row?.remove();
                const [document] = result.documents;
                if (document === undefined) {
                    show(options.status, 'error', t('e2eFailed'));
                    return;
                }
                options.onOpened(document.content, document.title, document.syntax);
                show(options.status, 'ok', options.done);
            },
            (error: unknown) => {
                progress.done();
                const failure = failureOfTask(error);
                if (failure === null) {
                    show(options.status, 'info', t('e2eCancelledOpen'), [linkButton(t('e2eRetry'), () => attempt(passphrase))]);
                    return;
                }
                if (failure.error === 'need_passphrase' || (failure.error === 'failed' && passphrase !== null)) {
                    show(options.status, failure.error === 'failed' ? 'error' : 'info', failure.error === 'failed' ? t('e2eFailed') : t('e2eNeedPassphrase'));
                    row?.remove();
                    row = unlockRow(options.status, (value) => attempt(value));
                    return;
                }
                show(options.status, 'error', failureText(failure, 'v1'));
            },
        );
    };
    attempt(null);
}

export function readSourceFragment(): string {
    rememberLink(location.hash);
    const fragment = linkFragment();
    const lines = parseFragment(location.hash).lines;
    history.replaceState(history.state, '', `${location.pathname}${formatFragment({ secret: [], lines, hide: false })}`);
    return fragment;
}

export function restoreReturned(controller: EncryptController, content: HTMLTextAreaElement, worker: WorkerFactory): boolean {
    const armored = content.value;
    if (!looksSealed(armored)) {
        return false;
    }
    content.value = '';
    if (secretItem(parseFragment(linkFragment())) === null) {
        show(controller.status(), 'error', t('e2eRestoreFailed'));
        return true;
    }
    openSource(worker, {
        armored,
        fragment: readSourceFragment(),
        busy: t('e2eRestoring'),
        done: t('e2eRestored'),
        status: controller.status(),
        onOpened: (text, title, syntax) => {
            controller.fill(text, title, syntax);
        },
    });
    return true;
}

export function bindFork(form: HTMLFormElement, controller: EncryptController, worker: WorkerFactory): boolean {
    if (!form.hasAttribute('data-e2e-fork')) {
        return false;
    }
    const armored = islandText('doxland-e2e-fork-envelope', 2_797_931);
    if (armored === null) {
        show(controller.status(), 'error', t('e2eFailed'));
        return true;
    }
    const fragment = readSourceFragment();
    if (secretItem(parseFragment(fragment)) === null) {
        show(controller.status(), 'error', t('e2eNoKey'));
        return true;
    }
    openSource(worker, {
        armored,
        fragment,
        busy: t('forkDecrypting'),
        done: t('forkReady'),
        status: controller.status(),
        onOpened: (text, title, syntax) => {
            controller.fill(text, title, syntax);
        },
    });
    return true;
}
