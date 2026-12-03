import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { mount, need } from '../test/dom';
import { bindTooltips, hideTooltip, showTooltip } from './tooltip';

function tip(): HTMLElement | null {
    const node = document.getElementById('doxland-tip');
    return node instanceof HTMLElement && !node.hidden ? node : null;
}

function pointer(type: string, target: Element, related: Element | null = null, pointerType = 'mouse'): void {
    const event = new PointerEvent(type, { bubbles: true, relatedTarget: related, pointerType });
    target.dispatchEvent(event);
}

beforeEach(() => {
    vi.useFakeTimers();
    mount(
        '<p class="meta"><time id="t" datetime="2026-11-04T09:00:00Z" title="4 Nov 2026, 10:00" tabindex="0" data-when="past">2 hours ago</time> ' +
            '<span class="rank rank-rich" id="r" title="paid once, kept for life">[rich]</span> <span id="plain" title="native only">x</span></p>' +
            '<button type="button" id="chip" data-reaction="plus" title="agree, 3" aria-describedby="other">+1 3</button><p id="away">away</p>',
    );
    bindTooltips(document);
});

afterEach(() => {
    hideTooltip();
    vi.useRealTimers();
});

describe('tooltips', () => {
    it('takes over the title so nothing shows twice, and leaves other titles alone', () => {
        expect(need('#t', HTMLElement).hasAttribute('title')).toBe(false);
        expect(need('#t', HTMLElement).dataset['tipText']).toBe('4 Nov 2026, 10:00');
        expect(need('#r', HTMLElement).hasAttribute('title')).toBe(false);
        expect(need('#plain', HTMLElement).getAttribute('title')).toBe('native only');
    });

    it('shows after 300 ms of hover and stays while the pointer moves onto it', () => {
        const rank = need('#r', HTMLElement);
        pointer('pointerover', rank);
        vi.advanceTimersByTime(299);
        expect(tip()).toBeNull();
        vi.advanceTimersByTime(1);
        expect(tip()?.textContent).toBe('paid once, kept for life');
        expect(tip()?.getAttribute('role')).toBe('tooltip');
        expect(rank.getAttribute('aria-describedby')).toBe('doxland-tip');
        const node = tip();
        if (node === null) {
            throw new Error('no tip');
        }
        pointer('pointerout', rank, node);
        node.dispatchEvent(new Event('pointerenter'));
        vi.advanceTimersByTime(500);
        expect(tip()).not.toBeNull();
        node.dispatchEvent(new Event('pointerleave'));
        vi.advanceTimersByTime(100);
        expect(tip()).toBeNull();
        expect(rank.hasAttribute('aria-describedby')).toBe(false);
    });

    it('shows at once on keyboard focus and hides on Escape and blur, keeping other descriptions', () => {
        const chip = need('#chip', HTMLButtonElement);
        chip.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
        expect(tip()?.textContent).toBe('agree, 3');
        expect(chip.getAttribute('aria-describedby')).toBe('other doxland-tip');
        document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
        expect(tip()).toBeNull();
        expect(chip.getAttribute('aria-describedby')).toBe('other');
        need('#t', HTMLElement).dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
        expect(tip()?.textContent).toBe('4 Nov 2026, 10:00');
        need('#t', HTMLElement).dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
        expect(tip()).toBeNull();
    });

    it('ignores touch hover, places itself below when there is no room above and writes text only', () => {
        pointer('pointerover', need('#r', HTMLElement), null, 'touch');
        vi.advanceTimersByTime(400);
        expect(tip()).toBeNull();
        const time = need('#t', HTMLElement);
        time.dataset['tipText'] = '<b>bold</b>';
        vi.spyOn(time, 'getBoundingClientRect').mockReturnValue(new DOMRect(5, 2, 50, 20));
        showTooltip(time);
        expect(tip()?.querySelector('b')).toBeNull();
        expect(tip()?.textContent).toBe('<b>bold</b>');
        expect(tip()?.classList.contains('tooltip-below')).toBe(true);
    });
});
