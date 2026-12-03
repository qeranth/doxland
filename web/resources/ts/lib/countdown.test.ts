import { afterEach, describe, expect, it, vi } from 'vitest';

import { ManualClock } from '../test/clock';
import { Countdown, MAX_COUNTDOWN_SECONDS } from './countdown';

afterEach(() => {
    vi.useRealTimers();
});

describe('countdown', () => {
    it('counts whole seconds down from the server value and fires zero once', async () => {
        const clock = new ManualClock();
        const countdown = new Countdown(3, clock);
        const ticks: number[] = [];
        let zero = 0;
        countdown.run(
            (left) => ticks.push(left),
            () => {
                zero += 1;
            },
        );
        expect(countdown.remaining()).toBe(3);
        await clock.advance(500);
        expect(countdown.remaining()).toBe(3);
        await clock.advance(10_000);
        expect(ticks).toEqual([3, 2, 1, 0]);
        expect(zero).toBe(1);
        expect(countdown.expired()).toBe(true);
    });

    it('ignores wall clock jumps because it only uses monotonic deltas', async () => {
        vi.useFakeTimers({ toFake: ['Date'] });
        vi.setSystemTime(new Date('2026-11-03T10:00:00Z'));
        const clock = new ManualClock();
        const countdown = new Countdown(1800, clock);
        countdown.run(
            () => undefined,
            () => undefined,
        );
        vi.setSystemTime(new Date('2026-11-04T10:00:00Z'));
        await clock.advance(1000);
        expect(countdown.remaining()).toBe(1799);
        vi.setSystemTime(new Date('2026-11-02T10:00:00Z'));
        await clock.advance(1000);
        expect(countdown.remaining()).toBe(1798);
    });

    it('never gains time when the monotonic clock steps back, and catches up after a sleep', () => {
        const clock = new ManualClock();
        clock.jump(10_000);
        const countdown = new Countdown(60, clock);
        clock.jump(-5000);
        expect(countdown.remaining()).toBe(60);
        clock.jump(5000 + 3_600_000);
        expect(countdown.remaining()).toBe(0);
    });

    it('re-arms after a reset and rejects malformed seconds', async () => {
        const clock = new ManualClock();
        const countdown = new Countdown(1, clock);
        let zero = 0;
        countdown.run(
            () => undefined,
            () => {
                zero += 1;
            },
        );
        await clock.advance(2000);
        expect(zero).toBe(1);
        countdown.reset(2);
        await clock.advance(3000);
        expect(zero).toBe(2);
        countdown.reset(0);
        expect(zero).toBe(2);
        for (const bad of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
            countdown.reset(bad);
            expect(countdown.remaining(), String(bad)).toBe(0);
        }
        countdown.reset(MAX_COUNTDOWN_SECONDS * 10);
        expect(countdown.remaining()).toBe(MAX_COUNTDOWN_SECONDS);
        countdown.stop();
        expect(clock.pending()).toEqual([]);
    });

    it('fires zero at once for a countdown that starts at zero', () => {
        const clock = new ManualClock();
        let zero = 0;
        new Countdown(0, clock).run(
            () => undefined,
            () => {
                zero += 1;
            },
        );
        expect(zero).toBe(1);
    });
});
