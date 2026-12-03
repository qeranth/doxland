import { describe, expect, it } from 'vitest';

import { bezier, DEFAULT_TOKENS, linear, parseEasing, readMotionTokens } from './ease';

function reference(x1: number, y1: number, x2: number, y2: number, x: number): number {
    const at = (t: number, a: number, b: number): number => 3 * (1 - t) * (1 - t) * t * a + 3 * (1 - t) * t * t * b + t * t * t;
    let low = 0;
    let high = 1;
    for (let step = 0; step < 200; step += 1) {
        const mid = (low + high) / 2;
        if (at(mid, x1, x2) < x) {
            low = mid;
        } else {
            high = mid;
        }
    }
    return at((low + high) / 2, y1, y2);
}

describe('the cubic-bezier solver', () => {
    it('matches a bisection reference to 1e-6 for the doxland curves and steep ones', () => {
        const curves: [number, number, number, number][] = [
            [0.22, 1, 0.36, 1],
            [0, 0, 0.2, 1],
            [0.25, 0.1, 0.25, 1],
            [0.9, 0, 0.1, 1],
            [0, 0, 1, 1],
        ];
        for (const [x1, y1, x2, y2] of curves) {
            const solve = bezier(x1, y1, x2, y2);
            for (let index = 0; index <= 1000; index += 1) {
                const x = index / 1000;
                expect(Math.abs(solve(x) - reference(x1, y1, x2, y2, x))).toBeLessThan(1e-6);
            }
        }
    });

    it('clamps outside the unit interval and parses only valid curves', () => {
        const solve = bezier(0.22, 1, 0.36, 1);
        expect(solve(-1)).toBe(0);
        expect(solve(2)).toBe(1);
        expect(parseEasing('linear')).toBe(linear);
        expect(parseEasing('cubic-bezier(1.2, 0, 0, 1)')).toBeNull();
        expect(parseEasing('ease-in')).toBeNull();
        expect(parseEasing('cubic-bezier(0, 0, 0.2, 1)')?.(0.5)).toBeCloseTo(reference(0, 0, 0.2, 1, 0.5), 6);
    });

    it('reads the motion tokens and falls back to the documented values', () => {
        const values: Record<string, string> = { '--doxland-morph': '250ms', '--doxland-zoom': '0.4s', '--doxland-nav-ease': 'cubic-bezier(0.22, 1, 0.36, 1)', '--doxland-shift': 'oops' };
        const read = readMotionTokens((name) => values[name] ?? '');
        expect(read.morph).toBe(250);
        expect(read.zoom).toBe(400);
        expect(read.shift).toBe(DEFAULT_TOKENS.shift);
        expect(read.flash).toBe(420);
        expect(read.fadeEase).toBe('cubic-bezier(0, 0, 0.2, 1)');
    });
});
