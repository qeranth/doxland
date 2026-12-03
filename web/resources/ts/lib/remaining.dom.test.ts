import { describe, expect, it } from 'vitest';

import { installCatalog } from '../test/catalog';
import { flush, mount, need } from '../test/dom';
import { bindRemaining, bindRemainingCounters, remainingOf } from './remaining';

describe('remaining counters', () => {
    it('count what the browser enforces and flag text over the limit', () => {
        mount('<form><textarea id="details" name="details" maxlength="10" data-remaining>0123456789AB</textarea></form>');
        const [counter] = bindRemainingCounters(document, 'textarea[data-remaining][maxlength]');
        const output = need('#details-remaining', HTMLElement);
        expect(counter?.output).toBe(output);
        expect(output.textContent).toBe('2 characters over the limit');
        expect(output.classList.contains('over')).toBe(true);
        const area = need('textarea', HTMLTextAreaElement);
        area.value = '😀';
        area.dispatchEvent(new Event('input'));
        expect(output.textContent).toBe('8 characters left');
        expect(output.classList.contains('over')).toBe(false);
        area.value = '012345678';
        area.dispatchEvent(new Event('input'));
        expect(output.textContent).toBe('1 character left');
    });

    it('stay hidden until four fifths of the limit are used', () => {
        mount('<form><textarea name="body" maxlength="10"></textarea></form>');
        const area = need('textarea', HTMLTextAreaElement);
        const counter = bindRemaining(area);
        expect(counter?.output.hidden).toBe(true);
        area.value = '1234567';
        area.dispatchEvent(new Event('input'));
        expect(counter?.output.hidden).toBe(true);
        area.value = '12345678';
        area.dispatchEvent(new Event('input'));
        expect(counter?.output.hidden).toBe(false);
        expect(counter?.output.textContent).toBe('2 characters left');
        area.value = '123456789012';
        area.dispatchEvent(new Event('input'));
        expect(counter?.output.hidden).toBe(false);
    });

    it('bind once, skip unlimited fields and invent unique ids', () => {
        mount('<form><textarea name="a" maxlength="5"></textarea><textarea name="b"></textarea><p id="x-remaining"></p><textarea id="x" name="c" maxlength="3"></textarea></form>');
        const first = bindRemainingCounters(document, 'textarea');
        const second = bindRemainingCounters(document, 'textarea');
        expect(first).toHaveLength(2);
        expect(second).toEqual(first);
        expect(document.querySelectorAll('small.counter')).toHaveLength(2);
        const ids = Array.from(document.querySelectorAll('small.counter'), (node) => node.id);
        expect(new Set(ids).size).toBe(2);
        expect(ids).not.toContain('x-remaining');
        expect(ids.every((id) => /^[A-Za-z][A-Za-z0-9_-]*-remaining(-[a-z0-9]+)?$/.test(id))).toBe(true);
    });

    it('follow form resets', async () => {
        mount('<form><textarea name="body" maxlength="20">hello</textarea></form>');
        const area = need('textarea', HTMLTextAreaElement);
        bindRemaining(area);
        area.value = 'hello there';
        area.dispatchEvent(new Event('input'));
        expect(need('small.counter', HTMLElement).textContent).toBe('9 characters left');
        need('form', HTMLFormElement).reset();
        await flush();
        expect(need('small.counter', HTMLElement).textContent).toBe('15 characters left');
    });

    it('speak the page language', () => {
        installCatalog('tr');
        mount('<textarea name="body" maxlength="3"></textarea>');
        bindRemaining(need('textarea', HTMLTextAreaElement));
        expect(need('small.counter', HTMLElement).textContent).toBe('3 karakter kaldı');
        expect(remainingOf('abcd', 3)).toBe(-1);
    });
});
