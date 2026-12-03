import { beforeEach, describe, expect, it, vi } from 'vitest';

import { click, mount, need, setHash } from '../test/dom';
import { bindCopyButtons, markerChar, textOf } from './clipboard';
import { bindConfirm, bindKeepFragment, withFragment } from './enhance';
import { currentFragment, forgetLink, rememberLink } from './fragment';

const KEY = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';

beforeEach(() => {
    setHash('');
    forgetLink();
});

describe('keep-fragment', () => {
    it('appends the sanitised fragment to form actions on submit', () => {
        setHash(`#k=${KEY}&L2-L4`);
        mount('<form method="post" action="/p/Ab3dE5gH9jK1/unlock" data-keep-fragment><button type="submit">go</button></form>');
        bindKeepFragment(document);
        const form = need('form', HTMLFormElement);
        form.addEventListener('submit', (event) => {
            event.preventDefault();
        });
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        expect(form.getAttribute('action')).toBe(`/p/Ab3dE5gH9jK1/unlock#k=${KEY}&L2-L4`);
    });

    it('never copies unknown fragment content into an action', () => {
        setHash('#"><script>x</script>&k=bad&L0');
        expect(currentFragment()).toBe('');
        mount('<form method="post" action="/p/Ab3dE5gH9jK1/read#old" data-keep-fragment></form>');
        bindKeepFragment(document);
        const form = need('form', HTMLFormElement);
        form.addEventListener('submit', (event) => {
            event.preventDefault();
        });
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        expect(form.getAttribute('action')).toBe('/p/Ab3dE5gH9jK1/read');
    });

    it('leaves cross-origin actions and links alone', () => {
        setHash(`#k=${KEY}`);
        mount('<form action="https://evil.example/collect" data-keep-fragment></form><a href="https://evil.example/x" data-keep-fragment>x</a><a href="javascript:alert(1)" data-keep-fragment>y</a>');
        bindKeepFragment(document);
        const form = need('form', HTMLFormElement);
        form.addEventListener('submit', (event) => {
            event.preventDefault();
        });
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        expect(form.getAttribute('action')).toBe('https://evil.example/collect');
        const links = Array.from(document.querySelectorAll('a'), (a) => a.getAttribute('href'));
        expect(links).toEqual(['https://evil.example/x', 'javascript:alert(1)']);
    });

    it('updates links and fragment URLs with the key', () => {
        setHash(`#k=${KEY}`);
        mount(`<a id="go" href="/p/Ab3dE5gH9jK1" data-keep-fragment>[ view paste ]</a><code id="share" data-fragment-url="${location.origin}/p/Ab3dE5gH9jK1">${location.origin}/p/Ab3dE5gH9jK1</code><code id="other" data-fragment-url>https://elsewhere.example/p/x</code>`);
        bindKeepFragment(document);
        expect(need('#go', HTMLAnchorElement).getAttribute('href')).toBe(`/p/Ab3dE5gH9jK1#k=${KEY}`);
        expect(need('#share', HTMLElement).textContent).toBe(`${location.origin}/p/Ab3dE5gH9jK1#k=${KEY}`);
        expect(need('#other', HTMLElement).textContent).toBe('https://elsewhere.example/p/x');
    });

    it('keeps v2 key, anchor and pin items in their order', () => {
        const pin = 'qq3xTVQndg992FjDceNV13t4K3UI_nAMG-MBuStfgT0';
        setHash(`#L3&k2=${KEY}&junk&h2=${pin}`);
        expect(currentFragment()).toBe(`#k2=${KEY}&h2=${pin}&L3`);
        expect(currentFragment(true)).toBe(`#k2=${KEY}&h2=${pin}`);
        setHash('#p2=Rt8LRXQPiH-B32Qqii67eg&L9');
        expect(currentFragment()).toBe('#p2=Rt8LRXQPiH-B32Qqii67eg&L9');
        setHash(`#k2=${KEY}A&p2=short`);
        expect(currentFragment()).toBe('');
    });

    it('appends the in-memory fragment after the key left the address bar', () => {
        setHash(`#k2=${KEY}`);
        rememberLink(location.hash);
        setHash('#L5');
        mount('<form method="post" action="/p/Ab3dE5gH9jK1/read" data-keep-fragment></form><a id="go" href="/p/Ab3dE5gH9jK1/history" data-keep-fragment>[ history ]</a>');
        bindKeepFragment(document);
        const form = need('form', HTMLFormElement);
        form.addEventListener('submit', (event) => {
            event.preventDefault();
        });
        form.dispatchEvent(new SubmitEvent('submit', { bubbles: true, cancelable: true }));
        expect(form.getAttribute('action')).toBe(`/p/Ab3dE5gH9jK1/read#k2=${KEY}&L5`);
        expect(need('#go', HTMLAnchorElement).getAttribute('href')).toBe(`/p/Ab3dE5gH9jK1/history#k2=${KEY}&L5`);
        expect(location.hash).toBe('#L5');
        forgetLink();
        expect(currentFragment()).toBe('#L5');
    });

    it('builds URLs without duplicating fragments', () => {
        expect(withFragment('/p/x#old', '#k=1')).toBe('/p/x#k=1');
        expect(withFragment('/p/x', '')).toBe('/p/x');
    });
});

