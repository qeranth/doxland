import { flash } from '../motion/ink';
import { swapLabel } from '../motion/label';
import { t, type MessageKey } from './i18n';
import { toast } from './toast';

const COPIED_HOLD_MS = 1600;
const FLASH_DELAY_MS = 120;
const revert = new WeakMap<HTMLElement, ReturnType<typeof setTimeout>>();

const TARGET_PATTERN = /^#[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const MARKER = /^\[U\+([0-9A-F]{4,6})\]$/;
const bound = new WeakSet<HTMLButtonElement>();

export interface CopySource {
    readonly text: string;
    readonly target: HTMLElement | null;
}

export function clipboardAvailable(): boolean {
    return typeof navigator === 'object' && typeof navigator.clipboard === 'object' && typeof navigator.clipboard.writeText === 'function';
}

function copyTarget(selector: string): HTMLElement | null {
    if (!TARGET_PATTERN.test(selector)) {
        return null;
    }
    const node = document.getElementById(selector.slice(1));
    return node instanceof HTMLElement ? node : null;
}

export function markerChar(marker: string): string | null {
    const match = MARKER.exec(marker);
    if (match === null) {
        return null;
    }
    const code = Number.parseInt(match[1] ?? '', 16);
    return Number.isInteger(code) && code <= 0x10ffff && (code < 0xd800 || code > 0xdfff) ? String.fromCodePoint(code) : null;
}

function cellText(parent: Node): string {
    let out = '';
    for (const node of parent.childNodes) {
        if (node instanceof HTMLElement && node.classList.contains('t-cc')) {
            const text = node.textContent;
            out += markerChar(text) ?? text;
        } else if (node instanceof Element) {
            out += cellText(node);
        } else if (node instanceof Text) {
            out += node.data;
        }
    }
    return out;
}

export function textOf(target: HTMLElement): string {
    if (target instanceof HTMLTextAreaElement && target.readOnly) {
        return target.defaultValue;
    }
    if (target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement) {
        return target.value;
    }
    if (target instanceof HTMLTableElement && target.classList.contains('paste-code')) {
        const lines: string[] = [];
        for (const row of target.rows) {
            if (!/^L[1-9][0-9]*$/.test(row.id)) {
                continue;
            }
            const cell = row.querySelector('td.lc');
            lines.push(cell === null ? '' : cellText(cell));
        }
        return lines.join('\n');
    }
    if (target.localName === 'code') {
        return target.textContent.trim();
    }
    if (target instanceof HTMLOListElement || target instanceof HTMLUListElement) {
        const items: string[] = [];
        for (const item of target.querySelectorAll('li')) {
            items.push(item.textContent.trim());
        }
        return items.join('\n');
    }
    return target.textContent;
}

async function copyText(text: string): Promise<boolean> {
    if (!clipboardAvailable()) {
        return false;
    }
    try {
        await navigator.clipboard.writeText(text);
        return true;
    } catch {
        return false;
    }
}

function selectForManualCopy(target: HTMLElement): void {
    if ((target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement) && !target.hidden) {
        target.select();
        return;
    }
    if (target.hidden) {
        return;
    }
    const selection = document.getSelection();
    if (selection === null) {
        return;
    }
    const range = document.createRange();
    range.selectNodeContents(target);
    selection.removeAllRanges();
    selection.addRange(range);
}

export type CopyKind = 'link' | 'text' | 'code' | 'delete_code';

const COPIED: Readonly<Record<CopyKind, MessageKey>> = { link: 'toastCopiedLink', text: 'toastCopiedText', code: 'toastCopiedCode', delete_code: 'toastCopiedDeleteCode' };

export function copyKind(value: string | undefined): CopyKind {
    return value === 'link' || value === 'code' || value === 'delete_code' ? value : 'text';
}

export function copiedMessage(kind: CopyKind): string {
    return t(COPIED[kind]);
}

function inView(node: HTMLElement): boolean {
    const box = node.getBoundingClientRect();
    return box.bottom > 0 && box.top < innerHeight && box.right > 0 && box.left < innerWidth && box.width > 0;
}

export function copyFeedback(button: HTMLElement, fromShortcut: boolean, message: string): void {
    const labelled = button.querySelector('.w-set [data-label="copied"]') !== null;
    const seen = inView(button);
    if (labelled) {
        swapLabel(button, 'copied');
        const pending = revert.get(button);
        if (pending !== undefined) {
            clearTimeout(pending);
        }
        revert.set(
            button,
            setTimeout(() => {
                revert.delete(button);
                swapLabel(button, 'copy');
            }, COPIED_HOLD_MS),
        );
    }
    if (seen) {
        flash(button, FLASH_DELAY_MS);
    }
    if (!labelled || fromShortcut || !seen) {
        toast(message, 'ok');
    }
}

export function bindCopyButton(button: HTMLButtonElement, source: () => CopySource | null, message: () => string): void {
    if (bound.has(button)) {
        return;
    }
    bound.add(button);
    let busy = false;
    button.addEventListener('click', (event) => {
        event.preventDefault();
        if (busy) {
            return;
        }
        const resolved = source();
        if (resolved === null) {
            return;
        }
        busy = true;
        const fromShortcut = !event.isTrusted;
        void copyText(resolved.text).then((ok) => {
            busy = false;
            if (ok) {
                copyFeedback(button, fromShortcut, message());
                return;
            }
            if (resolved.target !== null) {
                selectForManualCopy(resolved.target);
            }
            toast(t('copyManual'), 'info');
        });
    });
}

export function bindCopyButtons(root: ParentNode): void {
    if (!clipboardAvailable()) {
        return;
    }
    for (const button of root.querySelectorAll('button[data-copy]')) {
        if (!(button instanceof HTMLButtonElement) || bound.has(button)) {
            continue;
        }
        const selector = button.dataset['copy'] ?? '';
        const target = copyTarget(selector);
        if (target === null || target.closest('[data-e2e-view]') !== null) {
            continue;
        }
        const kind = copyKind(button.dataset['copyToast']);
        bindCopyButton(
            button,
            () => {
                const target = copyTarget(selector);
                return target === null ? null : { text: textOf(target), target };
            },
            () => copiedMessage(kind),
        );
        button.hidden = false;
    }
}
