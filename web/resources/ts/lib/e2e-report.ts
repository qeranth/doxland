import { el, linkButton, query } from './dom';
import { cryptoAvailable, failureOfTask, startTask, type RunningTask, type WorkerFactory } from './e2e-client';
import { MAX_ARMOR_CHARS, MAX_COMMENT_ARMOR_CHARS } from './e2e-protocol';
import { failureText, nowSeconds, ProgressBox, show } from './e2e-ui';
import { islandText, readIsland } from './islands';
import { linkFragment, parseFragment, rememberLink, secretItem } from './fragment';
import { t } from './i18n';
import { gateFor, type Preparer } from './submit-gate';
import { fetchBytes, hexBytes, parsePhotoIsland } from './photo-island';
import { startPhotoTask } from './photo-task-client';

const TOKEN = /^(?:[A-Za-z0-9_-]{92}|[A-Za-z0-9_-]{178})$/;
const ATT = /^[0-9a-f]{32}$/;

export interface PhotoTarget {
    readonly manifest: string;
    readonly att: string;
    readonly cap: string;
}

export async function photoToken(worker: WorkerFactory, envelope: string, fragment: string, passphrase: string | null, target: PhotoTarget): Promise<string> {
    const opened = await startTask(worker, { type: 'open', envelopes: [envelope], revisions: [null], fragment, passphrase, now: nowSeconds(), comments: [], history: null, keep: true, vault: null }, 'opened').result;
    const document = opened.documents[0];
    if (opened.keys === null || document === undefined) {
        throw new Error('decrypt');
    }
    const fetched = await fetchBytes(`/e/${target.cap}`, 'ciphertext');
    if (fetched === null) {
        throw new Error('fetch');
    }
    const result = await startPhotoTask(worker, { type: 'photo_token', keys: opened.keys, manifest: target.manifest, envelopeId: document.id, maxCount: 32, att: hexBytes(target.att), envelope: fetched.bytes }, 'photo_token', [fetched.bytes]).result;
    return result.token;
}

export class ReviewAttachment implements Preparer {
    readonly order = 10;
    private task: RunningTask<'token'> | null = null;
    private photoRun = 0;
    private waiting: Promise<boolean> | null = null;
    private passRow: HTMLElement | null = null;
    private readonly progress: ProgressBox;

    constructor(
        private readonly worker: WorkerFactory,
        private readonly toggle: HTMLInputElement,
        private readonly hidden: HTMLInputElement,
        private readonly status: HTMLElement | null,
        private readonly envelope: string,
        private readonly comment: string | null,
        private readonly photo: PhotoTarget | null = null,
    ) {
        this.progress = new ProgressBox(null, null, null, status);
        hidden.value = '';
        toggle.checked = false;
        toggle.addEventListener('change', () => {
            if (toggle.checked) {
                this.build(null);
            } else {
                this.clear();
            }
        });
    }

    ready(): boolean {
        return !this.toggle.checked || TOKEN.test(this.hidden.value);
    }

    async prepare(): Promise<boolean> {
        if (this.ready()) {
            return true;
        }
        if (this.waiting !== null) {
            return this.waiting;
        }
        show(this.status, 'error', t('e2eAttachIncomplete'));
        return false;
    }

    apply(): boolean {
        if (!this.toggle.checked) {
            this.hidden.value = '';
            return true;
        }
        return TOKEN.test(this.hidden.value);
    }

    reset(): void {
        this.clear();
    }

    private clear(): void {
        this.task?.cancel();
        this.task = null;
        this.waiting = null;
        this.hidden.value = '';
        this.toggle.checked = false;
        this.passRow?.remove();
        this.passRow = null;
        this.status?.replaceChildren();
    }

    private askPassphrase(wrong: boolean): void {
        show(this.status, wrong ? 'error' : 'info', wrong ? t('e2eFailed') : t('e2eAttachPassphrase'));
        if (this.passRow !== null) {
            this.passRow.querySelector('input')?.focus();
            return;
        }
        const input = el('input', { attrs: { type: 'password', id: 'e2e-attach-pass', autocomplete: 'off', spellcheck: 'false', autocapitalize: 'off', autocorrect: 'off', maxlength: '1024' } });
        const submit = (): void => {
            const value = input.value;
            input.value = '';
            if (value === '') {
                input.focus();
                return;
            }
            this.build(value);
        };
        input.addEventListener('keydown', (event) => {
            if (event.key === 'Enter') {
                event.preventDefault();
                submit();
            }
        });
        this.passRow = el('div', { className: 'row', attrs: { 'data-e2e-attach-unlock': '' } }, [el('label', { text: t('e2eSourcePassphrase'), attrs: { for: 'e2e-attach-pass' } }), input, linkButton(t('e2eDecrypt'), submit)]);
        this.status?.after(this.passRow);
        input.focus();
    }

