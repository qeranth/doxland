import { query, queryAll } from './dom';
import { failureOfTask, startTask, type WorkerFactory } from './e2e-client';
import { failureText, plainControls, show } from './e2e-ui';
import type { EncryptedView } from './e2e-view';
import { t } from './i18n';
import { gateFor, type Preparer } from './submit-gate';

interface Sealed {
    readonly text: string;
    readonly armored: string;
}

export class CommentSealer implements Preparer {
    readonly order = 10;
    private sealed: Sealed | null = null;

    constructor(
        private readonly view: EncryptedView,
        private readonly worker: WorkerFactory,
        private readonly plain: HTMLTextAreaElement,
        private readonly hidden: HTMLInputElement,
        private readonly status: HTMLElement | null,
    ) {
        plainControls([plain]);
        plain.addEventListener('input', () => {
            this.sealed = null;
            this.hidden.value = '';
        });
    }

    ready(): boolean {
        return this.plain.value.trim() === '' || (this.sealed !== null && this.sealed.text === this.plain.value);
    }

    async prepare(): Promise<boolean> {
        if (this.ready()) {
            return true;
        }
        const session = this.view.session();
        if (session === null) {
            show(this.status, 'error', t('e2eCommentWaiting'));
            return false;
        }
        const text = this.plain.value;
        show(this.status, 'info', t('e2eCommentSealing'));
        this.plain.readOnly = true;
        const task = startTask(this.worker, { type: 'seal_comment', paste: session.current, text, keys: session.keys }, 'comment_sealed');
        try {
            const result = await task.result;
            if (this.plain.value !== text) {
                return false;
            }
            this.sealed = { text, armored: result.armored };
            this.status?.replaceChildren();
            return true;
        } catch (error) {
            const failure = failureOfTask(error);
            show(this.status, 'error', failure === null ? t('e2eCancelledSeal') : failureText(failure, session.mode));
            return false;
        } finally {
            this.plain.readOnly = false;
        }
    }

    apply(): boolean {
        if (this.plain.value.trim() === '') {
            this.hidden.value = '';
            return true;
        }
        if (this.sealed === null || this.sealed.text !== this.plain.value) {
            show(this.status, 'error', t('e2eFailed'));
            return false;
        }
        this.hidden.value = this.sealed.armored;
        return true;
    }

    reset(): void {
        this.hidden.value = '';
        this.sealed = null;
    }
}

export function bindEncryptedComments(root: ParentNode, view: EncryptedView, worker: WorkerFactory): CommentSealer[] {
    const sealers: CommentSealer[] = [];
    for (const form of queryAll(root, 'form[data-e2e-comment-form]', HTMLFormElement)) {
        const plain = query(form, 'textarea[data-e2e-plain]', HTMLTextAreaElement);
        const hidden = query(form, 'input[type=hidden][name=body][data-e2e-sealed]', HTMLInputElement);
        if (plain === null || plain.name !== '' || hidden === null) {
            continue;
        }
        hidden.value = '';
        const sealer = new CommentSealer(view, worker, plain, hidden, query(form, '[data-e2e-comment-status]', HTMLElement));
        gateFor(form).addPreparer(sealer);
        sealers.push(sealer);
    }
    return sealers;
}
