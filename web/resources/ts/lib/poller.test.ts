import { describe, expect, it } from 'vitest';

import { ManualClock, ManualPage } from '../test/clock';
import { AGAIN, Poller, STOP, type PollPlan, type PollStep } from './poller';

const PLAN: PollPlan = { visibleMs: 3000, hiddenMs: 15_000, failureMaxMs: 60_000, minGapMs: 1000, lifetimeMs: null };

interface Harness {
    readonly clock: ManualClock;
    readonly page: ManualPage;
    readonly poller: Poller;
    readonly times: number[];
    readonly steps: PollStep[];
    expired: number;
}

function harness(plan: PollPlan = PLAN, task?: () => Promise<PollStep>): Harness {
    const clock = new ManualClock();
    const page = new ManualPage();
    const times: number[] = [];
    const steps: PollStep[] = [];
    const state: Harness = {
        clock,
        page,
        times,
        steps,
        expired: 0,
        poller: new Poller(
            task ??
                (() => {
                    times.push(clock.now());
                    return Promise.resolve(steps.shift() ?? AGAIN);
                }),
            plan,
            clock,
            page,
            () => {
                state.expired += 1;
            },
        ),
    };
    return state;
}

describe('poller', () => {
    it('polls every 3 s while visible and every 15 s while hidden', async () => {
        const h = harness();
        h.poller.start();
        await h.clock.advance(9000);
        expect(h.times).toEqual([3000, 6000, 9000]);
        h.page.hide();
        await h.clock.advance(31_000);
        expect(h.times).toEqual([3000, 6000, 9000, 12_000, 27_000]);
    });

    it('polls at once when the page comes back, but never twice within the minimum gap', async () => {
        const h = harness();
        h.poller.start();
        h.page.hide();
        await h.clock.advance(3000);
        await h.clock.advance(5000);
        h.page.show();
        await h.clock.advance(0);
        expect(h.times).toEqual([3000, 8000]);
        h.page.show();
        h.page.show();
        await h.clock.advance(999);
        expect(h.times).toEqual([3000, 8000]);
        await h.clock.advance(1);
        expect(h.times).toEqual([3000, 8000, 9000]);
    });

    it('backs off exponentially on errors up to the cap, honours retry-after and recovers', async () => {
        const h = harness();
        h.steps.push(...Array.from({ length: 6 }, (): PollStep => ({ kind: 'retry', afterMs: null })), { kind: 'retry', afterMs: 120_000 }, AGAIN, AGAIN);
        h.poller.start(0);
        await h.clock.advance(0);
        await h.clock.advance(400_000);
        const gaps = h.times.slice(1).map((time, index) => time - (h.times[index] ?? 0));
        expect(gaps.slice(0, 8)).toEqual([6000, 12_000, 24_000, 48_000, 60_000, 60_000, 120_000, 3000]);
        expect(h.poller.failureCount).toBe(0);
    });

    it('stops for good on a stop step and unsubscribes from the page', async () => {
        const h = harness();
        h.steps.push(AGAIN, STOP);
        h.poller.start();
        expect(h.page.subscribers).toBe(1);
        await h.clock.advance(60_000);
        expect(h.times).toEqual([3000, 6000]);
        expect(h.poller.active).toBe(false);
        expect(h.page.subscribers).toBe(0);
        h.page.show();
        h.poller.poke();
        await h.clock.advance(60_000);
        expect(h.times).toEqual([3000, 6000]);
    });

    it('never runs two polls at once and runs one more after a poke during a poll', async () => {
        const clock = new ManualClock();
        let running = 0;
        let most = 0;
        const times: number[] = [];
        let release: (() => void) | null = null;
        const page = new ManualPage();
        const poller = new Poller(
            () =>
                new Promise<PollStep>((resolve) => {
                    running += 1;
                    most = Math.max(most, running);
                    times.push(clock.now());
                    release = () => {
                        running -= 1;
                        resolve(AGAIN);
                    };
                }),
            PLAN,
            clock,
            page,
        );
        poller.start(0);
        await clock.advance(0);
        page.show();
        poller.poke();
        await clock.advance(10_000);
        expect(times).toEqual([0]);
        (release as (() => void) | null)?.();
        await clock.advance(0);
        await clock.advance(1000);
        expect(times).toEqual([0, 10_000]);
        expect(most).toBe(1);
    });

    it('treats a throwing task as a retry', async () => {
        let calls = 0;
        const h = harness(PLAN, () => {
            calls += 1;
            return Promise.reject(new Error('boom'));
        });
        h.poller.start(0);
        await h.clock.advance(0);
        expect(h.poller.failureCount).toBe(1);
        expect(h.clock.pending()).toEqual([6000]);
        await h.clock.advance(6000);
        expect(calls).toBe(2);
    });

    it('ends at its lifetime and reports the expiry once', async () => {
        const h = harness({ ...PLAN, lifetimeMs: 10_000 });
        h.poller.start();
        await h.clock.advance(60_000);
        expect(h.times).toEqual([3000, 6000, 9000]);
        expect(h.expired).toBe(1);
        expect(h.poller.active).toBe(false);
    });

    it('keeps the visible cadence for a while after a hand-off even when hidden', async () => {
        const h = harness();
        h.poller.start();
        h.page.hide();
        await h.clock.advance(3000);
        h.poller.boost(10_000);
        await h.clock.advance(12_000);
        expect(h.times).toEqual([3000, 6000, 9000, 12_000, 15_000]);
        await h.clock.advance(30_000);
        expect(h.times.slice(5)).toEqual([30_000, 45_000]);
    });

    it('drops the answer of a poll that was stopped while in flight', async () => {
        let resolveTask: ((step: PollStep) => void) | null = null;
        const clock = new ManualClock();
        const poller = new Poller(
            () =>
                new Promise<PollStep>((resolve) => {
                    resolveTask = resolve;
                }),
            PLAN,
            clock,
            new ManualPage(),
        );
        poller.start(0);
        await clock.advance(0);
        poller.stop();
        (resolveTask as ((step: PollStep) => void) | null)?.(AGAIN);
        await clock.advance(0);
        expect(clock.pending()).toEqual([]);
        expect(poller.active).toBe(false);
    });
});
