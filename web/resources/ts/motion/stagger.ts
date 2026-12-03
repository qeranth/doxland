import { tokens } from './ease';
import { combine, play, stop, type Motion } from './run';

export const MAX_STAGGERED = 8;

export interface StaggerOptions {
    readonly delay?: number;
    readonly step?: number;
    readonly duration?: number;
    readonly shift?: number;
    readonly axis?: 'block' | 'inline';
    readonly delays?: readonly number[];
}

export function staggerDelay(index: number, step: number): number {
    return Math.min(index, MAX_STAGGERED - 1) * step;
}

export function enter(items: readonly HTMLElement[], options: StaggerOptions = {}): Motion {
    const all = tokens();
    const step = options.step ?? all.stagger;
    const duration = options.duration ?? all.in;
    const shift = options.shift ?? all.shift;
    const from = options.axis === 'inline' ? `${String(shift)}px 0px` : `0px ${String(shift)}px`;
    const motions: Motion[] = [];
    items.forEach((item, index) => {
        const delay = (options.delay ?? 0) + (options.delays?.[index] ?? staggerDelay(index, step));
        motions.push(play(item, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration, delay, easing: all.navEase, fill: 'both' }));
        if (shift !== 0) {
            motions.push(play(item, 'transform', [{ translate: from }, { translate: '0px 0px' }], { duration, delay, easing: all.navEase, fill: 'both' }));
        }
    });
    const together = combine(motions);
    void together.finished.then((done) => {
        if (!done) {
            return;
        }
        for (const item of items) {
            stop(item, 'opacity');
            stop(item, 'transform');
        }
    });
    return together;
}
