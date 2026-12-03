import { linkButton, setNotice, type NoticeType } from './dom';
import type { TaskFailure, TaskProgress } from './e2e-protocol';
import { SITE_CONTENT_MAX_BYTES } from './e2e-size';
import { t, type MessageKey } from './i18n';

export type E2eMode = 'v1' | 'key' | 'key_passphrase' | 'passphrase';

const INPUT_MESSAGES: Readonly<Record<string, MessageKey>> = {
    content: 'e2eInputContent',
    title: 'e2eInputTitle',
    syntax: 'e2eInputSyntax',
    expiry: 'e2eInputExpiry',
    comment: 'e2eInputComment',
    passphrase: 'e2eInputPassphrase',
    passphrase_short: 'e2eInputPassphraseShort',
    params: 'e2eInputParams',
};

export const PASSPHRASE_ONLY_MIN_CHARS = 12;
export const PASSPHRASE_MAX_BYTES = 1024;

export function modeOf(value: string | undefined): E2eMode {
    return value === 'key' || value === 'key_passphrase' || value === 'passphrase' ? value : 'v1';
}

export function needsPassphraseFirst(mode: E2eMode): boolean {
    return mode === 'key_passphrase' || mode === 'passphrase';
}

export function mebibytes(kib: number): number {
    return Math.round(kib / 1024);
}

export function progressText(progress: TaskProgress): string {
    const params = { done: progress.done, total: progress.total, memory: mebibytes(progress.memory), passes: progress.passes };
    switch (progress.phase) {
        case 'kdf':
            return t('e2eProgressKdf', params);
        case 'verify':
            return t('e2eProgressVerify', params);
        case 'decrypt':
            return t('e2eProgressDecrypt', params);
        case 'encrypt':
            return t('e2eProgressEncrypt', params);
        case 'check':
            return t('e2eProgressCheck', params);
        case 'comments':
            return t('e2eProgressComments', params);
        case 'history':
            return t('e2eProgressHistory', params);
    }
}

export function inputText(field: string | null, limit = SITE_CONTENT_MAX_BYTES): string {
    const key = field === null ? undefined : INPUT_MESSAGES[field];
    return key === undefined ? t('e2eInputGeneric') : t(key, { limit, min: PASSPHRASE_ONLY_MIN_CHARS, bytes: PASSPHRASE_MAX_BYTES });
}

export function failureText(failure: TaskFailure, mode: E2eMode, limit = SITE_CONTENT_MAX_BYTES): string {
    switch (failure.error) {
        case 'failed':
            return t('e2eFailed');
        case 'no_key':
            return mode === 'passphrase' ? t('e2eNoAnchor') : t('e2eNoKey');
        case 'bad_link':
            return t('e2eBadLink');
        case 'need_passphrase':
            return t('e2eNeedPassphrase');
        case 'bad_input':
            return inputText(failure.field, limit);
        case 'no_memory':
            return t('e2eNoMemory');
        case 'expired':
            return t('e2eExpired');
        case 'unavailable':
            return t('e2eUnavailable');
    }
}

export class ProgressBox {
    private task: { cancel(): void } | null = null;
    private fallbackCancel: HTMLButtonElement | null = null;

    constructor(
        private readonly box: HTMLElement | null,
        private readonly text: HTMLElement | null,
        private readonly cancelButton: HTMLButtonElement | null,
        private readonly fallback: HTMLElement | null,
    ) {
        cancelButton?.addEventListener('click', (event) => {
            event.preventDefault();
            this.task?.cancel();
        });
    }

    static within(root: ParentNode, fallback: HTMLElement | null): ProgressBox {
        const box = root.querySelector('[data-e2e-progress]');
        const text = root.querySelector('[data-e2e-progress-text]');
        const cancel = root.querySelector('button[data-e2e-cancel]');
        return new ProgressBox(box instanceof HTMLElement ? box : null, text instanceof HTMLElement ? text : null, cancel instanceof HTMLButtonElement ? cancel : null, fallback);
    }

    attach(task: { cancel(): void }): void {
        this.task = task;
        if (this.box !== null) {
            this.box.hidden = false;
            this.box.setAttribute('aria-busy', 'true');
        }
        if (this.cancelButton !== null) {
            this.cancelButton.hidden = false;
        }
    }

    update(message: string): void {
        if (this.text !== null) {
            this.text.textContent = message;
            return;
        }
        if (this.fallback === null) {
            return;
        }
        if (this.task !== null && this.fallbackCancel === null) {
            this.fallbackCancel = linkButton(t('e2eCancel'), () => {
                this.task?.cancel();
            });
        }
        setNotice(this.fallback, 'info', message, this.task === null || this.fallbackCancel === null ? [] : [this.fallbackCancel]);
    }

    report(progress: TaskProgress): void {
        this.update(progressText(progress));
    }

    done(): void {
        this.task = null;
        this.fallbackCancel?.remove();
        if (this.box !== null) {
            this.box.hidden = true;
            this.box.setAttribute('aria-busy', 'false');
        }
        if (this.text !== null) {
            this.text.textContent = '';
        }
    }
}

export function show(node: HTMLElement | null, type: NoticeType, text: string, extra: readonly Node[] = []): void {
    if (node !== null) {
        setNotice(node, type, text, extra);
    }
}

export function nowSeconds(): number {
    return Math.floor(Date.now() / 1000);
}

export function plainControls(controls: readonly (HTMLInputElement | HTMLTextAreaElement | null)[]): void {
    for (const control of controls) {
        if (control === null) {
            continue;
        }
        control.spellcheck = false;
        control.setAttribute('spellcheck', 'false');
        control.setAttribute('autocorrect', 'off');
        control.setAttribute('autocapitalize', 'off');
        control.setAttribute('autocomplete', 'off');
    }
}
