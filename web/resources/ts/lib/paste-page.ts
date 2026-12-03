import { clipboardAvailable, copyFeedback } from './clipboard';
import { closeDisclosure, openDisclosure } from './disclose';
import { jumpTo } from './jump';
import { queryAll } from './dom';
import { browserFetch, getJson, sameOriginPath, type Fetcher } from './http';
import { t } from './i18n';
import { toast } from './toast';

const PASTE_PATH = /^\/p\/[0-9A-Za-z]{12}$/;
const NEXT_PATH = /^\/p\/[0-9A-Za-z]{12}\/next$/;
const NEXT_TIMEOUT_MS = 5000;
const MAX_NEXT_BYTES = 256;

export interface ShareHost {
    readonly fragment: () => string;
    readonly share: ((data: ShareData) => Promise<void>) | null;
    readonly copy: (text: string) => Promise<boolean>;
}

const browserShare: ShareHost = {
    fragment: () => '',
    share: typeof navigator === 'object' && typeof navigator.share === 'function' ? (data) => navigator.share(data) : null,
    copy: async (text) => {
        if (!clipboardAvailable()) {
            return false;
        }
        try {
            await navigator.clipboard.writeText(text);
            return true;
        } catch {
            return false;
        }
    },
};

export function shareLink(raw: string, fragment: string): string | null {
    const path = sameOriginPath(raw, PASTE_PATH, location.origin);
    return path === null ? null : `${location.origin}${path}${fragment}`;
}

function aborted(error: unknown): boolean {
    return error instanceof DOMException && error.name === 'AbortError';
}

export function bindShare(doc: Document, host: Partial<ShareHost> = {}): void {
    const env: ShareHost = { ...browserShare, ...host };
    for (const node of queryAll(doc, '[data-share][data-share-url]', HTMLElement)) {
        node.addEventListener('click', (event) => {
            const fragment = env.fragment();
            const url = shareLink(node.dataset['shareUrl'] ?? '', fragment);
            if (url === null) {
                return;
            }
            event.preventDefault();
            const copy = (): void => {
                void env.copy(url).then((ok) => {
                    if (ok) {
                        toast(t(fragment === '' ? 'toastCopiedLink' : 'shareCopied'), 'ok');
                    } else if (node instanceof HTMLAnchorElement) {
                        location.assign(node.href);
                    }
                });
            };
            if (env.share === null) {
                copy();
                return;
            }
            env.share({ url }).catch((error: unknown) => {
                if (!aborted(error)) {
                    copy();
                }
            });
        });
    }
    for (const button of queryAll(doc, 'button[data-share-copy="link"][data-share-url]', HTMLButtonElement)) {
        let busy = false;
        button.addEventListener('click', (event) => {
            event.preventDefault();
            const url = shareLink(button.dataset['shareUrl'] ?? '', '');
            if (url === null || busy) {
                return;
            }
            busy = true;
            void env.copy(url).then((ok) => {
                busy = false;
                if (ok) {
                    copyFeedback(button, !event.isTrusted, t('toastCopiedLink'));
                } else {
                    toast(t('copyManual'), 'info');
                }
            });
        });
    }
}

export function readNext(body: unknown): string | null | undefined {
    if (typeof body !== 'object' || body === null || Array.isArray(body) || Object.keys(body).length !== 1) {
        return undefined;
    }
    const next: unknown = Reflect.get(body, 'next');
    if (next === null) {
        return null;
    }
    return typeof next === 'string' ? (sameOriginPath(next, PASTE_PATH, location.origin) ?? undefined) : undefined;
}

export function bindNext(doc: Document, fetcher: Fetcher = browserFetch): void {
    const link = doc.querySelector('main a[data-next]');
    if (!(link instanceof HTMLAnchorElement)) {
        return;
    }
    const path = sameOriginPath(link.getAttribute('href') ?? '', NEXT_PATH, location.origin);
    if (path === null) {
        return;
    }
    let asked = false;
    const resolve = (): void => {
        if (asked) {
            return;
        }
        asked = true;
        void getJson(fetcher, path, MAX_NEXT_BYTES, location.origin, { timeoutMs: NEXT_TIMEOUT_MS }).then((outcome) => {
            const next = outcome.kind === 'ok' ? readNext(outcome.body) : undefined;
            if (typeof next === 'string') {
                link.setAttribute('href', next);
            }
        });
    };
    for (const type of ['pointerenter', 'focus', 'touchstart']) {
        link.addEventListener(type, resolve, { once: true, passive: true });
    }
}

export function bindAbout(doc: Document): void {
    const about = doc.getElementById('about');
    if (!(about instanceof HTMLDetailsElement)) {
        return;
    }
    const open = (): void => {
        const summary = about.querySelector('summary');
        if (summary instanceof HTMLElement) {
            summary.focus({ preventScroll: true });
        }
        void openDisclosure(about);
        jumpTo(about);
    };
    if (location.hash === '#about') {
        about.open = true;
    }
    for (const link of queryAll(doc, 'a[data-about-open]', HTMLAnchorElement)) {
        link.addEventListener('click', (event) => {
            event.preventDefault();
            const menu = link.closest('details.menu');
            if (menu instanceof HTMLDetailsElement) {
                void closeDisclosure(menu, open);
                return;
            }
            open();
        });
    }
}
