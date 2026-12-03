export interface PollClock {
    now(): number;
    later(callback: () => void, ms: number): () => void;
}

export interface PageSignals {
    visible(): boolean;
    onReturn(listener: () => void): () => void;
}

export type PollStep = { readonly kind: 'again' } | { readonly kind: 'stop' } | { readonly kind: 'retry'; readonly afterMs: number | null };

export interface PollPlan {
    readonly visibleMs: number;
    readonly hiddenMs: number;
    readonly failureMaxMs: number;
    readonly minGapMs: number;
    readonly lifetimeMs: number | null;
}

export const AGAIN: PollStep = { kind: 'again' };
export const STOP: PollStep = { kind: 'stop' };
const MAX_FAILURE_EXPONENT = 16;

export const browserClock: PollClock = {
    now: () => performance.now(),
    later: (callback, ms) => {
        const handle = setTimeout(callback, ms);
        return () => {
            clearTimeout(handle);
        };
    },
};

export const browserPage: PageSignals = {
    visible: () => document.visibilityState !== 'hidden',
    onReturn: (listener) => {
        const onVisibility = (): void => {
            if (document.visibilityState === 'visible') {
                listener();
            }
        };
        const onShow = (event: PageTransitionEvent): void => {
            if (event.persisted) {
                listener();
            }
        };
        document.addEventListener('visibilitychange', onVisibility);
        addEventListener('pageshow', onShow);
        addEventListener('online', listener);
        return () => {
            document.removeEventListener('visibilitychange', onVisibility);
            removeEventListener('pageshow', onShow);
            removeEventListener('online', listener);
        };
    },
};

export class Poller {
    private cancelTimer: (() => void) | null = null;
    private unsubscribe: (() => void) | null = null;
    private running = false;
    private inFlight = false;
    private queued = false;
    private failures = 0;
    private boostedUntil = Number.NEGATIVE_INFINITY;
    private lastRunAt = Number.NEGATIVE_INFINITY;
    private startedAt = 0;
    private generation = 0;

    constructor(
        private readonly task: () => Promise<PollStep>,
        private readonly plan: PollPlan,
        private readonly clock: PollClock,
        private readonly page: PageSignals,
        private readonly onExpire: () => void = () => undefined,
    ) {}

    get active(): boolean {
        return this.running;
    }

    get failureCount(): number {
        return this.failures;
    }

    start(delayMs: number = this.interval()): void {
        if (this.running) {
            return;
        }
        this.running = true;
        this.startedAt = this.clock.now();
        this.unsubscribe = this.page.onReturn(() => {
            this.poke();
        });
        this.schedule(delayMs);
    }

    stop(): void {
        this.running = false;
        this.generation += 1;
        this.cancelTimer?.();
        this.cancelTimer = null;
        this.unsubscribe?.();
        this.unsubscribe = null;
    }

    poke(): void {
        if (!this.running) {
            return;
        }
        if (this.inFlight) {
            this.queued = true;
            return;
        }
        this.schedule(Math.max(0, this.lastRunAt + this.plan.minGapMs - this.clock.now()));
    }

    boost(durationMs: number): void {
        this.boostedUntil = Math.max(this.boostedUntil, this.clock.now() + durationMs);
        if (this.running && !this.inFlight && this.failures === 0) {
            this.schedule(Math.max(0, Math.min(this.plan.visibleMs, this.lastRunAt + this.plan.visibleMs - this.clock.now())));
        }
    }

    interval(): number {
        if (this.failures > 0) {
            return Math.min(this.plan.failureMaxMs, this.plan.visibleMs * 2 ** Math.min(this.failures, MAX_FAILURE_EXPONENT));
        }
        return this.page.visible() || this.clock.now() < this.boostedUntil ? this.plan.visibleMs : this.plan.hiddenMs;
    }

    private schedule(delayMs: number): void {
        this.cancelTimer?.();
        this.cancelTimer = null;
        let delay = Math.max(0, delayMs);
        if (this.plan.lifetimeMs !== null) {
            delay = Math.min(delay, Math.max(0, this.startedAt + this.plan.lifetimeMs - this.clock.now()));
        }
        this.cancelTimer = this.clock.later(() => {
            this.cancelTimer = null;
            void this.run();
        }, delay);
    }

    private expired(): boolean {
        return this.plan.lifetimeMs !== null && this.clock.now() - this.startedAt >= this.plan.lifetimeMs;
    }

    private async run(): Promise<void> {
        if (!this.running || this.inFlight) {
            return;
        }
        if (this.expired()) {
            this.stop();
            this.onExpire();
            return;
        }
        const generation = this.generation;
        this.inFlight = true;
        this.queued = false;
        this.lastRunAt = this.clock.now();
        let step: PollStep;
        try {
            step = await this.task();
        } catch {
            step = { kind: 'retry', afterMs: null };
        }
        this.inFlight = false;
        if (generation !== this.generation || !this.running) {
            return;
        }
        if (step.kind === 'stop') {
            this.stop();
            return;
        }
        this.failures = step.kind === 'retry' ? this.failures + 1 : 0;
        if (this.queued && step.kind === 'again') {
            this.queued = false;
            this.poke();
            return;
        }
        this.queued = false;
        const base = this.interval();
        this.schedule(step.kind === 'retry' && step.afterMs !== null ? Math.max(base, step.afterMs) : base);
    }
}
