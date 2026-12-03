import { easingOf, linear, tokens, type Easing } from './ease';

export type Group = 'opacity' | 'transform' | 'clip';
export type Property = 'opacity' | 'transform' | 'translate' | 'scale' | 'rotate' | 'clipPath';

export interface Frame {
    readonly offset?: number;
    readonly easing?: string;
    readonly opacity?: number | string;
    readonly transform?: string;
    readonly translate?: string;
    readonly scale?: string;
    readonly rotate?: string;
    readonly clipPath?: string;
}

export interface PlayOptions {
    readonly duration: number;
    readonly easing: string;
    readonly delay?: number;
    readonly fill?: FillMode;
    readonly pseudoElement?: string;
    readonly reduced?: boolean;
    readonly startTime?: number;
}

export interface Motion {
    readonly animation: Animation | null;
    readonly finished: Promise<boolean>;
    cancel(): void;
}

type Values = Partial<Record<Property, string>>;

interface Entry {
    readonly animation: Animation;
    readonly frames: readonly NormalFrame[];
    readonly easing: Easing;
    readonly duration: number;
    readonly delay: number;
    readonly props: readonly Property[];
}

interface NormalFrame {
    readonly offset: number;
    readonly easing: Easing | null;
    readonly values: Values;
}

const GROUP_OF: Readonly<Record<Property, Group>> = { opacity: 'opacity', transform: 'transform', translate: 'transform', scale: 'transform', rotate: 'transform', clipPath: 'clip' };
const CSS_NAME: Readonly<Record<Property, string>> = { opacity: 'opacity', transform: 'transform', translate: 'translate', scale: 'scale', rotate: 'rotate', clipPath: 'clip-path' };
const PROPERTIES = Object.keys(GROUP_OF) as Property[];
const NUMBER = /-?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:e[-+]?[0-9]+)?/gi;
const owners = new WeakMap<Element, Map<string, Entry>>();
const savedTransitions = new WeakMap<Element, string>();
export function reducedMotion(): boolean {
    return typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function key(group: Group, pseudo: string | undefined): string {
    return `${pseudo ?? ''}|${group}`;
}

function table(node: Element): Map<string, Entry> {
    let found = owners.get(node);
    if (found === undefined) {
        found = new Map();
        owners.set(node, found);
    }
    return found;
}

function valueText(value: number | string | undefined): string | undefined {
    return value === undefined ? undefined : typeof value === 'number' ? String(value) : value;
}

export function validFrames(group: Group, frames: readonly Frame[]): boolean {
    if (frames.length < 1) {
        return false;
    }
    for (const frame of frames) {
        for (const name of Object.keys(frame)) {
            if (name === 'offset' || name === 'easing') {
                continue;
            }
            if (!(PROPERTIES as readonly string[]).includes(name) || GROUP_OF[name as Property] !== group) {
                return false;
            }
        }
    }
    return true;
}

function normalise(frames: readonly Frame[], all: ReturnType<typeof tokens>): NormalFrame[] {
    const count = frames.length;
    return frames.map((frame, index) => {
        const values: Values = {};
        for (const name of PROPERTIES) {
            const value = valueText(frame[name]);
            if (value !== undefined) {
                values[name] = value;
            }
        }
        return { offset: frame.offset ?? (count === 1 ? 1 : index / (count - 1)), easing: frame.easing === undefined ? null : easingOf(frame.easing, all), values };
    });
}

function template(value: string): { readonly shape: string; readonly numbers: number[] } {
    const numbers: number[] = [];
    const shape = value.replace(NUMBER, (match) => {
        numbers.push(Number(match));
        return '\u0000';
    });
    return { shape, numbers };
}

export function mix(from: string, to: string, progress: number): string {
    const a = template(from);
    const b = template(to);
    if (a.shape !== b.shape || a.numbers.length !== b.numbers.length) {
        return progress < 0.5 ? from : to;
    }
    let index = 0;
    return a.shape.replace(/\u0000/g, () => {
        const start = a.numbers[index] ?? 0;
        const end = b.numbers[index] ?? 0;
        index += 1;
        const value = start + (end - start) * progress;
        return String(Math.round(value * 10_000) / 10_000);
    });
}

export function sampleFrames(frames: readonly NormalFrame[], easing: Easing, progress: number, props: readonly Property[]): Values {
    const eased = easing(Math.min(1, Math.max(0, progress)));
    const out: Values = {};
    for (const prop of props) {
        const stops = frames.filter((frame) => frame.values[prop] !== undefined);
        const first = stops[0];
        const last = stops[stops.length - 1];
        if (first === undefined || last === undefined) {
            continue;
        }
        if (eased <= first.offset || stops.length === 1) {
            out[prop] = first.values[prop] ?? '';
            continue;
        }
        if (eased >= last.offset) {
            out[prop] = last.values[prop] ?? '';
            continue;
        }
        for (let index = 0; index < stops.length - 1; index += 1) {
            const a = stops[index];
            const b = stops[index + 1];
            if (a === undefined || b === undefined || eased < a.offset || eased > b.offset) {
                continue;
            }
            const span = b.offset - a.offset;
            const local = span <= 0 ? 1 : (eased - a.offset) / span;
            out[prop] = mix(a.values[prop] ?? '', b.values[prop] ?? '', (a.easing ?? linear)(local));
            break;
        }
    }
    return out;
}

function localTime(entry: Entry): number {
    const time = entry.animation.currentTime;
    const value = typeof time === 'number' ? time : time === null ? 0 : Number(time);
    return Number.isFinite(value) ? value : 0;
}

export function current(node: Element, group: Group, pseudoElement?: string): Values | null {
    const entry = owners.get(node)?.get(key(group, pseudoElement));
    if (entry === undefined) {
        return null;
    }
    const time = localTime(entry);
    const progress = entry.duration <= 0 ? 1 : Math.min(1, Math.max(0, (time - entry.delay) / entry.duration));
    return sampleFrames(entry.frames, entry.easing, progress, entry.props);
}

export function running(node: Element, group: Group, pseudoElement?: string): boolean {
    return owners.get(node)?.has(key(group, pseudoElement)) === true;
}

export function tidy(node: Element): void {
    if (node.getAttribute('style') === '') {
        node.removeAttribute('style');
    }
}

function hints(node: Element): void {
    if (!(node instanceof HTMLElement || node instanceof SVGElement)) {
        return;
    }
    const entries = owners.get(node);
    const props = new Set<string>();
    for (const [name, entry] of entries ?? []) {
        if (name.startsWith('|')) {
            for (const prop of entry.props) {
                props.add(CSS_NAME[prop]);
            }
        }
    }
    const style = node.style;
    if (props.size === 0) {
        style.removeProperty('will-change');
        if (savedTransitions.has(node)) {
            const saved = savedTransitions.get(node) ?? '';
            savedTransitions.delete(node);
            if (saved === '') {
                style.removeProperty('transition');
            } else {
                style.setProperty('transition', saved);
            }
        }
        tidy(node);
        return;
    }
    style.setProperty('will-change', Array.from(props).sort().join(', '));
    if (!savedTransitions.has(node)) {
        savedTransitions.set(node, style.getPropertyValue('transition'));
        style.setProperty('transition', 'none');
    }
}

function release(node: Element, slot: string, entry: Entry): void {
    const map = owners.get(node);
    if (map?.get(slot) === entry) {
        map.delete(slot);
        if (map.size === 0) {
            owners.delete(node);
        }
        hints(node);
    }
}

const DONE: Motion = Object.freeze({ animation: null, finished: Promise.resolve(true), cancel: () => undefined });

export function stop(node: Element, group: Group, pseudoElement?: string): void {
    const slot = key(group, pseudoElement);
    const entry = owners.get(node)?.get(slot);
    if (entry !== undefined) {
        release(node, slot, entry);
        entry.animation.cancel();
    }
}

export function stopAll(node: Element): void {
    for (const group of ['opacity', 'transform', 'clip'] as const) {
        stop(node, group);
    }
}

export function play(node: Element, group: Group, frames: readonly Frame[], options: PlayOptions): Motion {
    if (!validFrames(group, frames)) {
        throw new Error('motion: only compositor properties of one group may be animated');
    }
    const all = tokens();
    const reduced = options.reduced ?? reducedMotion();
    if (reduced && group !== 'opacity') {
        stop(node, group, options.pseudoElement);
        return DONE;
    }
    const slot = key(group, options.pseudoElement);
    const previous = owners.get(node)?.get(slot);
    const duration = Math.max(0, reduced ? Math.min(options.duration, all.reduced) : options.duration);
    const delay = Math.max(0, reduced ? Math.min(options.delay ?? 0, all.reduced) : (options.delay ?? 0));
    if (typeof node.animate !== 'function') {
        if (previous !== undefined) {
            release(node, slot, previous);
        }
        return DONE;
    }
    const normal = normalise(frames, all);
    const props = PROPERTIES.filter((prop) => normal.some((frame) => frame.values[prop] !== undefined));
    const keyframes: Keyframe[] = normal.map((frame, index) => {
        const out: Keyframe = { offset: frame.offset };
        const source = frames[index];
        if (source?.easing !== undefined) {
            out.easing = source.easing;
        }
        for (const prop of props) {
            const value = frame.values[prop];
            if (value !== undefined) {
                out[prop] = value;
            }
        }
        return out;
    });
    const init: KeyframeAnimationOptions = { duration, delay, easing: options.easing, fill: options.fill ?? 'none' };
    if (options.pseudoElement !== undefined) {
        init.pseudoElement = options.pseudoElement;
    }
    let animation: Animation;
    try {
        animation = node.animate(keyframes, init);
    } catch {
        return DONE;
    }
    if (options.startTime !== undefined) {
        animation.startTime = options.startTime;
    }
    if (previous !== undefined) {
        owners.get(node)?.delete(slot);
        previous.animation.cancel();
    }
    const entry: Entry = { animation, frames: normal, easing: easingOf(options.easing, all), duration, delay, props };
    table(node).set(slot, entry);
    hints(node);
    const fill = options.fill ?? 'none';
    const finished = animation.finished.then(
        () => {
            if (fill === 'none' || fill === 'backwards') {
                release(node, slot, entry);
            }
            return true;
        },
        () => {
            release(node, slot, entry);
            return false;
        },
    );
    return {
        animation,
        finished,
        cancel: () => {
            release(node, slot, entry);
            animation.cancel();
        },
    };
}

export function together(node: Element, frames: readonly Frame[], options: PlayOptions): Motion {
    const groups = new Map<Group, Frame[]>();
    frames.forEach((frame) => {
        for (const group of ['opacity', 'transform', 'clip'] as const) {
            const part: Record<string, number | string> = {};
            let used = false;
            for (const [name, value] of Object.entries(frame)) {
                if (name === 'offset' || name === 'easing') {
                    part[name] = value as number | string;
                } else if (GROUP_OF[name as Property] === group) {
                    part[name] = value as number | string;
                    used = true;
                }
            }
            if (used) {
                const list = groups.get(group) ?? [];
                list.push(part as Frame);
                groups.set(group, list);
            }
        }
    });
    const motions = Array.from(groups.entries(), ([group, list]) => play(node, group, list, options));
    return combine(motions);
}

export function combine(motions: readonly Motion[]): Motion {
    if (motions.length === 0) {
        return DONE;
    }
    if (motions.length === 1 && motions[0] !== undefined) {
        return motions[0];
    }
    return {
        animation: motions.find((motion) => motion.animation !== null)?.animation ?? null,
        finished: Promise.all(motions.map((motion) => motion.finished)).then((all) => all.every(Boolean)),
        cancel: () => {
            for (const motion of motions) {
                motion.cancel();
            }
        },
    };
}

export function finishedAll(motions: readonly Motion[]): Promise<boolean> {
    return Promise.all(motions.map((motion) => motion.finished)).then((all) => all.every(Boolean));
}

