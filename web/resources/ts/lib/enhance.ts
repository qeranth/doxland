import { currentFragment } from './fragment';

const MAX_CONFIRM_CHARS = 500;
const boundForms = new WeakSet<HTMLFormElement>();
const boundLinks = new WeakSet<HTMLAnchorElement>();
const boundConfirms = new WeakSet<HTMLElement>();

export function withFragment(url: string, fragment: string): string {
    const hash = url.indexOf('#');
    const base = hash === -1 ? url : url.slice(0, hash);
    return base + fragment;
}

function sameOriginHttp(url: string): URL | null {
    try {
        const parsed = new URL(url, location.href);
        return (parsed.protocol === 'http:' || parsed.protocol === 'https:') && parsed.origin === location.origin ? parsed : null;
    } catch {
        return null;
    }
}

function refreshLink(link: HTMLAnchorElement): void {
    const href = link.getAttribute('href') ?? '';
    const target = sameOriginHttp(href);
    if (target === null) {
        return;
    }
    link.setAttribute('href', withFragment(href, currentFragment()));
}

export function bindKeepFragment(root: ParentNode): void {
    for (const form of root.querySelectorAll('form[data-keep-fragment]')) {
        if (!(form instanceof HTMLFormElement) || boundForms.has(form)) {
            continue;
        }
        boundForms.add(form);
        form.addEventListener('submit', () => {
            const action = form.getAttribute('action') ?? location.pathname;
            if (sameOriginHttp(action) !== null) {
                form.setAttribute('action', withFragment(action, currentFragment()));
            }
        });
    }
    for (const link of root.querySelectorAll('a[data-keep-fragment]')) {
        if (!(link instanceof HTMLAnchorElement) || boundLinks.has(link)) {
            continue;
        }
        boundLinks.add(link);
        refreshLink(link);
        for (const type of ['pointerdown', 'focus', 'mouseover', 'contextmenu']) {
            link.addEventListener(type, () => {
                refreshLink(link);
            });
        }
    }
    const fragment = currentFragment(true);
    for (const node of root.querySelectorAll('[data-fragment-url]')) {
        if (!(node instanceof HTMLElement)) {
            continue;
        }
        const base = node.dataset['fragmentUrl'] !== undefined && node.dataset['fragmentUrl'] !== '' ? node.dataset['fragmentUrl'] : node.textContent.trim();
        const target = sameOriginHttp(base);
        if (target === null || fragment === '') {
            continue;
        }
        const full = withFragment(target.href, fragment);
        node.textContent = full;
        if (node instanceof HTMLAnchorElement) {
            node.setAttribute('href', full);
        }
    }
}

export function bindConfirm(root: ParentNode): void {
    for (const node of root.querySelectorAll('[data-confirm]')) {
        if (!(node instanceof HTMLElement) || boundConfirms.has(node)) {
            continue;
        }
        const text = (node.dataset['confirm'] ?? '').slice(0, MAX_CONFIRM_CHARS);
        if (text === '') {
            continue;
        }
        boundConfirms.add(node);
        node.addEventListener('click', (event) => {
            if (!confirm(text)) {
                event.preventDefault();
                event.stopImmediatePropagation();
            }
        });
    }
}
