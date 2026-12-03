import { contentLimit, utf8Length } from './counter';
import { field, query } from './dom';
import { saveDraftFor } from './draft';
import { cryptoAvailable, failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import { MAX_ARMOR_CHARS, type WireDocument, type WireKeys } from './e2e-protocol';
import { sealedExpiry, type SealedRevision, type SealSource } from './e2e-form';
import { maxPlaintextBytes } from './e2e-size';
import { failureText, nowSeconds, plainControls, ProgressBox, show } from './e2e-ui';
import { linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { formatControls, readFormat, sealedHint, writeFormat } from './format-controls';
import { t } from './i18n';
import { islandText } from './islands';
import { gateFor, type Preparer } from './submit-gate';
import { toast } from './toast';

interface Base {
    readonly armored: string;
    readonly keys: WireKeys;
    readonly document: WireDocument;
}

interface Sealed {
    readonly key: string;
    readonly armored: string;
    readonly keys: WireKeys;
    readonly id: string;
    readonly titleRecord: string;
    readonly revision: number;
}

export interface OpenedBase {
    readonly keys: WireKeys;
    readonly id: string;
}

export type EditState = 'locked' | 'opening' | 'ready' | 'failed';

export class EditController implements Preparer, SealSource {
    readonly order = 10;
    private base: Base | null = null;
    private sealed: Sealed | null = null;
    private shown = '';
    private stateValue: EditState = 'locked';
    private extraChange = '';
    private readonly openedListeners: ((base: OpenedBase) => void)[] = [];
    private readonly progress: ProgressBox;
    private readonly plaintextMax: number;

    constructor(
        private readonly form: HTMLFormElement,
        private readonly worker: WorkerFactory,
        private readonly armored: string,
        private readonly title: HTMLInputElement,
        private readonly content: HTMLTextAreaElement,
        private readonly expiry: HTMLSelectElement | null,
        private readonly hidden: HTMLInputElement,
        private readonly status: HTMLElement | null,
        private readonly unlock: HTMLElement | null,
        private readonly passInput: HTMLInputElement | null,
        private readonly intel: WorkerFactory | null,
    ) {
        this.progress = ProgressBox.within(form, status);
        this.plaintextMax = maxPlaintextBytes(contentLimit(form));
        plainControls([title, content]);
        hidden.value = '';
        for (const type of ['input', 'change']) {
            form.addEventListener(type, () => {
                this.sealed = null;
            });
        }
        query(form, '[data-e2e-unlock-submit]', HTMLButtonElement)?.addEventListener('click', (event) => {
            event.preventDefault();
            this.submitPassphrase();
        });
        passInput?.addEventListener('keydown', (event) => {
            if (event.key === 'Enter') {
                event.preventDefault();
                this.submitPassphrase();
            }
        });
    }

    get state(): EditState {
        return this.stateValue;
    }

    limit(): number {
        return this.plaintextMax;
    }

    onOpened(listener: (base: OpenedBase) => void): void {
        this.openedListeners.push(listener);
        if (this.base !== null) {
            listener({ keys: this.base.keys, id: this.base.document.id });
        }
    }

    markChanged(fingerprint: string): void {
        this.extraChange = fingerprint;
    }

    sealedRevision(): SealedRevision | null {
        return this.sealed !== null && this.sealed.key === this.fingerprint() ? { keys: this.sealed.keys, id: this.sealed.id, fragment: linkFragment(), titleRecord: this.sealed.titleRecord, revision: this.sealed.revision } : null;
    }

    start(): void {
        rememberLink(location.hash);
        if (secretItem(parseFragment(linkFragment())) === null) {
            this.stateValue = 'failed';
            show(this.status, 'error', t('e2eNoKey'));
            return;
        }
        this.open(null);
    }

    ready(): boolean {
        return this.base !== null && (this.unchanged() || (this.sealed !== null && this.sealed.key === this.fingerprint()));
    }

    async prepare(): Promise<boolean> {
        const base = this.base;
        if (base === null) {
            show(this.status, 'error', t('editLocked'));
            return false;
        }
        if (this.ready()) {
            return true;
        }
        if (utf8Length(this.content.value) > this.plaintextMax) {
            show(this.status, 'error', t('e2eTooLargeForRank', { limit: this.plaintextMax }));
            this.content.focus();
            return false;
        }
        const key = this.fingerprint();
        this.content.readOnly = true;
        this.title.readOnly = true;
        this.progress.update(t('editEncrypting'));
        const hint = this.selects() === this.shown ? base.document.syntax : await sealedHint(readFormat(this.form), this.intel, this.content.value, this.title.value);
        if (hint === null || this.fingerprint() !== key) {
            this.content.readOnly = false;
            this.title.readOnly = false;
            show(this.status, 'info', t('e2eCancelledSeal'));
            return false;
        }
        const task = startTask(
            this.worker,
            {
                type: 'seal_next',
                input: {
                    content: this.content.value,
                    title: this.title.value,
                    syntax: hint,
                    expiresAt: sealedExpiry(this.expiry?.value ?? 'keep', nowSeconds(), base.document.expiresAt),
                    burnAfterRead: base.document.burnAfterRead,
                },
                previous: base.armored,
                keys: base.keys,
            },
            'sealed',
            (message) => {
                this.progress.report(message);
            },
        );
        this.progress.attach(task);
        this.progress.update(t('editEncrypting'));
        try {
            const result = await task.result;
            if (this.fingerprint() !== key) {
                return false;
            }
            this.sealed = { key, armored: result.armored, keys: result.keys, id: result.id, titleRecord: result.titleRecord, revision: result.revision };
            show(this.status, 'info', t('e2eSealed'));
            return true;
        } catch (error) {
            const failure = failureOfTask(error);
            show(this.status, failure === null ? 'info' : 'error', failure === null ? t('e2eCancelledSeal') : failure.error === 'failed' ? t('e2eSealFailed') : failureText(failure, 'key', this.plaintextMax));
            return false;
        } finally {
            this.progress.done();
            this.content.readOnly = false;
            this.title.readOnly = false;
        }
    }

    apply(): boolean {
        if (this.base === null) {
            return false;
        }
        if (this.unchanged()) {
            this.hidden.value = '';
            this.hidden.disabled = true;
            return true;
        }
        if (this.sealed === null || this.sealed.key !== this.fingerprint()) {
            show(this.status, 'error', t('e2eFailed'));
            return false;
        }
        this.hidden.disabled = false;
        this.hidden.value = this.sealed.armored;
        return true;
    }

    reset(): void {
        this.hidden.value = '';
        this.hidden.disabled = false;
    }

    private offerPublicCopy(): void {
        const button = query(this.form, 'button[data-publish-copy]', HTMLButtonElement);
        if (button === null || button.dataset['bound'] === '1') {
            if (button !== null) {
                button.hidden = false;
            }
            return;
        }
        button.dataset['bound'] = '1';
        button.hidden = false;
        button.addEventListener('click', (event) => {
            event.preventDefault();
            const format = readFormat(this.form);
            const saved = saveDraftFor({ title: this.title.value, content: this.content.value, display: format.display, syntax: format.syntax, expiry: '', visibility: 'public', maxViews: '', comments: true, burn: false });
            if (!saved) {
                toast(t('toastFailed'), 'error');
                return;
            }
            location.assign('/new');
        });
    }

    private selects(): string {
        const format = readFormat(this.form);
        return JSON.stringify([format.display, format.syntax]);
    }

    private fingerprint(): string {
        return JSON.stringify([this.content.value, this.title.value, this.selects(), this.expiry?.value ?? 'keep', this.extraChange]);
    }

    private unchanged(): boolean {
        const base = this.base;
        if (base === null) {
            return false;
        }
        return (
            this.extraChange === '' &&
            this.content.value === base.document.content &&
            this.title.value === base.document.title &&
            this.selects() === this.shown &&
            (this.expiry?.value ?? 'keep') === 'keep'
        );
    }

    private submitPassphrase(): void {
        if (this.passInput === null || this.stateValue === 'opening' || this.stateValue === 'ready') {
            return;
        }
        const value = this.passInput.value;
        this.passInput.value = '';
        if (value === '') {
            this.passInput.focus();
            return;
        }
        this.open(value);
    }

    private open(passphrase: string | null): void {
        this.stateValue = 'opening';
        const task = startTask(
            this.worker,
            { type: 'open', envelopes: [this.armored], revisions: [null], fragment: linkFragment(), passphrase, now: nowSeconds(), comments: [], history: null, keep: true, vault: null },
            'opened',
            (message) => {
                this.progress.report(message);
            },
        );
        this.progress.attach(task);
        this.progress.update(t('editDecrypting'));
        task.result.then(
            (result) => {
                this.progress.done();
                const [document] = result.documents;
                if (result.version !== 2 || result.keys === null || document === undefined) {
                    this.stateValue = 'failed';
                    show(this.status, 'error', t('e2eFailed'));
                    return;
                }
                this.base = { armored: this.armored, keys: result.keys, document };
                this.title.value = document.title;
                this.content.value = document.content;
                writeFormat(this.form, document.syntax);
                this.shown = this.selects();
                this.title.disabled = false;
                this.content.disabled = false;
                for (const control of formatControls(this.form)) {
                    if (control instanceof HTMLInputElement || control instanceof HTMLSelectElement) {
                        control.disabled = false;
                    }
                }
                if (this.unlock !== null) {
                    this.unlock.hidden = true;
                }
                this.stateValue = 'ready';
                for (const listener of this.openedListeners) {
                    listener({ keys: result.keys, id: document.id });
                }
                this.offerPublicCopy();
                show(this.status, 'ok', t('editReady'));
                this.content.dispatchEvent(new Event('input', { bubbles: true }));
            },
            (error: unknown) => {
                this.progress.done();
                const failure = failureOfTask(error);
                if (failure !== null && (failure.error === 'need_passphrase' || (failure.error === 'failed' && passphrase !== null)) && this.unlock !== null) {
                    this.stateValue = 'locked';
                    show(this.status, failure.error === 'failed' ? 'error' : 'info', failure.error === 'failed' ? t('e2eFailed') : t('e2eNeedPassphrase'));
                    this.unlock.hidden = false;
                    this.passInput?.focus();
                    return;
                }
                this.stateValue = failure === null ? 'locked' : 'failed';
                show(this.status, failure === null ? 'info' : 'error', failure === null ? t('e2eCancelledOpen') : failureText(failure, 'key'));
            },
        );
    }
}

export function bindEncryptedEdit(form: HTMLFormElement, worker: WorkerFactory, intel: WorkerFactory | null): EditController | null {
    if (!form.hasAttribute('data-e2e-edit')) {
        return null;
    }
    const status = query(form, '[data-e2e-status]', HTMLElement);
    const armored = islandText('doxland-e2e-envelope', MAX_ARMOR_CHARS);
    const title = query(form, 'input#title[data-e2e-plain]', HTMLInputElement);
    const content = query(form, 'textarea#content[data-e2e-plain]', HTMLTextAreaElement);
    const hidden = query(form, 'input[type=hidden][name=content][data-e2e-sealed]', HTMLInputElement);
    if (!cryptoAvailable()) {
        show(status, 'error', t('e2eUnavailable'));
        return null;
    }
    if (armored === null || title === null || content === null || title.name !== '' || content.name !== '' || hidden === null) {
        show(status, 'error', t('e2eFailed'));
        return null;
    }
    const unlock = query(form, '[data-e2e-unlock]', HTMLElement);
    const controller = new EditController(
        form,
        worker,
        armored,
        title,
        content,
        field(form, 'expiry', HTMLSelectElement),
        hidden,
        status,
        unlock,
        unlock === null ? null : query(unlock, 'input[type=password]', HTMLInputElement),
        intel,
    );
    gateFor(form).addPreparer(controller);
    controller.start();
    return controller;
}
