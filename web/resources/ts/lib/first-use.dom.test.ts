import { afterEach, describe, expect, it, vi } from 'vitest';

import { flush, mount, need } from '../test/dom';
import { onFirstUse } from './first-use';

describe('first use of a lazily loaded control', () => {
    const controller = new AbortController();

    afterEach(() => {
        document.body.replaceChildren();
    });

    it('replays a click that nothing handled once the module is loaded', async () => {
        mount('<div id="bar"><button type="button" id="chip">[ +1 ]</button></div>');
        const bar = need('#bar', HTMLDivElement);
        const chip = need('#chip', HTMLButtonElement);
        const seen = vi.fn();
        chip.addEventListener('click', seen);
        const load = vi.fn(() => Promise.resolve());
        onFirstUse(bar, load, controller.signal);
        chip.click();
        expect(seen).not.toHaveBeenCalled();
        await flush();
        expect(load).toHaveBeenCalledTimes(1);
        expect(seen).toHaveBeenCalledTimes(1);
    });

    it('never replays a click that a document handler already acted on, so a disclosure toggles once', async () => {
        mount('<div id="bar"><details id="picker"><summary>[ + ]</summary><p>chips</p></details></div>');
        const bar = need('#bar', HTMLDivElement);
        const picker = need('#picker', HTMLDetailsElement);
        const summary = need('#picker > summary', HTMLElement);
        const toggles: boolean[] = [];
        const handler = (event: MouseEvent): void => {
            if (event.target instanceof Element && event.target.closest('summary') === summary) {
                event.preventDefault();
                picker.open = !picker.open;
                toggles.push(picker.open);
            }
        };
        document.addEventListener('click', handler, { capture: true });
        const load = vi.fn(() => Promise.resolve());
        onFirstUse(bar, load, controller.signal);
        summary.click();
        await flush();
        document.removeEventListener('click', handler, { capture: true });
        expect(load).toHaveBeenCalledTimes(1);
        expect(toggles).toEqual([true]);
        expect(picker.open).toBe(true);
    });
});
