import { tokens, type Easing, type MotionTokens } from './ease';
import { nextFrame, yieldTask } from './frame';
import { phoneLayout } from './glide';
import { read, type Box } from './rects';
import { finishedAll, play, reducedMotion, stop, type Frame, type Motion } from './run';

export const FOOT_MS = 300;
export const HEAD_OUT_MS = 120;
export const HEAD_IN_MS = 180;
export const HEAD_IN_DELAY_MS = 60;
export const THEME_MS = 200;
export const MAX_WAIT_MS = 300;
const SAMPLES = 24;
const MORPH_GROUPS = ['site-head', 'banner', 'nav-main', 'nav-acct', 'main'] as const;
const SILENT = new Set(['script', 'noscript', 'template', 'style', 'link']);

export type Direction = 'forward' | 'back' | 'same';

export interface SwapPlan {
    readonly direction: Direction;
    readonly form: boolean;
    readonly headChange: boolean;
    readonly themeChange: boolean;
    readonly tabs: Element | null;
    readonly scrollFrom: number;
    readonly scrollTo: () => number;
    readonly calm: boolean;
    swap(): void;
    after(): void;
    ready(): void;
}

interface ViewTransitionLike {
    readonly ready: Promise<void>;
    readonly finished: Promise<void>;
    readonly updateCallbackDone: Promise<void>;
}

type StartTransition = (options: unknown) => ViewTransitionLike;

export interface TranslatePart {
    readonly distance: number;
    readonly duration: number;
    readonly delay: number;
    readonly easing: Easing;
}

export function sampledTranslate(parts: readonly TranslatePart[], total: number, samples = SAMPLES): Frame[] {
    const frames: Frame[] = [];
    for (let index = 0; index <= samples; index += 1) {
        const time = (total * index) / samples;
        let y = 0;
        for (const part of parts) {
            const local = part.duration <= 0 ? 1 : Math.min(1, Math.max(0, (time - part.delay) / part.duration));
            y += part.distance * (1 - part.easing(local));
        }
        frames.push({ offset: index / samples, translate: `0px ${String(Math.round(y * 100) / 100)}px` });
    }
    return frames;
}

function viewTransitions(doc: Document): StartTransition | null {
    const start: unknown = Reflect.get(doc, 'startViewTransition');
    return typeof start === 'function' ? (options) => Reflect.apply(start, doc, [options]) as ViewTransitionLike : null;
}

function visibleBanner(header: Element): HTMLElement | null {
    for (const node of Array.from(header.querySelectorAll('pre.banner'))) {
        if (node instanceof HTMLElement && node.getClientRects().length > 0) {
            return node;
        }
    }
    return null;
}

function setName(node: Element | null, name: string): void {
    if (node instanceof HTMLElement) {
        node.style.setProperty('view-transition-name', name);
    }
}

function clearNames(doc: Document): void {
    for (const node of Array.from(doc.querySelectorAll('header.site-head, header.site-head pre.banner, nav.nav-main, nav.nav-acct, main#main, footer.site-foot, .tabs[data-tabs]'))) {
        if (node instanceof HTMLElement) {
            node.style.removeProperty('view-transition-name');
        }
    }
}

function renders(node: Element): boolean {
    return !SILENT.has(node.localName) && !(node instanceof HTMLElement && node.hidden);
}

function pseudoMotion(doc: Document, pseudo: string, frames: readonly Frame[], options: { readonly duration: number; readonly delay?: number; readonly easing: string; readonly fill?: FillMode }, group: 'opacity' | 'transform'): Motion {
    return play(doc.documentElement, group, frames, { ...options, fill: options.fill ?? 'both', pseudoElement: pseudo, reduced: false });
}

function uaAnimations(doc: Document): Animation[] {
    return typeof doc.getAnimations === 'function' ? doc.getAnimations() : [];
}

function pseudoOf(animation: Animation): string | null {
    const effect = animation.effect;
    return effect instanceof KeyframeEffect ? effect.pseudoElement : null;
}

function cancelUa(doc: Document, prefixes: readonly string[]): void {
    for (const animation of uaAnimations(doc)) {
        const pseudo = pseudoOf(animation);
        if (pseudo !== null && prefixes.some((prefix) => pseudo.startsWith(prefix)) && typeof CSSAnimation === 'function' && animation instanceof CSSAnimation) {
            animation.cancel();
        }
    }
}

