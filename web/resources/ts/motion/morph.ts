import { tokens } from './ease';
import { read } from './rects';
import { current, finishedAll, play, stop, type Motion } from './run';

export interface MorphOptions {
    readonly duration?: number;
    readonly easing?: string;
    readonly from?: number;
    readonly to?: number;
    readonly change?: () => void;
    readonly clip?: HTMLElement;
    readonly followers?: readonly HTMLElement[];
    readonly hold?: Promise<unknown>;
}

interface MorphState {
    readonly full: number;
    readonly base: number;
    readonly clip: HTMLElement;
    readonly followers: readonly HTMLElement[];
    readonly motions: readonly Motion[];
    readonly generation: number;
    readonly opening: boolean;
}

const BLEED = 16;
const SKIP = new Set(['script', 'template', 'dialog', 'style', 'link', 'meta', 'noscript']);
const states = new WeakMap<HTMLElement, MorphState>();
let generations = 0;

export function inset(bottom: number): string {
    return `inset(${String(-BLEED)}px ${String(-BLEED)}px ${String(Math.round(bottom * 100) / 100)}px ${String(-BLEED)}px)`;
}

export function insetBottom(value: string | undefined): number | null {
    if (value === undefined) {
        return null;
    }
    const match = /^inset\(\s*(-?[0-9.]+)px\s+(-?[0-9.]+)px\s+(-?[0-9.]+)px\s+(-?[0-9.]+)px/.exec(value.trim());
    return match === null ? null : Number(match[3]);
}

function contents(node: Element): boolean {
    return typeof getComputedStyle === 'function' && getComputedStyle(node).display === 'contents';
}

function collect(node: Element, out: HTMLElement[], below: number): void {
    if (!(node instanceof HTMLElement) || node.hidden || SKIP.has(node.localName) || node.hasAttribute('popover')) {
        return;
    }
    if (contents(node)) {
        for (const child of Array.from(node.children)) {
            collect(child, out, below);
        }
        return;
    }
    const boxes = node.getClientRects();
    const first = boxes[0];
    if (first === undefined || first.top > below) {
        return;
    }
    out.push(node);
}

export function followers(panel: Element, travel = 0): HTMLElement[] {
    const out: HTMLElement[] = [];
    const doc = panel.ownerDocument;
    const view = doc.defaultView;
    const below = (view?.innerHeight ?? Number.POSITIVE_INFINITY) + Math.max(0, travel);
    const stopAt = panel.closest('.wrap') ?? doc.body;
    let node: Element | null = panel;
    while (node !== null && node !== stopAt) {
        let sibling = node.nextElementSibling;
        while (sibling !== null) {
            collect(sibling, out, below);
            sibling = sibling.nextElementSibling;
        }
        node = node.parentElement;
    }
    const foot = doc.querySelector('footer.site-foot');
    if (foot instanceof HTMLElement && !out.includes(foot) && !foot.contains(panel)) {
        collect(foot, out, below);
    }
    return out;
}

export function below(list: readonly HTMLElement[], panel: Element): HTMLElement[] {
    const edge = panel.getBoundingClientRect().top + 0.5;
    return list.filter((node) => {
        const box = node.getClientRects()[0];
        return box !== undefined && box.top >= edge;
    });
}

function visibleOf(state: MorphState): number {
    const bottom = insetBottom(current(state.clip, 'clip')?.clipPath);
    return bottom === null ? (state.opening ? state.full : state.base) : Math.max(0, state.full - bottom);
}

function halt(state: MorphState): void {
    stop(state.clip, 'clip');
    for (const node of state.followers) {
        stop(node, 'transform');
    }
}

export function morphing(panel: HTMLElement): 'opening' | 'closing' | null {
    const state = states.get(panel);
    return state === undefined ? null : state.opening ? 'opening' : 'closing';
}

export async function open(panel: HTMLElement, options: MorphOptions = {}): Promise<boolean> {
    const all = tokens();
    const prior = states.get(panel);
    const base = options.from ?? 0;
    const start = prior === undefined ? base : visibleOf(prior);
    const candidates = prior?.followers ?? options.followers ?? followers(panel);
    const clip = options.clip ?? panel;
    if (prior !== undefined) {
        states.delete(panel);
        halt(prior);
    }
    options.change?.();
    const full = read(panel).height;
    const list = prior?.followers ?? below(candidates, panel);
    if (full - start <= 0.5) {
        return true;
    }
    const span = Math.max(1, full - base);
    const duration = (options.duration ?? all.morph) * Math.min(1, (full - start) / span);
    const easing = options.easing ?? all.navEase;
    const fill: FillMode = options.hold === undefined ? 'none' : 'forwards';
    const motions: Motion[] = [play(clip, 'clip', [{ clipPath: inset(full - start) }, { clipPath: inset(0) }], { duration, easing, fill })];
    for (const node of list) {
        motions.push(play(node, 'transform', [{ translate: `0px ${String(start - full)}px` }, { translate: '0px 0px' }], { duration, easing, fill }));
    }
    const generation = ++generations;
    const state: MorphState = { full, base, clip, followers: list, motions, generation, opening: true };
    states.set(panel, state);
    const done = await finishedAll(motions);
    if (options.hold !== undefined) {
        await options.hold.catch(() => undefined);
    }
    if (states.get(panel) === state) {
        states.delete(panel);
        if (options.hold !== undefined) {
            halt(state);
        }
    }
    return done;
}

export async function close(panel: HTMLElement, options: MorphOptions = {}): Promise<boolean> {
    const all = tokens();
    const prior = states.get(panel);
    const target = options.to ?? 0;
    const full = prior?.full ?? read(panel).height;
    const start = prior === undefined ? full : visibleOf(prior);
    const list = prior?.followers ?? below(options.followers ?? followers(panel, full - target), panel);
    const clip = options.clip ?? panel;
    if (prior !== undefined) {
        states.delete(panel);
        halt(prior);
    }
    const span = Math.max(1, full - target);
    const duration = (options.duration ?? all.morphOut) * Math.min(1, Math.max(0, start - target) / span);
    const easing = options.easing ?? all.fadeEase;
    const motions: Motion[] = [play(clip, 'clip', [{ clipPath: inset(full - start) }, { clipPath: inset(full - target) }], { duration, easing, fill: 'forwards' })];
    for (const node of list) {
        motions.push(play(node, 'transform', [{ translate: `0px ${String(start - full)}px` }, { translate: `0px ${String(target - full)}px` }], { duration, easing, fill: 'forwards' }));
    }
    const generation = ++generations;
    const state: MorphState = { full, base: target, clip, followers: list, motions, generation, opening: false };
    states.set(panel, state);
    const done = await finishedAll(motions);
    if (states.get(panel) !== state) {
        return false;
    }
    states.delete(panel);
    options.change?.();
    halt(state);
    return done;
}
