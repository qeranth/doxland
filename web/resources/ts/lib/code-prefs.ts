import { queryAll } from './dom';
import { t } from './i18n';
import type { CodePrefs } from './intel-render';
import { toast } from './toast';

type Dimension = 'wrap' | 'numbers';

const PREFS_PATH = '/prefs/code';
const FLAG = /^[01]$/;
const bound = new WeakSet<HTMLFormElement>();

export type Sender = (url: string, init: RequestInit) => Promise<Response>;

export function readPrefs(node: HTMLElement): CodePrefs {
    return { wrap: node.dataset['wrap'] === '1', numbers: node.dataset['numbers'] !== '0' };
}

function holders(doc: Document): HTMLElement[] {
    return queryAll(doc, '.doc-code[data-wrap][data-numbers], [data-e2e-view][data-wrap][data-numbers]', HTMLElement);
}

function inputOf(form: HTMLFormElement, name: Dimension): HTMLInputElement | null {
    const input = form.elements.namedItem(name);
    return input instanceof HTMLInputElement && input.type === 'hidden' && FLAG.test(input.value) ? input : null;
}

function prefsAction(form: HTMLFormElement): string | null {
    try {
        const url = new URL(form.getAttribute('action') ?? '', location.href);
        return url.origin === location.origin && url.pathname === PREFS_PATH && url.search === '' && form.method.toLowerCase() === 'post' ? `${url.origin}${url.pathname}` : null;
    } catch {
        return null;
    }
}

function dimensionOf(form: HTMLFormElement, state: CodePrefs): Dimension | null {
    const declared = form.dataset['codePrefs'];
    if (declared === 'wrap' || declared === 'numbers') {
        return declared;
    }
    const wrap = inputOf(form, 'wrap')?.value === '1';
    const numbers = inputOf(form, 'numbers')?.value === '1';
    if (wrap !== state.wrap && numbers === state.numbers) {
        return 'wrap';
    }
    return numbers !== state.numbers && wrap === state.wrap ? 'numbers' : null;
}

function show(doc: Document, forms: readonly { readonly form: HTMLFormElement; readonly dimension: Dimension }[], state: CodePrefs): void {
    for (const node of holders(doc)) {
        node.dataset['wrap'] = state.wrap ? '1' : '0';
        node.dataset['numbers'] = state.numbers ? '1' : '0';
    }
    for (const { form, dimension } of forms) {
        const on = state[dimension];
        const wrap = inputOf(form, 'wrap');
        const numbers = inputOf(form, 'numbers');
        if (wrap !== null) {
            wrap.value = (dimension === 'wrap' ? !state.wrap : state.wrap) ? '1' : '0';
        }
        if (numbers !== null) {
            numbers.value = (dimension === 'numbers' ? !state.numbers : state.numbers) ? '1' : '0';
        }
        const button = form.querySelector('button[type=submit], button:not([type])');
        if (button instanceof HTMLButtonElement) {
            button.setAttribute('aria-pressed', on ? 'true' : 'false');
        }
    }
}

export function bindCodePrefs(doc: Document, send: Sender = (url, init) => fetch(url, init)): void {
    const [holder] = holders(doc);
    if (holder === undefined) {
        return;
    }
    const initial = readPrefs(holder);
    const forms: { readonly form: HTMLFormElement; readonly dimension: Dimension }[] = [];
    for (const form of queryAll(doc, 'form[data-code-prefs]', HTMLFormElement)) {
        const dimension = dimensionOf(form, initial);
        if (bound.has(form) || dimension === null || prefsAction(form) === null || inputOf(form, 'wrap') === null || inputOf(form, 'numbers') === null) {
            continue;
        }
        bound.add(form);
        forms.push({ form, dimension });
    }
    let busy = false;
    for (const { form } of forms) {
        form.addEventListener('submit', (event) => {
            const action = prefsAction(form);
            const current = holders(doc)[0];
            if (action === null || current === undefined) {
                return;
            }
            event.preventDefault();
            if (busy) {
                return;
            }
            const before = readPrefs(current);
            const body = new URLSearchParams();
            for (const [name, value] of new FormData(form)) {
                if (typeof value === 'string') {
                    body.append(name, value);
                }
            }
            const next = { wrap: body.get('wrap') === '1', numbers: body.get('numbers') === '1' };
            busy = true;
            show(doc, forms, next);
            const revert = (): void => {
                show(doc, forms, before);
                toast(t('toastFailed'), 'error');
            };
            send(action, { method: 'POST', body, credentials: 'same-origin', mode: 'same-origin', redirect: 'manual', cache: 'no-store', referrerPolicy: 'no-referrer' })
                .then(
                    (response) => {
                        if (response.type !== 'opaqueredirect' && (response.status < 300 || response.status > 399)) {
                            revert();
                        }
                    },
                    () => {
                        revert();
                    },
                )
                .finally(() => {
                    busy = false;
                });
        });
    }
}