export function groupMorph(first: Keyframe | undefined, last: Keyframe | undefined): { readonly from: string; readonly to: string } | null {
    if (first === undefined || last === undefined) {
        return null;
    }
    const width = (frame: Keyframe): number => Number.parseFloat(String(frame['width'] ?? ''));
    const transform = (frame: Keyframe): string => {
        const value = frame['transform'];
        return typeof value === 'string' && value !== '' ? value : 'none';
    };
    const oldWidth = width(first);
    const newWidth = width(last);
    const scale = Number.isFinite(oldWidth) && Number.isFinite(newWidth) && newWidth > 0 ? oldWidth / newWidth : 1;
    const from = transform(first);
    const to = transform(last);
    return { from: `${from === 'none' ? '' : `${from} `}scale(${String(Math.round(scale * 10_000) / 10_000)})`, to: `${to === 'none' ? '' : `${to} `}scale(1)` };
}

export class Transitions {
    private active: Promise<void> | null = null;
    private readonly ghosts = new Set<HTMLElement>();

    constructor(
        private readonly doc: Document,
        private readonly motion: () => MotionTokens = () => tokens(),
    ) {}

    async settle(): Promise<void> {
        const running = this.active;
        if (running === null) {
            return;
        }
        await Promise.race([running, new Promise<void>((resolve) => setTimeout(resolve, MAX_WAIT_MS))]);
    }

    run(plan: SwapPlan): Promise<void> {
        this.dropGhosts();
        const work = this.choose(plan).finally(() => {
            if (this.active === work) {
                this.active = null;
            }
        });
        this.active = work;
        return work;
    }

    private choose(plan: SwapPlan): Promise<void> {
        if (reducedMotion()) {
            return this.reduced(plan);
        }
        const start = viewTransitions(this.doc);
        if (start !== null && !plan.form && plan.calm && !phoneLayout()) {
            return this.withView(start, plan);
        }
        return this.fallback(plan);
    }

    private main(): HTMLElement | null {
        const main = this.doc.getElementById('main');
        return main instanceof HTMLElement ? main : null;
    }

    private fadeTargets(plan: SwapPlan, scrolled: boolean): HTMLElement[] {
        if (scrolled) {
            const wrap = this.doc.querySelector('.wrap');
            return wrap instanceof HTMLElement ? [wrap] : [];
        }
        const main = this.main();
        if (main === null) {
            return [];
        }
        const keep = plan.tabs;
        if (keep === null || !main.contains(keep)) {
            return [main];
        }
        const targets: HTMLElement[] = [];
        let node: Element = keep;
        while (node !== main && node.parentElement !== null) {
            for (const sibling of Array.from(node.parentElement.children)) {
                if (sibling !== node && sibling instanceof HTMLElement && renders(sibling)) {
                    targets.push(sibling);
                }
            }
            node = node.parentElement;
        }
        return targets;
    }

    private headerBottom(): number {
        const header = this.doc.querySelector('header.site-head');
        return header === null ? 0 : read(header).top + read(header).height;
    }

    private dropGhosts(): void {
        for (const ghost of this.ghosts) {
            stop(ghost, 'opacity');
            ghost.remove();
        }
        this.ghosts.clear();
    }

    private ghost(header: HTMLElement, box: Box): HTMLElement | null {
        const clone = header.cloneNode(true);
        if (!(clone instanceof HTMLElement)) {
            return null;
        }
        for (const node of [clone, ...Array.from(clone.querySelectorAll('*'))]) {
            node.removeAttribute('id');
            node.removeAttribute('data-gliding');
        }
        for (const ink of Array.from(clone.querySelectorAll('.nav-ink'))) {
            ink.remove();
        }
        clone.setAttribute('aria-hidden', 'true');
        clone.classList.add('head-ghost');
        clone.inert = true;
        const style = clone.style;
        style.setProperty('position', 'absolute');
        style.setProperty('margin', '0');
        style.setProperty('left', `${String(box.left)}px`);
        style.setProperty('top', `${String(box.top)}px`);
        style.setProperty('width', `${String(box.width)}px`);
        style.setProperty('height', `${String(box.height)}px`);
        style.setProperty('pointer-events', 'none');
        style.setProperty('z-index', '25');
        style.setProperty('background', 'var(--doxland-bg)');
        this.doc.body.append(clone);
        this.ghosts.add(clone);
        return clone;
    }

