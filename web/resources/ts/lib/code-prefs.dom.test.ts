import { describe, expect, it, vi } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { bindCodePrefs, readPrefs, type Sender } from './code-prefs';

function form(dimension: string, wrap: string, numbers: string, label: string, pressed: boolean, action = '/prefs/code'): string {
    return (
        `<form method="post" action="${action}" data-code-prefs="${dimension}"><input type="hidden" name="_token" value="csrf">` +
        `<input type="hidden" name="wrap" value="${wrap}"><input type="hidden" name="numbers" value="${numbers}"><input type="hidden" name="return_to" value="/p/Ab3dE5gH9jK1/as/code">` +
        `<button type="submit" class="linkish" aria-pressed="${pressed ? 'true' : 'false'}">[ ${label} ]</button></form>`
    );
}

function page(extra = ''): void {
    mount(
        `<div class="prefs">${form('wrap', '1', '1', 'wrap long lines', false)} ${form('numbers', '0', '0', 'show line numbers', true)}</div>` +
            `<div class="doc doc-code" id="doc" data-view="code" data-wrap="0" data-numbers="1"><div class="code-box"><table class="paste-code" id="paste-code"></table></div></div>${extra}`,
    );
}

function submit(dimension: string): void {
    const node = need(`form[data-code-prefs="${dimension}"]`, HTMLFormElement);
    node.requestSubmit();
}

function state(): string {
    const doc = need('#doc', HTMLElement);
    return `w${doc.dataset['wrap'] ?? '?'}n${doc.dataset['numbers'] ?? '?'}`;
}

function buttons(): string[] {
    return Array.from(document.querySelectorAll('form[data-code-prefs] button'), (node) => `${node.textContent}|${node.getAttribute('aria-pressed') ?? ''}`);
}

function values(dimension: string): string {
    const node = need(`form[data-code-prefs="${dimension}"]`, HTMLFormElement);
    return `${(node.elements.namedItem('wrap') as HTMLInputElement).value}${(node.elements.namedItem('numbers') as HTMLInputElement).value}`;
}

const redirect = (): Promise<Response> => Promise.resolve({ type: 'opaqueredirect', status: 0 } as Response);

describe('code view preferences', () => {
    it('flips the view at once, posts the same form and keeps both forms consistent', async () => {
        page();
        const send = vi.fn<Sender>(redirect);
        bindCodePrefs(document, send);
        submit('wrap');
        expect(state()).toBe('w1n1');
        expect(buttons()).toEqual(['[ wrap long lines ]|true', '[ show line numbers ]|true']);
        expect(values('wrap')).toBe('01');
        expect(values('numbers')).toBe('10');
        expect(send).toHaveBeenCalledTimes(1);
        const [url, init] = send.mock.calls[0] ?? [];
        expect(url).toBe(`${location.origin}/prefs/code`);
        expect(init?.method).toBe('POST');
        expect(init?.redirect).toBe('manual');
        expect(init?.credentials).toBe('same-origin');
        expect(init?.mode).toBe('same-origin');
        expect(String(init?.body)).toBe('_token=csrf&wrap=1&numbers=1&return_to=%2Fp%2FAb3dE5gH9jK1%2Fas%2Fcode');
        await flush();
        submit('numbers');
        expect(state()).toBe('w1n0');
        expect(buttons()).toEqual(['[ wrap long lines ]|true', '[ show line numbers ]|false']);
        expect(String(send.mock.calls[1]?.[1]?.body)).toContain('wrap=1&numbers=0');
        await flush();
        expect(document.querySelector('.toast-error')).toBeNull();
    });

    it('reverts and says so when the answer is not a redirect', async () => {
        for (const send of [vi.fn<Sender>(() => Promise.resolve({ type: 'basic', status: 419 } as Response)), vi.fn<Sender>(() => Promise.reject(new TypeError('offline')))]) {
            page();
            bindCodePrefs(document, send);
            submit('numbers');
            expect(state()).toBe('w0n0');
            await flush();
            expect(state()).toBe('w0n1');
            expect(buttons()).toEqual(['[ wrap long lines ]|false', '[ show line numbers ]|true']);
            expect(values('numbers')).toBe('00');
            expect(document.querySelector('#toasts .toast-error .toast-text')?.textContent).toBe("[!] that didn't work. try again.");
        }
    });

    it('accepts a visible 303 as success and ignores submits while one is in flight', async () => {
        page();
        let finish: (response: Response) => void = () => undefined;
        const send = vi.fn<Sender>(() => new Promise((resolve) => (finish = resolve)));
        bindCodePrefs(document, send);
        submit('wrap');
        submit('numbers');
        expect(send).toHaveBeenCalledTimes(1);
        finish({ type: 'basic', status: 303 } as Response);
        await flush();
        expect(state()).toBe('w1n1');
    });

    it('updates the encrypted view container and leaves foreign forms alone', () => {
        mount(`${form('wrap', '1', '1', 'wrap: off', false, 'https://evil.example/prefs/code')}<div data-e2e-view data-wrap="0" data-numbers="1"></div>`);
        const send = vi.fn<Sender>(redirect);
        bindCodePrefs(document, send);
        const event = new Event('submit', { cancelable: true });
        need('form', HTMLFormElement).dispatchEvent(event);
        expect(event.defaultPrevented).toBe(false);
        expect(send).not.toHaveBeenCalled();
        mount(`${form('wrap', '1', '1', 'wrap: off', false)}<div data-e2e-view data-wrap="0" data-numbers="1"></div><div class="doc doc-code" data-wrap="0" data-numbers="1"></div>`);
        bindCodePrefs(document, send);
        submit('wrap');
        expect(need('[data-e2e-view]', HTMLElement).dataset['wrap']).toBe('1');
        expect(need('.doc-code', HTMLElement).dataset['wrap']).toBe('1');
    });

    it('infers the dimension from the hidden values and reads defaults safely', () => {
        mount(`${form('', '0', '0', 'line numbers: on', true)}<div class="doc doc-code" id="doc" data-wrap="0" data-numbers="1"></div>`);
        const send = vi.fn<Sender>(redirect);
        bindCodePrefs(document, send);
        need('form', HTMLFormElement).requestSubmit();
        expect(state()).toBe('w0n0');
        const node = document.createElement('div');
        expect(readPrefs(node)).toEqual({ wrap: false, numbers: true });
        node.dataset['wrap'] = 'yes';
        node.dataset['numbers'] = '0';
        expect(readPrefs(node)).toEqual({ wrap: false, numbers: false });
    });
});
