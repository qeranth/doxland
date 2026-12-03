export type Easing = (progress: number) => number;

export interface MotionTokens {
    readonly navEase: string;
    readonly fadeEase: string;
    readonly nav: Easing;
    readonly fade: Easing;
    readonly out: number;
    readonly in: number;
    readonly shift: number;
    readonly reduced: number;
    readonly radius: number;
    readonly morph: number;
    readonly morphOut: number;
    readonly popIn: number;
    readonly popOut: number;
    readonly stagger: number;
    readonly zoom: number;
    readonly press: number;
    readonly sheet: number;
    readonly flash: number;
}

const EPSILON = 1e-7;
const CUBIC = /^cubic-bezier\(\s*(-?[0-9]*\.?[0-9]+)\s*,\s*(-?[0-9]*\.?[0-9]+)\s*,\s*(-?[0-9]*\.?[0-9]+)\s*,\s*(-?[0-9]*\.?[0-9]+)\s*\)$/;
const DURATION = /^([0-9]{1,4}(?:\.[0-9]+)?)(ms|s)$/;
const LENGTH = /^([0-9]{1,3}(?:\.[0-9]+)?)px$/;
const NAV_EASE = 'cubic-bezier(0.22, 1, 0.36, 1)';
const FADE_EASE = 'cubic-bezier(0, 0, 0.2, 1)';

export function bezier(x1: number, y1: number, x2: number, y2: number): Easing {
    const ax = 3 * x1 - 3 * x2 + 1;
    const bx = 3 * x2 - 6 * x1;
    const cx = 3 * x1;
    const ay = 3 * y1 - 3 * y2 + 1;
    const by = 3 * y2 - 6 * y1;
    const cy = 3 * y1;
    const sampleX = (t: number): number => ((ax * t + bx) * t + cx) * t;
    const sampleY = (t: number): number => ((ay * t + by) * t + cy) * t;
    const slopeX = (t: number): number => (3 * ax * t + 2 * bx) * t + cx;
    const solve = (x: number): number => {
        let t = x;
        for (let step = 0; step < 8; step += 1) {
            const error = sampleX(t) - x;
            if (Math.abs(error) < EPSILON) {
                return t;
            }
            const slope = slopeX(t);
            if (Math.abs(slope) < 1e-6) {
                break;
            }
            t -= error / slope;
        }
        let low = 0;
        let high = 1;
        t = x;
        for (let step = 0; step < 64 && high - low > EPSILON; step += 1) {
            const value = sampleX(t);
            if (Math.abs(value - x) < EPSILON) {
                return t;
            }
            if (value < x) {
                low = t;
            } else {
                high = t;
            }
            t = (low + high) / 2;
        }
        return t;
    };
    return (progress: number): number => {
        if (progress <= 0) {
            return 0;
        }
        if (progress >= 1) {
            return 1;
        }
        return sampleY(solve(progress));
    };
}

export const linear: Easing = (progress) => Math.min(1, Math.max(0, progress));

export function parseEasing(value: string): Easing | null {
    const text = value.trim();
    if (text === 'linear') {
        return linear;
    }
    const match = CUBIC.exec(text);
    if (match === null) {
        return null;
    }
    const [x1, y1, x2, y2] = [match[1], match[2], match[3], match[4]].map(Number);
    if (x1 === undefined || y1 === undefined || x2 === undefined || y2 === undefined || x1 < 0 || x1 > 1 || x2 < 0 || x2 > 1) {
        return null;
    }
    return bezier(x1, y1, x2, y2);
}

function duration(value: string, fallback: number): number {
    const match = DURATION.exec(value.trim());
    if (match === null) {
        return fallback;
    }
    const amount = Number(match[1]);
    return match[2] === 's' ? amount * 1000 : amount;
}

function length(value: string, fallback: number): number {
    const match = LENGTH.exec(value.trim());
    return match === null ? fallback : Number(match[1]);
}

export const DEFAULT_TOKENS: MotionTokens = Object.freeze({
    navEase: NAV_EASE,
    fadeEase: FADE_EASE,
    nav: bezier(0.22, 1, 0.36, 1),
    fade: bezier(0, 0, 0.2, 1),
    out: 100,
    in: 200,
    shift: 6,
    reduced: 120,
    radius: 2,
    morph: 220,
    morphOut: 180,
    popIn: 160,
    popOut: 120,
    stagger: 30,
    zoom: 300,
    press: 90,
    sheet: 260,
    flash: 420,
});

export function readMotionTokens(read: (name: string) => string): MotionTokens {
    const ease = (name: string, fallback: string): readonly [string, Easing] => {
        const text = read(name).trim();
        const parsed = CUBIC.test(text) ? parseEasing(text) : null;
        return parsed === null ? [fallback, parseEasing(fallback) ?? linear] : [text, parsed];
    };
    const [navEase, nav] = ease('--doxland-nav-ease', NAV_EASE);
    const [fadeEase, fade] = ease('--doxland-fade-ease', FADE_EASE);
    const d = DEFAULT_TOKENS;
    return Object.freeze({
        navEase,
        fadeEase,
        nav,
        fade,
        out: duration(read('--doxland-out'), d.out),
        in: duration(read('--doxland-in'), d.in),
        shift: length(read('--doxland-shift'), d.shift),
        reduced: duration(read('--doxland-reduced'), d.reduced),
        radius: length(read('--doxland-radius'), d.radius),
        morph: duration(read('--doxland-morph'), d.morph),
        morphOut: duration(read('--doxland-morph-out'), d.morphOut),
        popIn: duration(read('--doxland-pop-in'), d.popIn),
        popOut: duration(read('--doxland-pop-out'), d.popOut),
        stagger: duration(read('--doxland-stagger'), d.stagger),
        zoom: duration(read('--doxland-zoom'), d.zoom),
        press: duration(read('--doxland-press'), d.press),
        sheet: duration(read('--doxland-sheet'), d.sheet),
        flash: duration(read('--doxland-flash'), d.flash),
    });
}

let cached: MotionTokens | null = null;

export function tokens(doc: Document | null = typeof document === 'object' ? document : null): MotionTokens {
    if (cached !== null) {
        return cached;
    }
    if (doc === null || typeof getComputedStyle !== 'function') {
        return DEFAULT_TOKENS;
    }
    const style = getComputedStyle(doc.documentElement);
    cached = readMotionTokens((name) => style.getPropertyValue(name));
    return cached;
}

export function forgetTokens(): void {
    cached = null;
}

export function easingOf(value: string, all: MotionTokens): Easing {
    if (value === all.navEase) {
        return all.nav;
    }
    if (value === all.fadeEase) {
        return all.fade;
    }
    return parseEasing(value) ?? linear;
}
