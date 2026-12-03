import { el, query } from './dom';
import { tn } from './i18n';

export const STORAGE_MAX_BYTES = 2_097_152;
const CONTENT_MAX = /^[1-9][0-9]{0,6}$/;
const NEAR_SHARE = 0.8;

export function contentLimit(form: HTMLFormElement | null): number {
    const raw = form?.dataset['contentMax'] ?? '';
    const value = CONTENT_MAX.test(raw) ? Number(raw) : 0;
    return value > 0 && value <= STORAGE_MAX_BYTES ? value : STORAGE_MAX_BYTES;
}

export function utf8Length(text: string): number {
    let bytes = 0;
    for (let i = 0; i < text.length; i += 1) {
        const code = text.charCodeAt(i);
        if (code < 0x80) {
            bytes += 1;
        } else if (code < 0x800) {
            bytes += 2;
        } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
            const next = text.charCodeAt(i + 1);
            if (next >= 0xdc00 && next <= 0xdfff) {
                bytes += 4;
                i += 1;
            } else {
                bytes += 3;
            }
        } else {
            bytes += 3;
        }
    }
    return bytes;
}

export function counterText(bytes: number, max: number): string {
    if (bytes < NEAR_SHARE * max) {
        return '';
    }
    const left = max - bytes;
    return left >= 0 ? tn('counterNear', left) : `[!] ${tn('counterOver', -left)}`;
}

export interface Counter {
    update(): void;
}

const counters = new WeakMap<HTMLTextAreaElement, Counter>();

function nextFrame(callback: () => void): void {
    if (typeof requestAnimationFrame === 'function') {
        requestAnimationFrame(() => {
            callback();
        });
        return;
    }
    setTimeout(callback, 16);
}

export function bindCounter(textarea: HTMLTextAreaElement, limit: () => number): Counter {
    const existing = counters.get(textarea);
    if (existing !== undefined) {
        return existing;
    }
    const form = textarea.form;
    const found = form === null ? null : query(form, '[data-counter]', HTMLElement);
    const output = found ?? el('small', { className: 'hint counter', attrs: { 'data-counter': '' } });
    if (found === null) {
        textarea.after(output);
    }
    output.setAttribute('aria-live', 'polite');
    let pending = false;
    const render = (): void => {
        output.textContent = counterText(utf8Length(textarea.value), limit());
        output.classList.toggle('over', output.textContent.startsWith('[!]'));
        output.hidden = output.textContent === '';
    };
    const schedule = (): void => {
        if (pending) {
            return;
        }
        pending = true;
        nextFrame(() => {
            pending = false;
            render();
        });
    };
    textarea.addEventListener('input', schedule);
    form?.addEventListener('reset', () => {
        setTimeout(render, 0);
    });
    render();
    const counter: Counter = { update: render };
    counters.set(textarea, counter);
    return counter;
}
