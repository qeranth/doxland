import { tokens } from './ease';
import { read, relative, track, untrack, type Box } from './rects';
import { current, play, reducedMotion, stop, type Motion } from './run';

export interface Inset {
    readonly top: number;
    readonly right: number;
    readonly bottom: number;
    readonly left: number;
}

const INSET = /^inset\(\s*(-?[0-9.]+)px\s+(-?[0-9.]+)px\s+(-?[0-9.]+)px\s+(-?[0-9.]+)px/;
const PHONE = '(max-width: 639.98px)';
const LANDSCAPE_PHONE = '(min-width: 640px) and (pointer: coarse) and (max-height: 499.98px)';

export function glideDuration(distance: number, phone: boolean): number {
    const d = Math.abs(distance);
    return phone ? Math.min(300, Math.max(200, Math.round(170 + 0.25 * d))) : Math.min(340, Math.max(220, Math.round(180 + 0.2 * d)));
}

export function insetCss(inset: Inset, radius: number): string {
    const f = (n: number): string => `${String(Math.round(n * 100) / 100)}px`;
    return `inset(${f(inset.top)} ${f(inset.right)} ${f(inset.bottom)} ${f(inset.left)} round ${f(radius)})`;
}

export function parseInset(value: string | undefined): Inset | null {
    if (value === undefined) {
        return null;
    }
    const match = INSET.exec(value.trim());
    if (match === null) {
        return null;
    }
    const [top, right, bottom, left] = [match[1], match[2], match[3], match[4]].map(Number);
    return top === undefined || right === undefined || bottom === undefined || left === undefined || [top, right, bottom, left].some((n) => !Number.isFinite(n)) ? null : { top, right, bottom, left };
}

export function insetWithin(frame: Box, item: Box, ratio = 1): Inset {
    const snap = (value: number): number => Math.round(value * ratio) / ratio;
    const left = snap(item.left);
    const top = snap(item.top);
    const right = snap(item.left + item.width);
    const bottom = snap(item.top + item.height);
    return { top: top - frame.top, right: frame.left + frame.width - right, bottom: frame.top + frame.height - bottom, left: left - frame.left };
}

function matches(query: string): boolean {
    return typeof matchMedia === 'function' && matchMedia(query).matches;
}

export function phoneViewport(): boolean {
    return matches(PHONE);
}

export function phoneLayout(): boolean {
    return matches(PHONE) || matches(LANDSCAPE_PHONE);
}

interface Geometry {
    readonly list: Box;
    readonly items: readonly Box[];
}

export class InkGlide {
    private ink: HTMLElement | null = null;
    private list: HTMLElement | null = null;
    private links: Element[] = [];
    private geometry: Geometry | null = null;
    private motion: Motion | null = null;
    private target: Element | null = null;
    private generation = 0;
    private observed: Element[] = [];

    constructor(
        private readonly nav: HTMLElement,
        private readonly inkClass: 'nav-ink' | 'tabs-ink',
    ) {}

    gliding(): boolean {
        return this.motion !== null;
    }

    current(): Element | null {
        return this.target;
    }

    prepare(): boolean {
        const list = this.findList();
        if (list === null) {
            return false;
        }
        const links = this.itemsOf(list);
        if (this.ink !== null && this.ink.isConnected && this.list === list && this.ink.childElementCount === list.childElementCount && this.links.length === links.length && this.links.every((link, index) => link === links[index])) {
            return true;
        }
        this.release();
        const clone = list.cloneNode(true);
        if (!(clone instanceof HTMLElement)) {
            return false;
        }
        for (const node of [clone, ...Array.from(clone.querySelectorAll('*'))]) {
            for (const name of ['id', 'href', 'aria-current', 'tabindex', 'rel', 'data-prefetch', 'aria-label']) {
                node.removeAttribute(name);
            }
        }
        clone.classList.add(this.inkClass);
        clone.setAttribute('aria-hidden', 'true');
        clone.inert = true;
        const style = clone.style;
        style.setProperty('position', 'absolute');
        style.setProperty('margin', '0');
        style.setProperty('pointer-events', 'none');
        style.setProperty('user-select', 'none');
        style.setProperty('visibility', 'hidden');
        style.setProperty('box-sizing', 'border-box');
        style.setProperty('inset', 'auto');
        if (typeof getComputedStyle === 'function' && getComputedStyle(this.nav).position === 'static') {
            this.nav.style.setProperty('position', 'relative');
        }
        this.nav.append(clone);
        this.ink = clone;
        this.list = list;
        this.links = links;
        this.measure();
        const update = (): void => {
            this.measure();
        };
        this.observed = [list, ...links];
        for (const node of this.observed) {
            track(node, update);
        }
        return true;
    }

    async glide(from: Element, to: Element, commit: () => void): Promise<boolean> {
        const generation = ++this.generation;
        const all = tokens();
        if (!this.prepare() || this.ink === null || this.geometry === null) {
            commit();
            return true;
        }
        const ink = this.ink;
        const geometry = this.geometry;
        const toIndex = this.links.indexOf(to);
        const toBox = geometry.items[toIndex];
        if (toBox === undefined) {
            commit();
            return true;
        }
        const ratio = ink.ownerDocument.defaultView?.devicePixelRatio ?? 1;
        const frame: Box = { left: 0, top: 0, width: geometry.list.width, height: geometry.list.height };
        const live = this.motion === null ? null : parseInset(current(ink, 'clip')?.clipPath);
        const fromBox = geometry.items[this.links.indexOf(from)];
        const start = live ?? (fromBox === undefined ? null : insetWithin(frame, fromBox, ratio));
        const end = insetWithin(frame, toBox, ratio);
        this.target = to;
        this.nav.setAttribute('data-gliding', '');
        ink.style.setProperty('visibility', 'visible');
        let motion: Motion;
        if (reducedMotion() || start === null) {
            stop(ink, 'clip');
            ink.style.setProperty('clip-path', insetCss(end, all.radius));
            motion = play(ink, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase, fill: 'forwards', reduced: true });
        } else {
            const distance = Math.max(Math.abs(start.left - end.left), Math.abs(start.right - end.right));
            ink.style.removeProperty('clip-path');
            motion = play(ink, 'clip', [{ clipPath: insetCss(start, all.radius) }, { clipPath: insetCss(end, all.radius) }], { duration: glideDuration(distance, phoneViewport()), easing: all.navEase, fill: 'forwards' });
        }
        this.motion = motion;
        const done = await motion.finished;
        if (generation !== this.generation) {
            return false;
        }
        commit();
        this.settle();
        ink.style.setProperty('visibility', 'hidden');
        ink.style.removeProperty('clip-path');
        stop(ink, 'clip');
        stop(ink, 'opacity');
        this.motion = null;
        this.target = null;
        return done;
    }

    stop(): void {
        this.generation += 1;
        if (this.ink !== null) {
            stop(this.ink, 'clip');
            stop(this.ink, 'opacity');
            this.ink.style.setProperty('visibility', 'hidden');
        }
        this.motion = null;
        this.target = null;
        this.settle();
    }

    release(): void {
        for (const node of this.observed) {
            untrack(node);
        }
        this.observed = [];
        this.ink?.remove();
        this.ink = null;
        this.geometry = null;
    }

    private measure(): void {
        const list = this.list;
        const ink = this.ink;
        if (list === null || ink === null || !list.isConnected) {
            return;
        }
        const listBox = read(list);
        const navBox = read(this.nav);
        this.geometry = { list: listBox, items: this.links.map((link) => relative(read(link), listBox)) };
        const style = ink.style;
        style.setProperty('left', `${String(listBox.left - navBox.left - this.nav.clientLeft)}px`);
        style.setProperty('top', `${String(listBox.top - navBox.top - this.nav.clientTop)}px`);
        style.setProperty('width', `${String(listBox.width)}px`);
        style.setProperty('height', `${String(listBox.height)}px`);
    }

    private settle(): void {
        const nav = this.nav;
        const generation = this.generation;
        nav.setAttribute('data-settling', '');
        nav.removeAttribute('data-gliding');
        requestAnimationFrame(() => {
            requestAnimationFrame(() => {
                if (generation === this.generation && this.motion === null) {
                    nav.removeAttribute('data-settling');
                }
            });
        });
    }

    private findList(): HTMLElement | null {
        const list = this.nav.querySelector(`:scope > ul:not(.nav-ink):not(.tabs-ink)`);
        return list instanceof HTMLElement ? list : null;
    }

    private itemsOf(list: Element): Element[] {
        return Array.from(list.querySelectorAll(':scope > li:not(.tab-aside) > a'));
    }
}