    private buildPhoto(target: PhotoTarget, fragment: string, passphrase: string | null): void {
        this.photoRun += 1;
        const run = this.photoRun;
        this.progress.update(t('e2eAttachWorking'));
        this.waiting = photoToken(this.worker, this.envelope, fragment, passphrase, target).then(
            (token) => {
                this.progress.done();
                if (run !== this.photoRun || !this.toggle.checked) {
                    return false;
                }
                this.hidden.value = token;
                show(this.status, 'ok', t('e2eAttachDonePaste'));
                return true;
            },
            (error: unknown) => {
                this.progress.done();
                if (run !== this.photoRun) {
                    return false;
                }
                const failure = failureOfTask(error);
                if (failure !== null && failure.error === 'need_passphrase') {
                    this.askPassphrase(false);
                    return false;
                }
                this.toggle.checked = false;
                this.hidden.value = '';
                show(this.status, 'error', failure === null ? t('photosUnreadable') : failureText(failure, 'key'));
                return false;
            },
        );
    }

    private build(passphrase: string | null): void {
        this.task?.cancel();
        const fragment = parseFragment(linkFragment()).secret.filter((item) => !item.startsWith('h2=')).join('&');
        if (secretItem(parseFragment(fragment)) === null) {
            show(this.status, 'error', t('e2eNoKey'));
            this.toggle.checked = false;
            return;
        }
        if (this.photo !== null) {
            this.buildPhoto(this.photo, fragment, passphrase);
            return;
        }
        const task = startTask(this.worker, { type: 'review_token', envelope: this.envelope, comment: this.comment, fragment, passphrase }, 'token', (message) => {
            this.progress.report(message);
        });
        this.task = task;
        this.progress.attach(task);
        this.progress.update(t('e2eAttachWorking'));
        this.waiting = task.result.then(
            (result) => {
                this.progress.done();
                if (this.task !== task || !this.toggle.checked) {
                    return false;
                }
                this.hidden.value = result.token;
                this.passRow?.remove();
                this.passRow = null;
                show(this.status, 'ok', this.comment === null ? t('e2eAttachDonePaste') : t('e2eAttachDoneComment'));
                return true;
            },
            (error: unknown) => {
                this.progress.done();
                if (this.task !== task) {
                    return false;
                }
                const failure = failureOfTask(error);
                if (failure !== null && (failure.error === 'need_passphrase' || (failure.error === 'failed' && passphrase !== null))) {
                    this.askPassphrase(failure.error === 'failed');
                    return false;
                }
                this.toggle.checked = false;
                this.hidden.value = '';
                show(this.status, failure === null ? 'info' : 'error', failure === null ? t('e2eAttachCancelled') : failureText(failure, 'key'));
                return false;
            },
        );
    }
}

function photoTarget(att: string): PhotoTarget | null {
    const island = parsePhotoIsland(readIsland('doxland-photos', 262_144));
    if (!ATT.test(att) || island === null || island.world !== 'e2e' || island.manifest === null) {
        return null;
    }
    const slot = island.slots.find((item) => item.att === att);
    const cap = slot?.variants.display?.cap;
    return cap === undefined ? null : { manifest: island.manifest, att, cap };
}

export function bindReviewAttachment(root: ParentNode, worker: WorkerFactory): ReviewAttachment | null {
    const fieldset = query(root, '[data-e2e-attach], [data-photo-attach]', HTMLElement);
    const toggle = fieldset === null ? null : query(fieldset, 'input[type=checkbox][data-e2e-attach-toggle], input[type=checkbox][data-photo-attach-toggle]', HTMLInputElement);
    const hidden = query(root, 'input[type=hidden][name=review_token][data-e2e-review-token], input[type=hidden][name=review_token][data-photo-review-token]', HTMLInputElement);
    const form = hidden?.form ?? null;
    const envelope = islandText('doxland-e2e-envelope', MAX_ARMOR_CHARS);
    const comment = islandText('doxland-e2e-comment', MAX_COMMENT_ARMOR_CHARS);
    if (fieldset === null || toggle === null || hidden === null || form === null || envelope === null || !cryptoAvailable()) {
        return null;
    }
    const commentReport = form.elements.namedItem('comment_id') !== null;
    if (commentReport && comment === null) {
        return null;
    }
    rememberLink(location.hash);
    const photoReport = fieldset.hasAttribute('data-photo-attach');
    const photo = photoReport ? photoTarget(fieldset.dataset['att'] ?? '') : null;
    if (photoReport && photo === null) {
        return null;
    }
    const attachment = new ReviewAttachment(worker, toggle, hidden, query(fieldset, '[data-e2e-attach-status], [data-photo-attach-status]', HTMLElement), envelope, commentReport ? comment : null, photo);
    gateFor(form).addPreparer(attachment);
    fieldset.hidden = false;
    if (photo !== null && toggle.defaultChecked) {
        toggle.checked = true;
        toggle.dispatchEvent(new Event('change'));
    }
    return attachment;
}
