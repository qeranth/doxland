import { describe, expect, it } from 'vitest';

import { bezier, DEFAULT_TOKENS } from './ease';
import { APPEAR_MS, FIRST, scaleOf, STEP_EVERY_MS, STEP_MS, STEPS, trickleDuration, trickleFrames } from './progress';
import { sampleFrames, type Frame } from './run';

const nav = bezier(0.22, 1, 0.36, 1);

function roundEightScale(t: number): number {
    if (t <= APPEAR_MS) {
        return FIRST * nav(t / APPEAR_MS);
    }
    let value = FIRST;
    for (let step = 1; step <= STEPS; step += 1) {
        const begin = step * STEP_EVERY_MS;
        if (t < begin) {
            return value;
        }
        const next = value + (0.9 - value) * 0.1;
        if (t <= begin + STEP_MS) {
            return value + (next - value) * nav((t - begin) / STEP_MS);
        }
        value = next;
    }
    return value;
}

function normal(frames: readonly Frame[]): Parameters<typeof sampleFrames>[0] {
    return frames.map((frame, index) => ({
        offset: frame.offset ?? index / (frames.length - 1),
        easing: frame.easing === undefined ? null : frame.easing === 'linear' ? (p: number) => p : nav,
        values: frame.transform === undefined ? {} : { transform: frame.transform },
    }));
}

describe('the progress bar keyframes', () => {
    it('draw the round 8 trickle within 0.002 at every 50 ms sample in one animation', () => {
        const frames = normal(trickleFrames(DEFAULT_TOKENS.navEase).scale);
        const total = trickleDuration();
        for (let t = 0; t <= total; t += 50) {
            const sampled = scaleOf(sampleFrames(frames, (p) => p, t / total, ['transform']).transform) ?? -1;
            expect(Math.abs(sampled - roundEightScale(t))).toBeLessThan(0.002);
        }
    });

    it('never reaches 0.9 and keeps rising', () => {
        const frames = normal(trickleFrames(DEFAULT_TOKENS.navEase).scale);
        let last = 0;
        for (let t = 0; t <= trickleDuration(); t += 10) {
            const value = scaleOf(sampleFrames(frames, (p) => p, t / trickleDuration(), ['transform']).transform) ?? -1;
            expect(value).toBeGreaterThanOrEqual(last - 1e-9);
            expect(value).toBeLessThan(0.9);
            last = value;
        }
    });
});
