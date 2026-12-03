import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { fakeAnimations, type AnimationLog } from '../test/animation';
import { current, mix, play, running, stop, together, validFrames } from './run';

let log: AnimationLog;

beforeEach(() => {
    log = fakeAnimations();
    vi.stubGlobal('matchMedia', (query: string) => ({ matches: false, media: query, addEventListener: () => undefined, removeEventListener: () => undefined }));
    document.body.innerHTML = '<div id="box"></div>';
});

afterEach(() => {
    log.restore();
});

function box(): HTMLElement {
    const node = document.getElementById('box');
    if (node === null) {
        throw new Error('missing box');
    }
    return node;
}

describe('run.ts', () => {
    it('admits only compositor properties of the named group', () => {
        expect(validFrames('opacity', [{ opacity: 0 }, { opacity: 1 }])).toBe(true);
        expect(validFrames('transform', [{ translate: '0px 4px', scale: '1' }])).toBe(true);
        expect(validFrames('opacity', [{ translate: '0px 4px' }])).toBe(false);
        expect(() => play(box(), 'clip', [{ height: '10px' } as unknown as { clipPath: string }], { duration: 100, easing: 'linear' })).toThrow();
        expect(log.made).toHaveLength(0);
    });

    it('keeps one owner per element and group and cancels the replaced animation', async () => {
        const first = play(box(), 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 100, easing: 'linear' });
        const second = play(box(), 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 100, easing: 'linear' });
        const other = play(box(), 'transform', [{ translate: '0px 6px' }, { translate: '0px 0px' }], { duration: 100, easing: 'linear' });
        await expect(first.finished).resolves.toBe(false);
        expect(log.made[0]?.playState).toBe('idle');
        expect(log.made[1]?.playState).toBe('running');
        expect(log.made[2]?.playState).toBe('running');
        expect(running(box(), 'opacity')).toBe(true);
        log.made[1]?.finish();
        await expect(second.finished).resolves.toBe(true);
        expect(running(box(), 'opacity')).toBe(false);
        expect(running(box(), 'transform')).toBe(true);
        other.cancel();
        expect(running(box(), 'transform')).toBe(false);
    });

    it('computes the current value from currentTime, the keyframes and the easing, never from computed style', () => {
        const spy = vi.spyOn(globalThis, 'getComputedStyle');
        play(box(), 'clip', [{ clipPath: 'inset(0px 10px 0px 0px)' }, { clipPath: 'inset(0px 0px 0px 30px)' }], { duration: 200, easing: 'linear' });
        const animation = log.made[0];
        if (animation === undefined) {
            throw new Error('no animation');
        }
        animation.currentTime = 50;
        expect(current(box(), 'clip')?.clipPath).toBe('inset(0px 7.5px 0px 7.5px)');
        animation.currentTime = 200;
        expect(current(box(), 'clip')?.clipPath).toBe('inset(0px 0px 0px 30px)');
        expect(spy.mock.calls.filter((call) => call[0] === box())).toHaveLength(0);
    });

    it('applies per-keyframe easings and delays when it samples', () => {
        play(box(), 'transform', [{ offset: 0, easing: 'linear', transform: 'scaleX(0)' }, { offset: 0.5, transform: 'scaleX(0.5)' }, { offset: 1, transform: 'scaleX(0.5)' }], { duration: 100, delay: 20, easing: 'linear' });
        const animation = log.made[0];
        if (animation === undefined) {
            throw new Error('no animation');
        }
        animation.currentTime = 10;
        expect(current(box(), 'transform')?.transform).toBe('scaleX(0)');
        animation.currentTime = 45;
        expect(current(box(), 'transform')?.transform).toBe('scaleX(0.25)');
        animation.currentTime = 100;
        expect(current(box(), 'transform')?.transform).toBe('scaleX(0.5)');
    });

    it('sets will-change and no transitions while moving and clears both when done', async () => {
        box().style.setProperty('transition', 'color 120ms ease-out');
        const motion = together(box(), [{ opacity: 0, translate: '0px 6px' }, { opacity: 1, translate: '0px 0px' }], { duration: 100, easing: 'linear' });
        expect(log.made).toHaveLength(2);
        expect(box().style.getPropertyValue('will-change')).toBe('opacity, translate');
        expect(box().style.getPropertyValue('transition')).toBe('none');
        for (const animation of log.made) {
            animation.finish();
        }
        await expect(motion.finished).resolves.toBe(true);
        expect(box().style.getPropertyValue('will-change')).toBe('');
        expect(box().style.getPropertyValue('transition')).toBe('color 120ms ease-out');
    });

    it('maps movement to nothing and fades to at most 120 ms under reduced motion', async () => {
        const moved = play(box(), 'transform', [{ translate: '0px 6px' }, { translate: '0px 0px' }], { duration: 300, easing: 'linear', reduced: true });
        await expect(moved.finished).resolves.toBe(true);
        expect(log.made).toHaveLength(0);
        play(box(), 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 300, delay: 400, easing: 'linear', reduced: true });
        expect(log.made[0]?.options.duration).toBe(120);
        expect(log.made[0]?.options.delay).toBe(120);
        stop(box(), 'opacity');
    });

    it('mixes numbers inside matching templates and switches discrete values at half', () => {
        expect(mix('translate(0px, 10px) scale(1)', 'translate(20px, 0px) scale(2)', 0.5)).toBe('translate(10px, 5px) scale(1.5)');
        expect(mix('none', 'scale(2)', 0.4)).toBe('none');
        expect(mix('none', 'scale(2)', 0.6)).toBe('scale(2)');
    });
});
