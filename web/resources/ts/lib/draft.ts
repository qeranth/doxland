import { field, linkButton, notice, queryAll } from './dom';
import { t } from './i18n';
import { utf8Length } from './counter';

export const DRAFT_KEY = 'doxland:draft:new:v1';
const MAX_DRAFT_BYTES = 2_097_152;
const PROBE_KEY = 'doxland:draft:probe';

export interface Draft {
    readonly title: string;
    readonly content: string;
    readonly display: string;
    readonly syntax: string;
    readonly expiry: string;
    readonly visibility: string;
    readonly maxViews: string;
    readonly comments: boolean;
    readonly burn: boolean;
}

const MAX_VIEWS = /^(?:|[1-9][0-9]{0,3})$/;
const DISPLAYS = ['', 'auto', 'text', 'code'];

const TEXT_FIELDS = ['title', 'content', 'syntax', 'expiry', 'visibility'] as const;
const clearingForms = new WeakSet<HTMLFormElement>();

function storage(): Storage | null {
    try {
        return typeof sessionStorage === 'object' ? sessionStorage : null;
    } catch {
        return null;
    }
}

export function parseDraft(raw: string | null): Draft | null {
    if (raw === null || raw.length > MAX_DRAFT_BYTES * 2) {
        return null;
    }
    let value: unknown;
    try {
        value = JSON.parse(raw);
    } catch {
        return null;
    }
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const out: Record<string, string> = {};
    for (const name of TEXT_FIELDS) {
        const item: unknown = Reflect.get(value, name);
        if (typeof item !== 'string') {
            return null;
        }
        out[name] = item;
    }
    const comments: unknown = Reflect.get(value, 'comments');
    const burn: unknown = Reflect.get(value, 'burn');
    const maxViews: unknown = Reflect.get(value, 'maxViews') ?? '';
    const display: unknown = Reflect.get(value, 'display') ?? '';
    if (typeof comments !== 'boolean' || typeof burn !== 'boolean' || typeof maxViews !== 'string' || !MAX_VIEWS.test(maxViews) || typeof display !== 'string' || !DISPLAYS.includes(display)) {
        return null;
    }
    return {
        title: out['title'] ?? '',
        content: out['content'] ?? '',
        display,
        syntax: out['syntax'] ?? '',
        expiry: out['expiry'] ?? '',
        visibility: out['visibility'] ?? '',
        maxViews,
        comments,
        burn,
    };
}

export function loadDraft(): Draft | null {
    try {
        return parseDraft(storage()?.getItem(DRAFT_KEY) ?? null);
    } catch {
        return null;
    }
}

function saveDraft(draft: Draft): void {
    try {
        if (utf8Length(draft.content) > MAX_DRAFT_BYTES || (draft.content === '' && draft.title === '')) {
            storage()?.removeItem(DRAFT_KEY);
            return;
        }
        storage()?.setItem(DRAFT_KEY, JSON.stringify(draft));
    } catch {
        clearDraft();
    }
}

function clearDraft(): void {
    try {
        storage()?.removeItem(DRAFT_KEY);
    } catch {
        return;
    }
}

export function bindDraftClearing(root: ParentNode): void {
    for (const form of queryAll(root, 'form[data-clear-drafts]', HTMLFormElement)) {
        if (clearingForms.has(form)) {
            continue;
        }
        clearingForms.add(form);
        form.addEventListener('submit', (event) => {
            if (!event.defaultPrevented) {
                clearDraft();
            }
        });
    }
}

interface DraftFields {
    readonly form: HTMLFormElement;
    readonly title: HTMLInputElement | null;
    readonly content: HTMLTextAreaElement;
    readonly maxViews: HTMLInputElement | null;
    readonly comments: HTMLInputElement | null;
    readonly burn: HTMLInputElement | null;
}

function fieldsOf(form: HTMLFormElement, content: HTMLTextAreaElement): DraftFields {
    const title = form.querySelector('input#title');
    return {
        form,
        title: title instanceof HTMLInputElement ? title : field(form, 'title', HTMLInputElement),
        content,
        maxViews: field(form, 'max_views', HTMLInputElement),
        comments: field(form, 'comments_enabled', HTMLInputElement),
        burn: field(form, 'burn_after_read', HTMLInputElement),
    };
}

