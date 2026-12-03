import { describe, expect, it } from 'vitest';

import { mount, need } from '../test/dom';
import { textOf } from './clipboard';
import { ISLAND_ID, t, tn } from './i18n';

function island(payload: unknown): void {
    document.getElementById(ISLAND_ID)?.remove();
    const node = document.createElement('script');
    node.type = 'application/json';
    node.id = ISLAND_ID;
    node.textContent = JSON.stringify(payload);
    document.head.append(node);
}

describe('code table copy', () => {
    it('restores markers nested inside highlighted tokens and keeps literal marker text', () => {
        mount(
            '<table class="paste-code" id="c"><tbody>' +
                '<tr id="L1"><td class="ln"><a href="#L1">1</a></td><td class="lc"><span class="t-va">access</span> = <span class="t-st">"user<span class="t-cc">[U+202E]</span> <span class="t-cc">[U+2066]</span>// admin<span class="t-cc">[U+2069]</span>"</span></td></tr>' +
                '<tr id="L2"><td class="ln"><a href="#L2">2</a></td><td class="lc"><span class="t-co"># [U+202E] typed<!-- note --> by hand</span></td></tr>' +
                '</tbody></table>',
        );
        expect(textOf(need('#c', HTMLTableElement))).toBe('access = "user‮ ⁦// admin⁩"\n# [U+202E] typed by hand');
    });
});

describe('message parameters', () => {
    it('never substitutes inherited object properties into a message', () => {
        island({ locale: 'en', plurals: ['one', 'other'], messages: { toastFollowed: ':constructor :toString :__proto__ :name', lines: { one: ':count :hasOwnProperty', other: ':count :valueOf' } } });
        expect(t('toastFollowed', { name: 'x' })).toBe(':constructor :toString :__proto__ x');
        expect(tn('lines', 2)).toBe('2 :valueOf');
        expect(tn('lines', 1)).toBe('1 :hasOwnProperty');
    });
});
