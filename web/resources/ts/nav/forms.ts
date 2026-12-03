import { swapLabel } from '../motion/label';

export type Submitter = HTMLButtonElement | HTMLInputElement;

export interface FormPlan {
    readonly method: 'GET' | 'POST';
    readonly path: string;
    readonly query: string;
    readonly body: FormData | URLSearchParams | null;
}

const TOKEN_FIELD = '_token';

export function submitterOf(event: SubmitEvent): Submitter | null {
    const submitter = event.submitter;
    return submitter instanceof HTMLButtonElement || submitter instanceof HTMLInputElement ? submitter : null;
}

function override(submitter: Submitter | null, name: 'formaction' | 'formmethod' | 'formenctype' | 'formtarget'): string | null {
    return submitter !== null && submitter.hasAttribute(name) ? submitter.getAttribute(name) : null;
}

export function formData(form: HTMLFormElement, submitter: Submitter | null): FormData {
    try {
        return submitter === null ? new FormData(form) : new FormData(form, submitter);
    } catch {
        const data = new FormData(form);
        if (submitter !== null && submitter.name !== '' && !submitter.disabled) {
            data.append(submitter.name, submitter.value);
        }
        return data;
    }
}

export function urlEncoded(data: FormData): URLSearchParams {
    const out = new URLSearchParams();
    for (const [name, value] of data.entries()) {
        out.append(name, typeof value === 'string' ? value : value.name);
    }
    return out;
}

export function formTarget(form: HTMLFormElement, submitter: Submitter | null, origin: string): URL | null {
    const target = override(submitter, 'formtarget') ?? form.getAttribute('target');
    if (target !== null && target !== '' && target !== '_self') {
        return null;
    }
    const raw = override(submitter, 'formaction') ?? form.getAttribute('action') ?? '';
    try {
        const url = new URL(raw === '' ? location.href : raw, location.href);
        return url.origin === origin && (url.protocol === 'http:' || url.protocol === 'https:') ? url : null;
    } catch {
        return null;
    }
}

export function planForm(form: HTMLFormElement, submitter: Submitter | null, action: URL): FormPlan | null {
    const method = (override(submitter, 'formmethod') ?? form.getAttribute('method') ?? 'get').toLowerCase();
    const enctype = (override(submitter, 'formenctype') ?? form.getAttribute('enctype') ?? 'application/x-www-form-urlencoded').toLowerCase();
    const data = formData(form, submitter);
    if (method === 'get') {
        return { method: 'GET', path: action.pathname, query: urlEncoded(data).toString(), body: null };
    }
    if (method !== 'post') {
        return null;
    }
    if (enctype === 'multipart/form-data') {
        return { method: 'POST', path: action.pathname, query: '', body: data };
    }
    if (enctype === 'application/x-www-form-urlencoded') {
        return { method: 'POST', path: action.pathname, query: '', body: urlEncoded(data) };
    }
    return null;
}

export function withToken(body: FormData | URLSearchParams, token: string): FormData | URLSearchParams {
    if (body instanceof FormData) {
        const copy = new FormData();
        for (const [name, value] of body.entries()) {
            copy.append(name, name === TOKEN_FIELD ? token : value);
        }
        if (!copy.has(TOKEN_FIELD)) {
            copy.append(TOKEN_FIELD, token);
        }
        return copy;
    }
    const copy = new URLSearchParams(body);
    copy.set(TOKEN_FIELD, token);
    return copy;
}

export function freshToken(fragment: DocumentFragment, path: string): string | null {
    for (const form of Array.from(fragment.querySelectorAll('form'))) {
        const action = form.getAttribute('action') ?? '';
        let formPath: string;
        try {
            formPath = new URL(action === '' ? location.href : action, location.href).pathname;
        } catch {
            continue;
        }
        const field = form.querySelector(`input[name="${TOKEN_FIELD}"]`);
        if (formPath === path && field instanceof HTMLInputElement && field.value !== '') {
            return field.value;
        }
    }
    const any = fragment.querySelector(`input[name="${TOKEN_FIELD}"]`);
    return any instanceof HTMLInputElement && any.value !== '' ? any.value : null;
}

export function markPending(submitter: Submitter | null, pending: boolean): void {
    if (submitter === null) {
        return;
    }
    if (pending) {
        submitter.setAttribute('aria-disabled', 'true');
    } else {
        submitter.removeAttribute('aria-disabled');
    }
    if (submitter.querySelector('.w-set > [data-label="working"]') !== null) {
        swapLabel(submitter, pending ? 'working' : 'idle');
    }
}
