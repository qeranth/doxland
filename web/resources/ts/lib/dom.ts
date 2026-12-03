import { reveal } from './reveal';

export type NoticeType = 'ok' | 'error' | 'info';

const NOTICE_PREFIX: Readonly<Record<NoticeType, string>> = { ok: '[+] ', error: '[!] ', info: '[*] ' };
const NOTICE_CLASSES = ['notice-ok', 'notice-error', 'notice-info'];
const FORBIDDEN_ATTRIBUTE = /^(on|style$|srcdoc$|formaction$|action$|src$|href$)/i;

export interface ElementOptions {
    readonly className?: string;
    readonly text?: string;
    readonly attrs?: Readonly<Record<string, string>>;
}

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, options: ElementOptions = {}, children: readonly Node[] = []): HTMLElementTagNameMap[K] {
    const node = document.createElement(tag);
    if (options.className !== undefined) {
        node.className = options.className;
    }
    for (const [name, value] of Object.entries(options.attrs ?? {})) {
        if (FORBIDDEN_ATTRIBUTE.test(name)) {
            throw new Error('attribute not allowed');
        }
        node.setAttribute(name, value);
    }
    if (options.text !== undefined) {
        node.textContent = options.text;
    }
    for (const child of children) {
        node.append(child);
    }
    return node;
}

const LOCAL_URL = /^(?:blob:|\/(?![/\\]))/;

export function setLocalUrl(node: HTMLAnchorElement | HTMLImageElement, url: string): void {
    if (!LOCAL_URL.test(url)) {
        throw new Error('url not allowed');
    }
    if (node instanceof HTMLImageElement) {
        node.src = url;
    } else {
        node.href = url;
    }
}

export function localImage(url: string, options: ElementOptions = {}): HTMLImageElement {
    const image = el('img', options);
    setLocalUrl(image, url);
    return image;
}

export function linkButton(text: string, onClick: () => void): HTMLButtonElement {
    const button = el('button', { className: 'linkish', text, attrs: { type: 'button' } });
    button.addEventListener('click', (event) => {
        event.preventDefault();
        onClick();
    });
    return button;
}

export function setNotice(node: HTMLElement, type: NoticeType, text: string, extra: readonly Node[] = []): void {
    const appearing = node.hidden && node.isConnected;
    node.classList.add('notice');
    node.classList.remove(...NOTICE_CLASSES);
    node.classList.add(`notice-${type}`);
    node.setAttribute('role', type === 'error' ? 'alert' : 'status');
    node.replaceChildren(document.createTextNode(NOTICE_PREFIX[type] + text));
    for (const child of extra) {
        node.append(' ', child);
    }
    if (appearing) {
        reveal(node);
    } else {
        node.hidden = false;
    }
}

export function notice(type: NoticeType, text: string, extra: readonly Node[] = []): HTMLParagraphElement {
    const node = el('p');
    setNotice(node, type, text, extra);
    return node;
}

export function query<T extends Element>(root: ParentNode, selector: string, kind: abstract new () => T): T | null {
    const node = root.querySelector(selector);
    return node instanceof kind ? node : null;
}

export function queryAll<T extends Element>(root: ParentNode, selector: string, kind: abstract new () => T): T[] {
    const out: T[] = [];
    for (const node of root.querySelectorAll(selector)) {
        if (node instanceof kind) {
            out.push(node);
        }
    }
    return out;
}

export function field<T extends Element>(form: HTMLFormElement, name: string, kind: abstract new () => T): T | null {
    const node = form.elements.namedItem(name);
    return node instanceof kind ? node : null;
}

export function defaultSubmitter(form: HTMLFormElement): HTMLButtonElement | HTMLInputElement | null {
    for (const control of form.elements) {
        if (control instanceof HTMLButtonElement && control.type === 'submit' && !control.disabled) {
            return control;
        }
        if (control instanceof HTMLInputElement && (control.type === 'submit' || control.type === 'image') && !control.disabled) {
            return control;
        }
    }
    return null;
}
