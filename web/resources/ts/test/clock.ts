import type { PageSignals, PollClock } from '../lib/poller';

interface Timer {
    readonly at: number;
    readonly order: number;
    readonly callback: () => void;
}

export async function settle(rounds = 6): Promise<void> {
    for (let i = 0; i < rounds; i += 1) {
        await new Promise<void>((resolve) => {
            setTimeout(resolve, 0);
        });
    }
}

export class ManualClock implements PollClock {
    private time = 0;
    private sequence = 0;
    private readonly timers = new Map<number, Timer>();

    now(): number {
        return this.time;
    }

    later(callback: () => void, ms: number): () => void {
        this.sequence += 1;
        const id = this.sequence;
        this.timers.set(id, { at: this.time + Math.max(0, ms), order: id, callback });
        return () => {
            this.timers.delete(id);
        };
    }

    pending(): number[] {
        return [...this.timers.values()].map((timer) => timer.at - this.time).sort((a, b) => a - b);
    }

    jump(ms: number): void {
        this.time += ms;
    }

    async advance(ms: number): Promise<void> {
        const target = this.time + ms;
        for (;;) {
            let next: [number, Timer] | null = null;
            for (const entry of this.timers) {
                if (entry[1].at <= target && (next === null || entry[1].at < next[1].at || (entry[1].at === next[1].at && entry[1].order < next[1].order))) {
                    next = entry;
                }
            }
            if (next === null) {
                break;
            }
            this.timers.delete(next[0]);
            this.time = Math.max(this.time, next[1].at);
            next[1].callback();
            await settle(2);
        }
        this.time = target;
        await settle();
    }
}

export class ManualPage implements PageSignals {
    private shown = true;
    private readonly listeners = new Set<() => void>();

    visible(): boolean {
        return this.shown;
    }

    onReturn(listener: () => void): () => void {
        this.listeners.add(listener);
        return () => {
            this.listeners.delete(listener);
        };
    }

    get subscribers(): number {
        return this.listeners.size;
    }

    hide(): void {
        this.shown = false;
    }

    show(): void {
        this.shown = true;
        for (const listener of [...this.listeners]) {
            listener();
        }
    }
}