function choices(form: HTMLFormElement, name: string): (HTMLInputElement | HTMLSelectElement)[] {
    const out: (HTMLInputElement | HTMLSelectElement)[] = [];
    for (const control of form.elements) {
        if ((control instanceof HTMLInputElement && control.type === 'radio') || control instanceof HTMLSelectElement) {
            if (control.name === name) {
                out.push(control);
            }
        }
    }
    return out;
}

function namedValue(form: HTMLFormElement, name: string): string {
    for (const control of choices(form, name)) {
        if (control instanceof HTMLSelectElement || control.checked) {
            return control.value;
        }
    }
    return '';
}

function setNamed(form: HTMLFormElement, name: string, value: string): void {
    for (const control of choices(form, name)) {
        if (control.disabled) {
            continue;
        }
        if (control instanceof HTMLSelectElement) {
            if ([...control.options].some((option) => option.value === value && !option.disabled)) {
                control.value = value;
                control.dispatchEvent(new Event('change', { bubbles: true }));
            }
        } else if (control.value === value && !control.checked) {
            control.checked = true;
            control.dispatchEvent(new Event('change', { bubbles: true }));
        }
    }
}

function readDraft(fields: DraftFields): Draft {
    const display = namedValue(fields.form, 'display');
    return {
        title: fields.title?.value ?? '',
        content: fields.content.value,
        display: DISPLAYS.includes(display) ? display : '',
        syntax: namedValue(fields.form, 'syntax'),
        expiry: namedValue(fields.form, 'expiry'),
        visibility: namedValue(fields.form, 'visibility'),
        maxViews: fields.maxViews !== null && !fields.maxViews.disabled && MAX_VIEWS.test(fields.maxViews.value) ? fields.maxViews.value : '',
        comments: fields.comments?.checked ?? true,
        burn: fields.burn?.checked ?? false,
    };
}

function writeDraft(fields: DraftFields, draft: Draft): void {
    if (fields.title !== null) {
        fields.title.value = draft.title.slice(0, fields.title.maxLength > 0 ? fields.title.maxLength : undefined);
    }
    fields.content.value = draft.content;
    setNamed(fields.form, 'visibility', draft.visibility);
    setNamed(fields.form, 'display', draft.display);
    setNamed(fields.form, 'syntax', draft.syntax);
    setNamed(fields.form, 'expiry', draft.expiry);
    if (fields.comments !== null) {
        fields.comments.checked = draft.comments;
    }
}

export function saveDraftFor(draft: Draft): boolean {
    saveDraft(draft);
    return loadDraft() !== null;
}

export interface DraftBinding {
    flush(): void;
    clear(): void;
    unsaved(): boolean;
}

function storable(): boolean {
    const store = storage();
    if (store === null) {
        return false;
    }
    try {
        store.setItem(PROBE_KEY, '1');
        store.removeItem(PROBE_KEY);
        return true;
    } catch {
        return false;
    }
}

export function bindDraft(form: HTMLFormElement, content: HTMLTextAreaElement, encrypting: () => boolean, onRestore: () => void, signal: AbortSignal | null = null): DraftBinding {
    const fields = fieldsOf(form, content);
    const options = signal === null ? {} : { signal };
    let committed = false;
    const publicChoice = (): boolean => !encrypting() && namedValue(form, 'visibility') === 'public';
    const typed = (): boolean => content.value !== '' || (fields.title?.value ?? '') !== '';
    const flush = (): void => {
        if (committed) {
            return;
        }
        if (publicChoice()) {
            saveDraft(readDraft(fields));
        } else {
            clearDraft();
        }
    };
    form.addEventListener(
        'change',
        () => {
            if (!publicChoice()) {
                clearDraft();
            }
        },
        options,
    );
    addEventListener('pagehide', flush, options);

    const pristine = !typed();
    const stored = loadDraft();
    if (pristine && stored !== null && stored.visibility === 'public' && !encrypting()) {
        writeDraft(fields, stored);
        onRestore();
        const banner = notice('info', t('draftRestored'), [
            linkButton(t('draftDiscard'), () => {
                clearDraft();
                form.reset();
                banner.remove();
                onRestore();
            }),
        ]);
        form.before(banner);
    } else if (stored !== null && stored.visibility !== 'public') {
        clearDraft();
    }

    return {
        flush,
        clear: () => {
            committed = true;
            clearDraft();
        },
        unsaved: () => !committed && publicChoice() && typed() && !storable(),
    };
}
