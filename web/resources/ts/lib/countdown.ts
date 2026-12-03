import type { PollClock } from './poller';

export const MAX_COUNTDOWN_SECONDS = 31_622_400;

function wholeSeconds(seconds: number): number {
    return Number.isSafeInteger(seconds) && seconds > 0 ? Math.min(seconds, MAX_COUNTDOWN_SECONDS) : 0;
}

export class Countdown {
    private seconds: number;
    private anchor: number;
    private cancel: (() => void) | null = null;
    private onTick: ((left: number) => void) | null = null;
    private onZero: (() => void) | null = null;
    private zeroSeen = false;

    constructor(
        seconds: number,
        private readonly clock: PollClock,
    ) {
        this.seconds = wholeSeconds(seconds);
        this.anchor = clock.now();
    }

    remaining(): number {
        const left = this.leftMs();
        return left <= 0 ? 0 : Math.ceil(left / 1000);
    }

    expired(): boolean {
        return this.leftMs() <= 0;
    }

    reset(seconds: number): void {
        this.seconds = wholeSeconds(seconds);
        this.anchor = this.clock.now();
        if (this.seconds > 0) {
            this.zeroSeen = false;
        }
        this.tick();
    }

    run(onTick: (left: number) => void, onZero: () => void): void {
        this.onTick = onTick;
        this.onZero = onZero;
        this.tick();
    }

    stop(): void {
        this.cancel?.();
        this.cancel = null;
        this.onTick = null;
        this.onZero = null;
    }

    private leftMs(): number {
        return this.seconds * 1000 - Math.max(0, this.clock.now() - this.anchor);
    }

    private tick(): void {
        this.cancel?.();
        this.cancel = null;
        const onTick = this.onTick;
        if (onTick === null) {
            return;
        }
        const leftMs = this.leftMs();
        const left = this.remaining();
        onTick(left);
        if (left === 0) {
            if (!this.zeroSeen) {
                this.zeroSeen = true;
                this.onZero?.();
            }
            return;
        }
        this.cancel = this.clock.later(
            () => {
                this.cancel = null;
                this.tick();
            },
            Math.max(1, Math.ceil(leftMs - (left - 1) * 1000)),
        );
    }
}