    private fadeGhost(ghost: HTMLElement, duration: number, easing: string): Promise<boolean> {
        return play(ghost, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration, easing, fill: 'forwards', reduced: false }).finished.then((done) => {
            stop(ghost, 'opacity');
            ghost.remove();
            this.ghosts.delete(ghost);
            return done;
        });
    }

    private async fallback(plan: SwapPlan): Promise<void> {
        const all = this.motion();
        const doc = this.doc;
        const scrolled = !plan.form && plan.scrollFrom > this.headerBottom();
        const outgoing = this.fadeTargets(plan, scrolled);
        const footer = doc.querySelector('footer.site-foot');
        const footBefore = footer instanceof HTMLElement ? read(footer).top - window.scrollY : 0;
        const header = doc.querySelector('header.site-head');
        const morphHead = plan.headChange && header instanceof HTMLElement && !phoneLayout();
        const headBefore = header instanceof HTMLElement && !scrolled ? read(header) : null;
        const outs = outgoing.map((node) => play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.out, easing: all.fadeEase, fill: 'forwards', reduced: false }));
        await finishedAll(outs);
        const ghost = morphHead && header instanceof HTMLElement && headBefore !== null ? this.ghost(header, headBefore) : null;
        plan.swap();
        plan.ready();
        for (const node of outgoing) {
            stop(node, 'opacity');
        }
        const headAfter = header instanceof HTMLElement && !scrolled ? read(header) : null;
        const grown = headBefore !== null && headAfter !== null ? headAfter.height - headBefore.height : 0;
        const incoming = scrolled ? outgoing : this.fadeTargets(plan, false);
        const work: Promise<boolean>[] = [];
        const main = this.main();
        const shiftMain = !plan.form;
        for (const node of incoming) {
            work.push(play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.in, easing: plan.form ? all.fadeEase : all.navEase, fill: 'backwards', reduced: false }).finished);
            const followsHead = morphHead && Math.abs(grown) > 0.5 && (node === main || node === footer);
            if (followsHead) {
                continue;
            }
            if (shiftMain) {
                work.push(play(node, 'transform', [{ translate: `0px ${String(all.shift)}px` }, { translate: '0px 0px' }], { duration: all.in, easing: all.navEase, fill: 'backwards', reduced: false }).finished);
            }
        }
        if (footer instanceof HTMLElement && !scrolled) {
            const footAfter = read(footer).top - window.scrollY;
            const delta = footBefore - footAfter;
            if (Math.abs(delta) > 0.5 && !(morphHead && Math.abs(grown) > 0.5)) {
                work.push(play(footer, 'transform', [{ translate: `0px ${String(delta)}px` }, { translate: '0px 0px' }], { duration: FOOT_MS, easing: all.navEase, reduced: false }).finished);
            } else if (morphHead && Math.abs(grown) > 0.5) {
                work.push(play(footer, 'transform', sampledTranslate([{ distance: delta, duration: FOOT_MS, delay: 0, easing: all.nav }], FOOT_MS), { duration: FOOT_MS, easing: 'linear', reduced: false }).finished);
            }
        }
        if (scrolled && header instanceof HTMLElement) {
            const box = read(header);
            if (box.top + box.height - window.scrollY > 0) {
                work.push(play(header, 'transform', [{ translate: `0px ${String(-box.height)}px` }, { translate: '0px 0px' }], { duration: FOOT_MS, easing: all.navEase, reduced: false }).finished);
            }
        }
        if (morphHead && header instanceof HTMLElement && headBefore !== null && headAfter !== null) {
            work.push(...this.morphHeader(header, headBefore, headAfter, ghost, main, shiftMain, all));
        } else if (ghost !== null) {
            work.push(this.fadeGhost(ghost, HEAD_OUT_MS, all.fadeEase));
        }
        await nextFrame();
        await yieldTask();
        plan.after();
        await Promise.all(work);
    }

    private morphHeader(header: HTMLElement, from: Box, to: Box, ghost: HTMLElement | null, main: HTMLElement | null, shiftMain: boolean, all: MotionTokens): Promise<boolean>[] {
        const work: Promise<boolean>[] = [];
        const grown = to.height - from.height;
        if (ghost !== null) {
            work.push(this.fadeGhost(ghost, HEAD_OUT_MS, all.fadeEase));
        }
        if (grown > 0.5) {
            work.push(play(header, 'clip', [{ clipPath: `inset(0px 0px ${String(grown)}px 0px)` }, { clipPath: 'inset(0px 0px 0px 0px)' }], { duration: FOOT_MS, easing: all.navEase, reduced: false }).finished);
        }
        if (grown < -0.5) {
            const after = typeof getComputedStyle === 'function' ? getComputedStyle(header, '::after').content : 'none';
            if (after !== 'none' && after !== 'normal') {
                work.push(play(header, 'transform', [{ translate: `0px ${String(-grown)}px` }, { translate: '0px 0px' }], { duration: FOOT_MS, easing: all.navEase, pseudoElement: '::after', reduced: false }).finished);
            }
        }
        if (Math.abs(grown) > 0.5 && main !== null) {
            const parts: TranslatePart[] = [{ distance: -grown, duration: FOOT_MS, delay: 0, easing: all.nav }];
            if (shiftMain) {
                parts.push({ distance: all.shift, duration: all.in, delay: 0, easing: all.nav });
            }
            work.push(play(main, 'transform', sampledTranslate(parts, FOOT_MS), { duration: FOOT_MS, easing: 'linear', reduced: false }).finished);
        }
        for (const child of Array.from(header.children)) {
            if (child instanceof HTMLElement && renders(child)) {
                work.push(play(child, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: HEAD_IN_MS, delay: HEAD_IN_DELAY_MS, easing: all.fadeEase, fill: 'backwards', reduced: false }).finished);
            }
        }
        return work;
    }

    private async reduced(plan: SwapPlan): Promise<void> {
        const all = this.motion();
        const main = this.main();
        const header = this.doc.querySelector('header.site-head');
        const before = header instanceof HTMLElement ? read(header) : null;
        const out = main === null ? null : play(main, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.reduced / 2, easing: all.fadeEase, fill: 'forwards', reduced: false });
        await (out?.finished ?? Promise.resolve(true));
        const ghost = plan.headChange && header instanceof HTMLElement && before !== null && !phoneLayout() ? this.ghost(header, before) : null;
        plan.swap();
        plan.ready();
        if (main !== null) {
            stop(main, 'opacity');
        }
        const work: Promise<boolean>[] = [];
        if (main !== null) {
            work.push(play(main, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase, fill: 'backwards', reduced: false }).finished);
        }
        if (ghost !== null) {
            work.push(this.fadeGhost(ghost, all.reduced, all.fadeEase));
        }
        await nextFrame();
        await yieldTask();
        plan.after();
        await Promise.all(work);
    }

    private async withView(start: StartTransition, plan: SwapPlan): Promise<void> {
        const all = this.motion();
        const doc = this.doc;
        const header = doc.querySelector('header.site-head');
        const footer = doc.querySelector('footer.site-foot');
        const headBottom = this.headerBottom();
        const stillScroll = (): boolean => Math.abs(plan.scrollTo() - plan.scrollFrom) < 1;
        const headSeen = plan.scrollFrom < headBottom;
        const nameShell = (phase: 'old' | 'new'): void => {
            if (headSeen || phase === 'new') {
                setName(header, 'site-head');
            }
            if (header !== null && (plan.headChange || headSeen)) {
                setName(visibleBanner(header), 'banner');
                setName(doc.querySelector('nav.nav-main'), 'nav-main');
                setName(doc.querySelector('nav.nav-acct'), 'nav-acct');
            }
            if (phase === 'old' || stillScroll()) {
                setName(this.main(), 'main');
                setName(footer, 'site-foot');
                if (plan.tabs !== null) {
                    setName(plan.tabs, 'nav-tabs');
                }
            }
        };
        nameShell('old');
        const types = ['nav', plan.direction === 'back' ? 'nav-back' : plan.direction === 'same' ? 'nav-same' : 'nav-forward', ...(plan.headChange ? ['nav-head'] : [])];
        const update = (): void => {
            clearNames(doc);
            plan.swap();
            nameShell('new');
        };
        let transition: ViewTransitionLike;
        try {
            transition = start({ update, types });
        } catch {
            try {
                transition = start(update);
            } catch {
                clearNames(doc);
                plan.swap();
                plan.ready();
                plan.after();
                return;
            }
        }
        try {
            await transition.updateCallbackDone;
        } catch {
            clearNames(doc);
            plan.ready();
            plan.after();
            return;
        }
        plan.after();
        try {
            await transition.ready;
        } catch {
            clearNames(doc);
            plan.ready();
            return;
        }
        const groups = new Map<string, { readonly from: string; readonly to: string }>();
        if (plan.headChange) {
            for (const animation of uaAnimations(doc)) {
                const pseudo = pseudoOf(animation);
                const name = MORPH_GROUPS.find((candidate) => pseudo === `::view-transition-group(${candidate})`);
                const effect = animation.effect;
                if (name === undefined || !(effect instanceof KeyframeEffect)) {
                    continue;
                }
                const frames = effect.getKeyframes();
                const morph = groupMorph(frames[0], frames[frames.length - 1]);
                if (morph !== null) {
                    groups.set(name, morph);
                    animation.cancel();
                }
            }
        }
        cancelUa(doc, ['::view-transition-old(', '::view-transition-new(']);
        for (const animation of uaAnimations(doc)) {
            const pseudo = pseudoOf(animation);
            if (pseudo !== null && pseudo.startsWith('::view-transition-group(')) {
                animation.effect?.updateTiming({ duration: FOOT_MS, easing: all.navEase });
            }
        }
        for (const [name, morph] of groups) {
            pseudoMotion(doc, `::view-transition-group(${name})`, [{ transform: morph.from }, { transform: morph.to }], { duration: FOOT_MS, easing: all.navEase }, 'transform');
        }
        const fade = (pseudo: string, from: number, to: number, duration: number, delay: number, easing: string): void => {
            pseudoMotion(doc, pseudo, [{ opacity: from }, { opacity: to }], { duration, delay, easing }, 'opacity');
        };
        fade('::view-transition-old(root)', 1, 0, plan.themeChange ? THEME_MS : all.out, 0, all.fadeEase);
        fade('::view-transition-new(root)', 0, 1, plan.themeChange ? THEME_MS : all.in, plan.themeChange ? 0 : all.out, all.fadeEase);
        fade('::view-transition-old(main)', 1, 0, all.out, 0, all.fadeEase);
        fade('::view-transition-new(main)', 0, 1, all.in, all.out, all.navEase);
        pseudoMotion(doc, '::view-transition-new(main)', [{ translate: `0px ${String(all.shift)}px` }, { translate: '0px 0px' }], { duration: all.in, delay: all.out, easing: all.navEase }, 'transform');
        fade('::view-transition-old(site-foot)', 1, 0, all.out, 0, all.fadeEase);
        fade('::view-transition-new(site-foot)', 0, 1, all.in, all.out, all.fadeEase);
        if (!headSeen && header !== null) {
            const height = read(header).height;
            pseudoMotion(doc, '::view-transition-group(site-head)', [{ translate: `0px ${String(-height)}px` }, { translate: '0px 0px' }], { duration: FOOT_MS, easing: all.navEase }, 'transform');
        }
        if (plan.headChange) {
            fade('::view-transition-old(site-head)', 1, 0, HEAD_OUT_MS, 0, all.fadeEase);
            fade('::view-transition-new(site-head)', 0, 1, HEAD_IN_MS, HEAD_IN_DELAY_MS, all.fadeEase);
            fade('::view-transition-old(banner)', 1, 0, HEAD_OUT_MS, 0, all.fadeEase);
            fade('::view-transition-new(banner)', 0, 1, HEAD_IN_MS, HEAD_IN_DELAY_MS, all.fadeEase);
        }
        plan.ready();
        try {
            await transition.finished;
        } finally {
            clearNames(doc);
            this.releasePseudos();
        }
    }

    private releasePseudos(): void {
        const root = this.doc.documentElement;
        for (const name of [...MORPH_GROUPS, 'root', 'site-foot', 'nav-tabs']) {
            for (const kind of ['group', 'old', 'new']) {
                const pseudo = `::view-transition-${kind}(${name})`;
                stop(root, 'opacity', pseudo);
                stop(root, 'transform', pseudo);
            }
        }
    }
}
