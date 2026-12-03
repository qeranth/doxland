import { tokens } from '../motion/ease';
import { play, reducedMotion, stopAll } from '../motion/run';
import { el } from './dom';
import { bracketed, t } from './i18n';

export type ToastKind = 'ok' | 'info' | 'error';

const PREFIX: Readonly<Record<ToastKind, string>> = { ok: '[+] ', info: '[*] ', error: '[!] ' };
const REGION_ID = 'toasts';
const BASE_MS = 3000;
const PER_CHAR_MS = 50;
const FREE_CHARS = 40;
const MAX_MS = 8000;
const MAX_TEXT_CHARS = 400;
const MOVE_MS = 120;
const REPLACE_DELAY_MS = 60;

interface Shown {
    readonly node: HTMLElement;
    readonly kind: ToastKind;
    readonly holds: Set<'hover' | 'focus'>;
    remaining: number;
    startedAt: number;
    timer: ReturnType<typeof setTimeout> | null;
}

let current: Shown | null = null;
let escapeBound = false;

export function toastDuration(text: string): number {
    return Math.min(MAX_MS, BASE_MS + PER_CHAR_MS * Math.max(0, [...text].length - FREE_CHARS));
}

function region(): HTMLElement {
    const found = document.getElementById(REGION_ID);
    if (found !== null) {
        return found;
    }
    const created = el('div', { attrs: { id: REGION_ID, role: 'status', 'aria-live': 'polite', 'aria-atomic': 'true' } });
    document.body.append(created);
    return created;
}

function stopTimer(shown: Shown): void {
    if (shown.timer !== null) {
        clearTimeout(shown.timer);
        shown.timer = null;
        shown.remaining = Math.max(0, shown.remaining - (Date.now() - shown.startedAt));
    }
}

function startTimer(shown: Shown): void {
    if (shown.kind === 'error' || shown.timer !== null || shown.holds.size > 0) {
        return;
    }
    shown.startedAt = Date.now();
    shown.timer = setTimeout(() => {
        shown.timer = null;
        if (current === shown) {
            dismissToast();
        }
    }, shown.remaining);
}

function hold(shown: Shown, reason: 'hover' | 'focus', on: boolean): void {
    if (on) {
        shown.holds.add(reason);
        stopTimer(shown);
        return;
    }
    shown.holds.delete(reason);
    startTimer(shown);
}

function bindEscape(): void {
    if (escapeBound) {
        return;
    }
    escapeBound = true;
    document.addEventListener('keydown', (event) => {
        if (event.key === 'Escape' && current !== null && !event.defaultPrevented) {
            dismissToast();
        }
    });
}

export function dismissToast(): void {
    const shown = current;
    if (shown === null) {
        return;
    }
    current = null;
    if (shown.timer !== null) {
        clearTimeout(shown.timer);
    }
    const hadFocus = shown.node.contains(document.activeElement);
    leave(shown.node);
    if (hadFocus) {
        document.getElementById('main')?.focus({ preventScroll: true });
    }
}

function leave(node: HTMLElement): void {
    const all = tokens();
    if (reducedMotion() || !node.isConnected) {
        node.remove();
        return;
    }
    node.setAttribute('aria-hidden', 'true');
    node.inert = true;
    const style = node.style;
    style.setProperty('position', 'absolute');
    style.setProperty('inset-block-end', '0');
    style.setProperty('inset-inline', '0');
    play(node, 'transform', [{ translate: '0px 0px' }, { translate: '0px 4px' }], { duration: MOVE_MS, easing: all.fadeEase, fill: 'forwards' });
    void play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: MOVE_MS, easing: all.fadeEase, fill: 'forwards' }).finished.then(() => {
        stopAll(node);
        node.remove();
    });
}

function arrive(node: HTMLElement, delay: number): void {
    const all = tokens();
    play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: MOVE_MS, delay, easing: all.fadeEase, fill: 'backwards' });
    if (!reducedMotion()) {
        play(node, 'transform', [{ translate: '0px 4px' }, { translate: '0px 0px' }], { duration: MOVE_MS, delay, easing: all.fadeEase, fill: 'backwards' });
    }
}

export function toast(text: string, kind: ToastKind = 'ok'): void {
    const message = text.slice(0, MAX_TEXT_CHARS);
    if (message === '') {
        return;
    }
    bindEscape();
    const replacing = current !== null;
    dismissToast();
    const node = el('div', { className: `toast toast-${kind}` }, [el('span', { className: 'toast-text', text: PREFIX[kind] + message })]);
    const shown: Shown = { node, kind, holds: new Set(), remaining: toastDuration(message), startedAt: Date.now(), timer: null };
    if (kind === 'error') {
        const close = el('button', { className: 'linkish toast-close', text: bracketed(t('toastOk')), attrs: { type: 'button' } });
        close.addEventListener('click', () => {
            dismissToast();
        });
        node.append(' ', close);
    }
    node.addEventListener('pointerenter', () => {
        hold(shown, 'hover', true);
    });
    node.addEventListener('pointerleave', () => {
        hold(shown, 'hover', false);
    });
    node.addEventListener('focusin', () => {
        hold(shown, 'focus', true);
    });
    node.addEventListener('focusout', (event) => {
        if (!(event.relatedTarget instanceof Node) || !node.contains(event.relatedTarget)) {
            hold(shown, 'focus', false);
        }
    });
    current = shown;
    const host = region();
    for (const child of Array.from(host.children)) {
        if (!child.hasAttribute('aria-hidden')) {
            child.remove();
        }
    }
    host.append(node);
    arrive(node, replacing ? REPLACE_DELAY_MS : 0);
    startTimer(shown);
}
