import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { instantAnimations } from '../test/animation';
import { flush, mount, need } from '../test/dom';
import { bindMentions, mentionNames, mentionQuery, suggestions } from './mentions';
import { bindReplies, prefill } from './replies';

const NAMES = '<script type="application/json" id="doxland-mention-names">["mert_codes","zoe_writes","Zeynep_1","mert_codes","bad name","<x>"]</script>';

function typeInto(area: HTMLTextAreaElement, text: string): void {
    area.value = text;
    area.setSelectionRange(text.length, text.length);
    area.dispatchEvent(new InputEvent('input', { bubbles: true }));
}

function key(area: HTMLTextAreaElement, name: string): KeyboardEvent {
    const event = new KeyboardEvent('keydown', { key: name, bubbles: true, cancelable: true });
    area.dispatchEvent(event);
    return event;
}

describe('mention suggestions', () => {
    it('reads the names on the page and finds the word being typed', () => {
        expect(mentionNames(JSON.parse('["mert_codes","zoe_writes","Zeynep_1","mert_codes","bad name","<x>",3]'))).toEqual(['mert_codes', 'zoe_writes', 'Zeynep_1']);
        expect(mentionQuery('hi @me', 6)).toEqual({ prefix: 'me', start: 3, end: 6 });
        expect(mentionQuery('@ze', 3)).toEqual({ prefix: 'ze', start: 0, end: 3 });
        expect(mentionQuery('hi @m', 5)).toBeNull();
        expect(mentionQuery('mail@mert', 9)).toBeNull();
        expect(mentionQuery('@@mert', 6)).toBeNull();
        expect(mentionQuery('hi @mert x', 8)).toEqual({ prefix: 'mert', start: 3, end: 8 });
        expect(mentionQuery('hi @mertx', 8)).toBeNull();
        expect(suggestions(['mert_codes', 'zoe_writes', 'Zeynep_1'], 'ZE')).toEqual(['Zeynep_1']);
        expect(suggestions(['mert_codes'], 'mert_codes')).toEqual([]);
    });

    it('offers names as a listbox, moves with the arrows and inserts with Enter', () => {
        mount(`${NAMES}<form><textarea id="c" data-mentions></textarea></form>`);
        bindMentions(document);
        const area = need('#c', HTMLTextAreaElement);
        const list = need('ul.mentions', HTMLElement);
        expect(list.getAttribute('role')).toBe('listbox');
        expect(list.hidden).toBe(true);
        expect(area.getAttribute('aria-controls')).toBe(list.id);
        typeInto(area, 'thanks @me');
        expect(list.hidden).toBe(false);
        expect(area.getAttribute('aria-expanded')).toBe('true');
        expect(Array.from(list.querySelectorAll('[role=option]'), (node) => node.textContent)).toEqual(['@mert_codes']);
        typeInto(area, 'thanks @z');
        expect(list.hidden).toBe(true);
        typeInto(area, 'thanks @ze');
        expect(Array.from(list.querySelectorAll('[role=option]'), (node) => node.textContent)).toEqual(['@Zeynep_1']);
        typeInto(area, 'thanks @');
        typeInto(area, 'thanks @zo');
        expect(area.getAttribute('aria-activedescendant')).toBe(`${list.id}-0`);
        expect(key(area, 'ArrowDown').defaultPrevented).toBe(true);
        expect(need('[role=option][aria-selected=true]', HTMLElement).textContent).toBe('@zoe_writes');
        expect(key(area, 'Enter').defaultPrevented).toBe(true);
        expect(area.value).toBe('thanks @zoe_writes ');
        expect(list.hidden).toBe(true);
        expect(area.hasAttribute('aria-activedescendant')).toBe(false);
    });

    it('closes on Escape and blur and never swallows Enter when closed', () => {
        mount(`${NAMES}<form><textarea id="c" data-mentions></textarea></form>`);
        bindMentions(document);
        const area = need('#c', HTMLTextAreaElement);
        typeInto(area, '@me');
        expect(key(area, 'Escape').defaultPrevented).toBe(true);
        expect(need('ul.mentions', HTMLElement).hidden).toBe(true);
        expect(key(area, 'Enter').defaultPrevented).toBe(false);
        typeInto(area, '@me');
        area.dispatchEvent(new FocusEvent('blur'));
        expect(need('ul.mentions', HTMLElement).hidden).toBe(true);
    });

    it('stays off without names on the page', () => {
        mount('<form><textarea id="c" data-mentions></textarea></form>');
        bindMentions(document);
        expect(document.querySelector('ul.mentions')).toBeNull();
    });
});

describe('replies', () => {
    let restore: () => void = () => undefined;
    beforeEach(() => {
        restore = instantAnimations();
    });
    afterEach(() => {
        restore();
    });
    const THREAD =
        '<article class="comment"><details class="reply" id="r1"><summary>[ reply ]</summary><form data-reply="mert_codes"><input type="hidden" name="parent_id" value="a"><textarea id="t1"></textarea></form></details></article>' +
        '<article class="comment"><details class="reply" id="r2"><summary>[ reply ]</summary><form data-reply="zoe_writes"><input type="hidden" name="parent_id" value="b"><textarea id="t2"></textarea></form></details></article>';

    function open(details: HTMLDetailsElement): void {
        details.open = true;
        details.dispatchEvent(new Event('toggle'));
    }

    it('focuses the reply box with the name filled in and keeps one empty reply open', async () => {
        mount(THREAD);
        bindReplies(document);
        const first = need('#r1', HTMLDetailsElement);
        const second = need('#r2', HTMLDetailsElement);
        open(first);
        expect(need('#t1', HTMLTextAreaElement).value).toBe('@mert_codes ');
        expect(document.activeElement?.id).toBe('t1');
        need('#t1', HTMLTextAreaElement).value = '';
        open(second);
        await flush();
        expect(first.open).toBe(false);
        expect(need('#t2', HTMLTextAreaElement).value).toBe('@zoe_writes ');
        need('#t2', HTMLTextAreaElement).value = '@zoe_writes started typing';
        open(first);
        expect(second.open).toBe(true);
        expect(need('#t1', HTMLTextAreaElement).value).toBe('@mert_codes ');
    });

    it('never prefills over text or with an invalid name, and closes an empty reply on Escape', async () => {
        mount('<textarea id="t">already here</textarea>');
        const area = need('#t', HTMLTextAreaElement);
        prefill(area, 'mert_codes');
        expect(area.value).toBe('already here');
        area.value = '';
        prefill(area, '<script>');
        expect(area.value).toBe('');
        mount(THREAD);
        bindReplies(document);
        const first = need('#r1', HTMLDetailsElement);
        open(first);
        need('#t1', HTMLTextAreaElement).value = ' ';
        need('#t1', HTMLTextAreaElement).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        await flush();
        expect(first.open).toBe(false);
    });
});
