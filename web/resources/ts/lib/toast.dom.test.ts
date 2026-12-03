import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { dismissToast, toast, toastDuration } from './toast';

function shown(): string | null {
    return document.querySelector('#toasts .toast:not([aria-hidden]) .toast-text')?.textContent ?? null;
}

beforeEach(() => {
    vi.useFakeTimers();
    mount('<main id="main" tabindex="-1"></main><div id="toasts" role="status" aria-live="polite" aria-atomic="true"></div>');
});

afterEach(() => {
    dismissToast();
    vi.useRealTimers();
});

describe('toasts', () => {
    it('lasts 3 s plus 50 ms per character after 40, at most 8 s', () => {
        expect(toastDuration('link copied')).toBe(3000);
        expect(toastDuration('x'.repeat(40))).toBe(3000);
        expect(toastDuration('x'.repeat(60))).toBe(4000);
        expect(toastDuration('x'.repeat(500))).toBe(8000);
        expect(toastDuration('😀'.repeat(41))).toBe(3050);
    });

    it('shows one toast at a time with its prefix and hides it after its time', () => {
        toast('link copied');
        expect(shown()).toBe('[+] link copied');
        toast('theme: green', 'info');
        expect(document.querySelectorAll('#toasts .toast:not([aria-hidden])')).toHaveLength(1);
        expect(document.querySelector('#toasts .toast[aria-hidden]')?.hasAttribute('inert')).toBe(true);
        expect(shown()).toBe('[*] theme: green');
        vi.advanceTimersByTime(2999);
        expect(shown()).toBe('[*] theme: green');
        vi.advanceTimersByTime(1);
        expect(shown()).toBeNull();
    });

    it('pauses while hovered or focused and goes away on Escape', () => {
        toast('text copied');
        const node = need('#toasts .toast', HTMLElement);
        vi.advanceTimersByTime(2000);
        node.dispatchEvent(new Event('pointerenter'));
        vi.advanceTimersByTime(10_000);
        expect(shown()).toBe('[+] text copied');
        node.dispatchEvent(new Event('pointerleave'));
        vi.advanceTimersByTime(999);
        expect(shown()).toBe('[+] text copied');
        vi.advanceTimersByTime(1);
        expect(shown()).toBeNull();
        toast('saved');
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        expect(shown()).toBeNull();
    });

    it('keeps an error until it is dismissed and returns focus to the page', () => {
        toast("that didn't work. try again.", 'error');
        vi.advanceTimersByTime(60_000);
        expect(shown()).toBe("[!] that didn't work. try again.");
        const close = need('#toasts button.toast-close', HTMLButtonElement);
        expect(close.textContent).toBe('[\u00a0ok\u00a0]');
        close.focus();
        close.click();
        expect(shown()).toBeNull();
        expect(document.activeElement?.id).toBe('main');
    });

    it('creates the region when the page has none and writes text only', () => {
        mount('<p>no region</p>');
        toast('<img src=x onerror=alert(1)>');
        const region = need('#toasts', HTMLElement);
        expect(region.getAttribute('role')).toBe('status');
        expect(region.getAttribute('aria-live')).toBe('polite');
        expect(region.querySelector('img')).toBeNull();
        expect(shown()).toBe('[+] <img src=x onerror=alert(1)>');
        toast('');
        expect(shown()).toBe('[+] <img src=x onerror=alert(1)>');
    });
});
