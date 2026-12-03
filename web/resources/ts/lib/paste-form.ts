import { bindCounter, contentLimit, type Counter } from './counter';
import { query } from './dom';
import { bindDraft, type DraftBinding } from './draft';
import type { WorkerFactory } from './e2e-client';
import type { WireVault } from './e2e-protocol';
import { bindEncryptedEdit, type EditController } from './e2e-edit';
import { bindEncryptForm, bindFork, looksSealed, restoreReturned, type EncryptController } from './e2e-form';
import { receiveArt, takeBanner, takeTitle } from './handover';
import { gateFor } from './submit-gate';
import type { WhoMode } from './who';

export type PasteFormKind = 'new' | 'encrypted_edit' | 'plain_edit';

export interface BoundPasteForm {
    readonly kind: PasteFormKind;
    readonly counter: Counter | null;
    readonly form: HTMLFormElement | null;
    readonly encryption: EncryptController | null;
    readonly edit: EditController | null;
    readonly draft: DraftBinding | null;
}

function whoMode(form: HTMLFormElement): WhoMode {
    if (form.hasAttribute('data-e2e-fork')) {
        return 'protected';
    }
    return form.hasAttribute('data-contest-entry') ? 'public' : 'any';
}

function openOptions(form: HTMLFormElement): void {
    const more = form.querySelector('details.more');
    if (!(more instanceof HTMLDetailsElement) || more.open) {
        return;
    }
    let target: Element | null = null;
    try {
        target = location.hash.length > 1 ? form.ownerDocument.getElementById(decodeURIComponent(location.hash.slice(1))) : null;
    } catch {
        target = null;
    }
    if (more.querySelector('[aria-invalid="true"]') !== null || (target !== null && more.contains(target))) {
        more.open = true;
    }
}

function bindNew(form: HTMLFormElement, content: HTMLTextAreaElement, e2e: WorkerFactory, intel: WorkerFactory, vault: () => WireVault | null, signal: AbortSignal | null): BoundPasteForm {
    const gate = gateFor(form);
    const title = form.querySelector('input#title');
    const returned = looksSealed(content.value);
    const encryption = bindEncryptForm(form, e2e, intel, { mode: whoMode(form), vault });
    if (encryption !== null) {
        gate.addPreparer(encryption);
    }
    const plainLimit = contentLimit(form);
    const counter = bindCounter(content, () => encryption?.limit() ?? plainLimit);
    const draft = bindDraft(
        form,
        content,
        () => encryption?.enabled ?? false,
        () => {
            counter.update();
        },
        signal,
    );
    gate.onCommit(() => {
        draft.clear();
    });
    if (encryption !== null) {
        encryption.onToggle(() => {
            counter.update();
        });
        if (!bindFork(form, encryption, e2e) && returned) {
            restoreReturned(encryption, content, e2e);
        }
    }
    takeTitle(title instanceof HTMLInputElement ? title : null);
    takeBanner(content);
    receiveArt(content);
    openOptions(form);
    return { kind: 'new', counter, form, encryption, edit: null, draft };
}

export function bindPasteForms(root: ParentNode, e2e: WorkerFactory, intel: WorkerFactory, vault: () => WireVault | null = () => null, signal: AbortSignal | null = null): BoundPasteForm | null {
    const form = query(root, 'form[data-e2e]', HTMLFormElement);
    const content = form?.querySelector('textarea#content');
    if (form !== null && content instanceof HTMLTextAreaElement) {
        return bindNew(form, content, e2e, intel, vault, signal);
    }
    const edit = query(root, 'form[data-e2e-edit]', HTMLFormElement);
    if (edit !== null) {
        const controller = bindEncryptedEdit(edit, e2e, intel);
        const plaintext = query(edit, 'textarea#content[data-e2e-plain]', HTMLTextAreaElement);
        return { kind: 'encrypted_edit', counter: controller === null || plaintext === null ? null : bindCounter(plaintext, () => controller.limit()), form: edit, encryption: null, edit: controller, draft: null };
    }
    const plain = query(root, 'form.form-paste textarea[name=content]', HTMLTextAreaElement);
    if (plain === null) {
        return null;
    }
    const limit = contentLimit(plain.form);
    return { kind: 'plain_edit', counter: bindCounter(plain, () => limit), form: plain.form, encryption: null, edit: null, draft: null };
}
