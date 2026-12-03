import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { below } from '../motion/morph';
import { instantAnimations } from '../test/animation';
import { flush, mount, need } from '../test/dom';
import { bubbleStates, entryShift } from './bubbles';
import { disclosureState, openDisclosure, rowsOf } from './disclose';
import { holdErrors, releaseErrors } from './form-motion';
import { countClass, frameAspect } from './photo-view';
import { boxLike, pressTarget } from './press';
import { recoverStale, staleAllowed } from '../nav/pages';

let restore: () => void = () => undefined;

beforeEach(() => {
    restore = instantAnimations();
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: false, media: query, addEventListener: () => undefined, removeEventListener: () => undefined }));
});

afterEach(() => {
    restore();
});

describe('disclosures', () => {
    it('stagger the rows of the content and pair a term with its description', () => {
        mount('<details id="d"><summary>about <span class="caret">v</span></summary><dl><dt>a</dt><dd>1</dd><dt>b</dt><dd>2</dd><dd>3</dd></dl></details><details id="e"><summary>more</summary><p>x</p><p hidden>y</p><p>z</p></details>');
        expect(rowsOf(need('#d', HTMLDetailsElement)).map((row) => row.map((node) => node.textContent).join('+'))).toEqual(['a+1', 'b+2+3']);
        expect(rowsOf(need('#e', HTMLDetailsElement)).map((row) => row.map((node) => node.textContent).join('+'))).toEqual(['x', 'z']);
    });

    it('open through the engine and report their state while they move', async () => {
        mount('<details id="d"><summary aria-expanded="false">about</summary><p>text</p></details>');
        const details = need('#d', HTMLDetailsElement);
        const opening = openDisclosure(details);
        expect(details.open).toBe(true);
        expect(disclosureState(details)).toBe('opening');
        expect(need('#d > summary', HTMLElement).getAttribute('aria-expanded')).toBe('true');
        await opening;
        await flush();
        expect(disclosureState(details)).toBe('open');
    });
});

describe('the height morph', () => {
    it('moves only what sits below the top of the panel, never a box on the same row', () => {
        mount('<div id="panel"></div><span id="beside"></span><p id="under"></p>');
        const panel = need('#panel', HTMLElement);
        vi.spyOn(panel, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 100, 300, 50));
        vi.spyOn(need('#beside', HTMLElement), 'getClientRects').mockReturnValue([new DOMRect(200, 60, 40, 20)] as unknown as DOMRectList);
        vi.spyOn(need('#under', HTMLElement), 'getClientRects').mockReturnValue([new DOMRect(0, 150, 300, 20)] as unknown as DOMRectList);
        expect(below([need('#beside', HTMLElement), need('#under', HTMLElement)], panel).map((node) => node.id)).toEqual(['under']);
    });
});

describe('message bubbles', () => {
    it('enter from their own side, mirrored right to left, and remember sending states', () => {
        expect(entryShift(true, false)).toBe(12);
        expect(entryShift(false, false)).toBe(-12);
        expect(entryShift(true, true)).toBe(-12);
        expect(entryShift(false, true)).toBe(12);
        mount('<ol id="t"><li class="dm-msg" data-id="a" data-mine><p>hi</p><span class="dm-state" data-state="sending">sending</span></li><li class="dm-msg" data-id="b"><p>yo</p></li></ol>');
        expect([...bubbleStates(need('#t', HTMLElement))]).toEqual([
            ['a', 'sending'],
            ['b', 'received'],
        ]);
    });
});

describe('form errors', () => {
    it('hold the error lines out of the first frame and reveal them, then focus the summary', async () => {
        vi.useFakeTimers();
        mount('<main id="m"><div class="error-summary" id="form-errors" tabindex="-1"><p>[!] fix</p></div><div class="field"><input id="title" aria-describedby="title-error"><span class="field-error" id="title-error">too long</span></div></main>');
        const held = holdErrors(need('#m', HTMLElement));
        expect(held.nodes).toHaveLength(2);
        expect(need('#form-errors', HTMLElement).hidden).toBe(true);
        expect(need('#title-error', HTMLElement).hidden).toBe(true);
        const focused: string[] = [];
        releaseErrors(held, 200, (node) => focused.push(node.id));
        vi.advanceTimersByTime(260);
        vi.useRealTimers();
        await flush();
        expect(need('#form-errors', HTMLElement).hidden).toBe(false);
        expect(need('#title-error', HTMLElement).hidden).toBe(false);
        expect(focused).toEqual(['form-errors']);
        expect(document.querySelector('.field > .state-layer[data-layer="danger"]')).not.toBeNull();
    });
});

describe('pressed feedback', () => {
    it('finds what can be pressed and tells boxes from text', () => {
        mount('<p><a href="/x" id="a"><span id="in">x</span></a></p><label id="l"><input type="radio" name="v" id="r"> me</label><input id="t"><dialog class="viewer"><button id="vb">close</button></dialog>');
        expect(pressTarget(need('#in', HTMLElement))?.id).toBe('a');
        expect(pressTarget(need('#l', HTMLElement))?.id).toBe('l');
        expect(pressTarget(need('#t', HTMLElement))).toBeNull();
        expect(pressTarget(need('#vb', HTMLElement))).toBeNull();
        expect(boxLike({ display: 'inline', borderTopWidth: '1px', backgroundColor: 'rgb(0, 0, 0)' })).toBe(false);
        expect(boxLike({ display: 'flex', borderTopWidth: '1px', backgroundColor: 'rgba(0, 0, 0, 0)' })).toBe(true);
        expect(boxLike({ display: 'block', borderTopWidth: '0px', backgroundColor: 'rgba(0, 0, 0, 0)' })).toBe(false);
    });
});

describe('photos', () => {
    it('name the grid by count and clamp a single frame between 4:5 and 2:1', () => {
        expect([1, 3, 9, 10, 40].map(countClass)).toEqual(['ph-n1', 'ph-n3', 'ph-n9', 'ph-n10', 'ph-n10']);
        expect(frameAspect(1600, 1200)).toBe(1.3333);
        expect(frameAspect(900, 1600)).toBe(0.8);
        expect(frameAspect(2520, 1080)).toBe(2);
        expect(frameAspect(0, 10)).toBeNull();
    });
});

describe('stale assets after a deploy', () => {
    it('loads the document once per page within ten minutes and never during a submit', () => {
        const store = new Map<string, string>();
        const reload = vi.fn();
        const win = { location: { pathname: '/p/x', reload } as unknown as Location, sessionStorage: { getItem: (key: string) => store.get(key) ?? null, setItem: (key: string, value: string) => void store.set(key, value) } as unknown as Storage };
        expect(recoverStale(win)).toBe(true);
        expect(recoverStale(win)).toBe(false);
        expect(reload).toHaveBeenCalledTimes(1);
        expect(staleAllowed(1_000_000, '0')).toBe(true);
        expect(staleAllowed(1_000_000, String(1_000_000 - 60_000))).toBe(false);
        expect(staleAllowed(1_000_000, null)).toBe(true);
    });
});