describe('confirm prompts', () => {
    it('cancels the click when the prompt is declined', () => {
        mount('<form><button id="b" type="submit" data-confirm="really purge?">[ purge ]</button></form>');
        bindConfirm(document);
        const prompt = vi.fn((text: string) => text === '');
        vi.stubGlobal('confirm', prompt);
        const event = click(need('#b', HTMLButtonElement));
        expect(prompt).toHaveBeenCalledWith('really purge?');
        expect(event.defaultPrevented).toBe(true);
        prompt.mockReturnValue(true);
        expect(click(need('#b', HTMLButtonElement)).defaultPrevented).toBe(false);
    });
});

describe('copy buttons', () => {
    it('reveal themselves and copy the exact target text', async () => {
        const writeText = vi.fn(async () => undefined);
        vi.stubGlobal('navigator', { clipboard: { writeText } });
        mount('<textarea id="paste-text" hidden>a\r\n\tb\n</textarea><button type="button" data-copy="#paste-text" hidden>[ copy ]</button><button id="bad" type="button" data-copy=".x" hidden>x</button>');
        need('#paste-text', HTMLTextAreaElement).value = 'a\r\n\tb\n';
        bindCopyButtons(document);
        const button = need('button[data-copy="#paste-text"]', HTMLButtonElement);
        expect(button.hidden).toBe(false);
        expect(need('#bad', HTMLButtonElement).hidden).toBe(true);
        click(button);
        await vi.waitFor(() => {
            expect(writeText).toHaveBeenCalledWith('a\r\n\tb\n');
        });
        await vi.waitFor(() => {
            expect(document.querySelector('#toasts .toast-text')?.textContent).toBe('[+] text copied');
        });
        expect(button.textContent).toBe('[ copy ]');
    });

    it('stay hidden without the Clipboard API', () => {
        vi.stubGlobal('navigator', {});
        mount('<pre id="t">x</pre><button type="button" data-copy="#t" hidden>[ copy ]</button>');
        bindCopyButtons(document);
        expect(need('button', HTMLButtonElement).hidden).toBe(true);
    });

    it('read code tables and lists line by line', () => {
        mount('<table class="paste-code" id="c"><tbody><tr id="L1"><td class="ln">1</td><td class="lc">one</td></tr><tr id="L2"><td class="ln">2</td><td class="lc">two</td></tr></tbody></table><ol id="codes"><li> aaaa-bbbb </li><li>cccc-dddd</li></ol>');
        expect(textOf(need('#c', HTMLTableElement))).toBe('one\ntwo');
        expect(textOf(need('#codes', HTMLOListElement))).toBe('aaaa-bbbb\ncccc-dddd');
    });

    it('copy code tables byte-exact by turning visible markers back into the hidden characters', () => {
        mount('<table class="paste-code" id="c"><tbody><tr id="L1"><td class="ln"><a href="#L1">1</a></td><td class="lc">a<span class="t-cc">[U+200B]</span>dmin <span class="t-kw">if</span></td></tr><tr id="L2"><td class="ln">2</td><td class="lc"><span class="t-cc">[U+1F600]</span><span class="t-cc">[U+D800]</span>[U+0041]</td></tr><tr><td class="lc">not a line</td></tr></tbody></table>');
        expect(textOf(need('#c', HTMLTableElement))).toBe('a\u200Bdmin if\n\u{1F600}[U+D800][U+0041]');
        expect(markerChar('[U+202E]')).toBe('\u202E');
        expect(markerChar('[U+110000]')).toBeNull();
        expect(markerChar('[U+12]')).toBeNull();
    });

    it('ignore clicks while a copy is in flight and announce the result', async () => {
        let release: () => void = () => undefined;
        const writeText = vi.fn(
            () =>
                new Promise<void>((resolve) => {
                    release = resolve;
                }),
        );
        vi.stubGlobal('navigator', { clipboard: { writeText } });
        mount('<textarea id="paste-text" hidden>x</textarea><button type="button" data-copy="#paste-text" hidden>[ copy ]</button>');
        bindCopyButtons(document);
        bindCopyButtons(document);
        const button = need('button', HTMLButtonElement);
        click(button);
        click(button);
        expect(writeText).toHaveBeenCalledTimes(1);
        release();
        await vi.waitFor(() => {
            expect(need('#toasts .toast-text', HTMLElement).textContent).toBe('[+] text copied');
        });
        expect(need('#toasts', HTMLElement).getAttribute('role')).toBe('status');
        expect(button.textContent).toBe('[ copy ]');
    });

    it('fall back to selecting the text when the write is refused', async () => {
        vi.stubGlobal('navigator', { clipboard: { writeText: vi.fn(async () => Promise.reject(new Error('denied'))) } });
        mount('<pre id="t">secret text</pre><button type="button" data-copy="#t" hidden>[ copy ]</button>');
        bindCopyButtons(document);
        const button = need('button', HTMLButtonElement);
        click(button);
        await vi.waitFor(() => {
            expect(need('#toasts .toast-text', HTMLElement).textContent).toBe('[*] press ctrl+c to copy.');
        });
        expect(button.textContent).toBe('[ copy ]');
        expect(document.getSelection()?.toString()).toBe('secret text');
    });
});
