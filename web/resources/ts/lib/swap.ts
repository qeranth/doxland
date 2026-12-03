import { tokens } from '../motion/ease';
import { flash } from '../motion/ink';
import { play, reducedMotion, stop } from '../motion/run';
import { queryAll } from './dom';
import { browserFetch, postForm, type Fetcher } from './http';
import { t, tn, type MessageKey } from './i18n';
import { csrfToken, USERNAME } from './islands';
import { toast } from './toast';

const TOASTS: Readonly<Record<string, MessageKey>> = { followed: 'toastFollowed', unfollowed: 'toastUnfollowed', saved: 'toastSaved', unsaved: 'toastUnsaved' };
const SWAP_PATH = /^\/(?:u\/[A-Za-z0-9_]{3,24}\/(?:follow|unfollow)|p\/[0-9A-Za-z]{12}\/(?:bookmark|unbookmark))$/;
const bound = new WeakSet<HTMLElement>();
const OUT_MS = 60;
const IN_MS = 120;

function crossfadePair(from: HTMLFormElement, to: HTMLFormElement, button: HTMLButtonElement | null): void {
    const all = tokens();
    const show = (): void => {
        from.hidden = true;
        stop(from, 'opacity');
        to.hidden = false;
        button?.focus();
        play(to, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: IN_MS, easing: all.fadeEase });
        if (button !== null) {
            flash(button, IN_MS);
        }
    };
    if (reducedMotion()) {
        show();
        return;
    }
    void play(from, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: OUT_MS, easing: all.fadeEase, fill: 'forwards' }).finished.then(show);
}

function actionPath(form: HTMLFormElement): string | null {
    try {
        const url = new URL(form.getAttribute('action') ?? '', location.href);
        return url.origin === location.origin && url.search === '' && url.hash === '' && SWAP_PATH.test(url.pathname) && form.method.toLowerCase() === 'post' ? url.pathname : null;
    } catch {
        return null;
    }
}

function followers(body: unknown): number | null {
    if (typeof body !== 'object' || body === null) {
        return null;
    }
    const value: unknown = Reflect.get(body, 'followers');
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function fieldsOf(form: HTMLFormElement): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [name, value] of new FormData(form)) {
        if (typeof value === 'string' && name !== '_token') {
            out[name] = value;
        }
    }
    return out;
}

function bindPair(doc: Document, root: HTMLElement, fetcher: Fetcher): void {
    const forms = queryAll(root, 'form', HTMLFormElement).filter((form) => form.closest('[data-swap]') === root);
    const [first, second] = forms;
    if (forms.length !== 2 || first === undefined || second === undefined || actionPath(first) === null || actionPath(second) === null || first.hidden === second.hidden) {
        return;
    }
    const name = root.dataset['name'] ?? '';
    let busy = false;
    for (const form of forms) {
        const other = form === first ? second : first;
        form.addEventListener('submit', (event) => {
            const path = actionPath(form);
            if (path === null) {
                return;
            }
            event.preventDefault();
            if (busy) {
                return;
            }
            busy = true;
            void postForm(fetcher, path, fieldsOf(form), csrfToken(), location.origin).then((outcome) => {
                busy = false;
                if (outcome.kind === 'failed') {
                    toast(t('toastFailed'), 'error');
                    return;
                }
                const button = other.querySelector('button');
                crossfadePair(form, other, button instanceof HTMLButtonElement ? button : null);
                const count = outcome.kind === 'ok' ? followers(outcome.body) : null;
                if (count !== null) {
                    for (const node of queryAll(doc, '[data-followers]', HTMLElement)) {
                        node.textContent = tn('followersCount', count);
                    }
                }
                const key = TOASTS[form.dataset['toast'] ?? ''];
                if (key !== undefined) {
                    toast(t(key, { name: USERNAME.test(name) ? name : '' }), 'ok');
                }
            });
        });
    }
}

export function bindSwaps(doc: Document, fetcher: Fetcher = browserFetch): void {
    for (const root of queryAll(doc, '[data-swap]', HTMLElement)) {
        if (!bound.has(root)) {
            bound.add(root);
            bindPair(doc, root, fetcher);
        }
    }
}
