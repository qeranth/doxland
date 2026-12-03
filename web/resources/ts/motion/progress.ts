import { tokens, type MotionTokens } from './ease';
import { current, play, reducedMotion, stop, type Frame } from './run';

export const SHOW_AFTER_MS = 120;
export const APPEAR_MS = 160;
export const STEP_EVERY_MS = 250;
export const STEP_MS = 240;
export const STEPS = 32;
export const FIRST = 0.12;
export const DONE_MS = 160;
export const FADE_MS = 200;

export function trickleValues(): number[] {
    const values = [FIRST];
    for (let step = 1; step <= STEPS; step += 1) {
        const last = values[values.length - 1] ?? FIRST;
        values.push(last + (0.9 - last) * 0.1);
    }
    return values;
}

export function trickleDuration(): number {
    return STEPS * STEP_EVERY_MS + STEP_MS;
}

export function trickleFrames(navEase: string): { readonly scale: Frame[]; readonly opacity: Frame[] } {
    const total = trickleDuration();
    const values = trickleValues();
    const at = (ms: number): number => Math.round((ms / total) * 1_000_000) / 1_000_000;
    const scale: Frame[] = [{ offset: 0, easing: navEase, transform: 'scaleX(0)' }, { offset: at(APPEAR_MS), easing: 'linear', transform: `scaleX(${String(FIRST)})` }];
    for (let step = 1; step <= STEPS; step += 1) {
        const begin = step * STEP_EVERY_MS;
        scale.push({ offset: at(begin), easing: navEase, transform: `scaleX(${String(values[step - 1] ?? FIRST)})` });
        scale.push({ offset: step === STEPS ? 1 : at(begin + STEP_MS), easing: 'linear', transform: `scaleX(${String(values[step] ?? FIRST)})` });
    }
    const opacity: Frame[] = [
        { offset: 0, easing: navEase, opacity: 0 },
        { offset: at(APPEAR_MS), opacity: 1 },
        { offset: 1, opacity: 1 },
    ];
    return { scale, opacity };
}

export function scaleOf(transform: string | undefined): number | null {
    const match = transform === undefined ? null : /scaleX\(\s*(-?[0-9.]+)\s*\)/.exec(transform);
    return match === null ? null : Number(match[1]);
}

export class Progress {
    private node: HTMLElement | null = null;
    private shown = false;
    private showTimer: ReturnType<typeof setTimeout> | null = null;
    private finishing = false;

    constructor(
        private readonly doc: Document,
        private readonly motion: () => MotionTokens = () => tokens(),
    ) {}

    moving(): boolean {
        return this.shown || this.finishing;
    }

    start(): void {
        if (this.showTimer !== null || this.shown) {
            return;
        }
        this.showTimer = setTimeout(() => {
            this.showTimer = null;
            this.show();
        }, SHOW_AFTER_MS);
    }

    done(): void {
        if (this.showTimer !== null) {
            clearTimeout(this.showTimer);
            this.showTimer = null;
        }
        if (!this.shown) {
            return;
        }
        this.shown = false;
        const node = this.bar();
        const all = this.motion();
        if (reducedMotion()) {
            stop(node, 'transform');
            node.style.setProperty('transform', 'scaleX(0.5)');
            this.finish(play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.reduced, easing: all.fadeEase, fill: 'forwards', reduced: true }).finished);
            return;
        }
        const value = scaleOf(current(node, 'transform')?.transform) ?? FIRST;
        const opacity = Number(current(node, 'opacity')?.opacity ?? '1');
        const total = DONE_MS + FADE_MS;
        const split = Math.round((DONE_MS / total) * 100) / 100;
        play(node, 'transform', [{ offset: 0, easing: all.navEase, transform: `scaleX(${String(value)})` }, { offset: split, transform: 'scaleX(1)' }, { offset: 1, transform: 'scaleX(1)' }], { duration: total, easing: 'linear', fill: 'forwards' });
        this.finish(play(node, 'opacity', [{ offset: 0, opacity }, { offset: split, easing: all.fadeEase, opacity: 1 }, { offset: 1, opacity: 0 }], { duration: total, easing: 'linear', fill: 'forwards' }).finished);
    }

    private finish(work: Promise<boolean>): void {
        this.finishing = true;
        void work.then(() => {
            if (!this.shown) {
                this.finishing = false;
                const node = this.node;
                if (node !== null) {
                    stop(node, 'transform');
                    stop(node, 'opacity');
                    node.style.removeProperty('transform');
                }
            }
        });
    }

    private show(): void {
        const node = this.bar();
        const all = this.motion();
        this.shown = true;
        this.finishing = false;
        if (reducedMotion()) {
            stop(node, 'transform');
            node.style.setProperty('transform', 'scaleX(0.5)');
            play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase, fill: 'forwards', reduced: true });
            return;
        }
        node.style.removeProperty('transform');
        const frames = trickleFrames(all.navEase);
        const duration = trickleDuration();
        play(node, 'transform', frames.scale, { duration, easing: 'linear', fill: 'forwards' });
        play(node, 'opacity', frames.opacity, { duration, easing: 'linear', fill: 'forwards' });
    }

    private bar(): HTMLElement {
        if (this.node?.isConnected === true) {
            return this.node;
        }
        const existing = this.doc.querySelector('div.nav-progress');
        if (existing instanceof HTMLElement) {
            this.node = existing;
            return existing;
        }
        const node = this.doc.createElement('div');
        node.className = 'nav-progress';
        node.setAttribute('aria-hidden', 'true');
        this.doc.body.append(node);
        this.node = node;
        return node;
    }
}
