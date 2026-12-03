import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { fakeAnimations, type AnimationLog } from '../test/animation';
import { close, followers, inset, insetBottom, open } from './morph';
import { running } from './run';

let log: AnimationLog;

beforeEach(() => {
    log = fakeAnimations();
    vi.spyOn(Element.prototype, 'getClientRects').mockImplementation(function rects(this: Element) {
        return [new DOMRect(0, this.id === 'd' ? 0 : 500, 300, 20)] as unknown as DOMRectList;
    });
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: false, media: query, addEventListener: () => undefined, removeEventListener: () => undefined }));
    document.body.innerHTML = [
        '<div class="wrap"><header class="site-head">head</header>',
        '<main id="main"><section id="s"><details id="d"><summary>about</summary><dl id="panel"><dt>a</dt><dd>b</dd></dl></details><p id="after">after</p><script>0</script><template></template><p hidden>hidden</p></section><p id="tail">tail</p></main>',
        '<footer class="site-foot">foot</footer></div>',
    ].join('');
});

afterEach(() => {
    log.restore();
});

function need(id: string): HTMLElement {
    const node = document.getElementById(id);
    if (node === null) {
        throw new Error(id);
    }
    return node;
}

describe('the height morph', () => {
    it('lists the followers of the panel and of each ancestor up to .wrap, skipping what renders nothing, and the footer', () => {
        expect(followers(need('d')).map((node) => node.id || node.className)).toEqual(['after', 'tail', 'site-foot']);
    });

    it('opens by revealing with a bottom clip while the followers travel the same distance', async () => {
        const details = need('d');
        let height = 20;
        vi.spyOn(details, 'getBoundingClientRect').mockImplementation(() => new DOMRect(0, 0, 300, height));
        const opened = open(details, {
            from: 20,
            change: () => {
                (details as HTMLDetailsElement).open = true;
                height = 120;
            },
        });
        expect((details as HTMLDetailsElement).open).toBe(true);
        const clip = log.made.find((animation) => animation.target === details);
        expect(clip?.keyframes[0]?.['clipPath']).toBe(inset(100));
        expect(clip?.keyframes[1]?.['clipPath']).toBe(inset(0));
        const moved = log.made.filter((animation) => animation.target !== details);
        expect(moved.map((animation) => animation.keyframes[0]?.['translate'])).toEqual(['0px -100px', '0px -100px', '0px -100px']);
        expect(new Set(log.made.map((animation) => animation.options.duration)).size).toBe(1);
        for (const animation of log.made) {
            animation.finish();
        }
        await expect(opened).resolves.toBe(true);
    });

    it('closes in reverse and removes the panel from the flow in the task that ends the morph', async () => {
        const details = need('d') as HTMLDetailsElement;
        details.open = true;
        vi.spyOn(details, 'getBoundingClientRect').mockImplementation(() => new DOMRect(0, 0, 300, 120));
        const order: string[] = [];
        const closed = close(details, {
            to: 20,
            change: () => {
                order.push(`change:${String(running(need('after'), 'transform'))}`);
                details.open = false;
            },
        });
        const clip = log.made.find((animation) => animation.target === details);
        expect(insetBottom(String(clip?.keyframes[1]?.['clipPath']))).toBe(100);
        expect(log.made.every((animation) => animation.options.fill === 'forwards')).toBe(true);
        for (const animation of log.made) {
            animation.finish();
        }
        await expect(closed).resolves.toBe(true);
        expect(order).toEqual(['change:true']);
        expect(details.open).toBe(false);
        expect(running(need('after'), 'transform')).toBe(false);
        expect(running(details, 'clip')).toBe(false);
    });

    it('reverses an open in progress from its current height with the time of the remaining distance', async () => {
        const details = need('d') as HTMLDetailsElement;
        let height = 20;
        vi.spyOn(details, 'getBoundingClientRect').mockImplementation(() => new DOMRect(0, 0, 300, height));
        const opened = open(details, {
            from: 20,
            easing: 'linear',
            change: () => {
                details.open = true;
                height = 120;
            },
        });
        const first = log.made[0];
        if (first === undefined) {
            throw new Error('no clip');
        }
        first.currentTime = Number(first.options.duration) / 2;
        const closed = close(details, { to: 20, easing: 'linear', change: () => (details.open = false) });
        await expect(opened).resolves.toBe(false);
        const reverse = log.made.find((animation, index) => index > 0 && animation.target === details);
        expect(insetBottom(String(reverse?.keyframes[0]?.['clipPath']))).toBe(50);
        expect(Number(reverse?.options.duration)).toBeCloseTo(180 / 2, 5);
        for (const animation of log.made) {
            animation.finish();
        }
        await expect(closed).resolves.toBe(true);
    });
});
