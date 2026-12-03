import { tokens } from './ease';
import { play, reducedMotion, stop, type Motion } from './run';

export type LayerState = 'danger' | 'success' | 'accent' | 'title' | 'target';

export interface Look {
    readonly background: string;
    readonly border: string;
    readonly borderWidth: string;
    readonly radius: string;
}

const COLOURS: Readonly<Record<LayerState, string>> = {
    danger: 'var(--doxland-danger)',
    success: 'var(--doxland-success)',
    accent: 'var(--doxland-accent)',
    title: 'var(--doxland-title)',
    target: 'var(--doxland-target, var(--doxland-hover))',
};
const hosts = new WeakMap<HTMLElement, { count: number; saved: string; isolation: string }>();

function hold(host: HTMLElement): void {
    const known = hosts.get(host);
    if (known !== undefined) {
        known.count += 1;
        return;
    }
    const saved = host.style.getPropertyValue('position');
    const isolation = host.style.getPropertyValue('isolation');
    hosts.set(host, { count: 1, saved, isolation });
    if (saved === '' && typeof getComputedStyle === 'function' && getComputedStyle(host).position === 'static') {
        host.style.setProperty('position', 'relative');
    }
    host.style.setProperty('isolation', 'isolate');
}

function letGo(host: HTMLElement): void {
    const known = hosts.get(host);
    if (known === undefined) {
        return;
    }
    known.count -= 1;
    if (known.count > 0) {
        return;
    }
    hosts.delete(host);
    for (const [name, value] of [
        ['position', known.saved],
        ['isolation', known.isolation],
    ] as const) {
        if (value === '') {
            host.style.removeProperty(name);
        } else {
            host.style.setProperty(name, value);
        }
    }
}

export function visibleText(node: Node): string {
    let out = '';
    for (const child of Array.from(node.childNodes)) {
        if (child.nodeType === Node.TEXT_NODE) {
            out += child.textContent ?? '';
        } else if (child instanceof Element && !child.hasAttribute('aria-hidden') && !child.classList.contains('ink-flash') && !(child instanceof HTMLElement && child.hidden)) {
            out += visibleText(child);
        }
    }
    return out;
}

function overlay(host: HTMLElement, className: string): HTMLSpanElement {
    const node = host.ownerDocument.createElement('span');
    node.className = className;
    node.setAttribute('aria-hidden', 'true');
    const style = node.style;
    style.setProperty('position', 'absolute');
    style.setProperty('inset', '0');
    style.setProperty('box-sizing', 'border-box');
    style.setProperty('pointer-events', 'none');
    style.setProperty('border-radius', 'var(--doxland-radius)');
    return node;
}

export function flash(control: HTMLElement, delay = 0): Motion {
    const all = tokens();
    if (reducedMotion() || typeof control.animate !== 'function') {
        return { animation: null, finished: Promise.resolve(true), cancel: () => undefined };
    }
    for (const old of Array.from(control.querySelectorAll(':scope > .ink-flash'))) {
        old.remove();
        letGo(control);
    }
    const node = overlay(control, 'ink-flash');
    node.textContent = visibleText(control).trim();
    const style = node.style;
    for (const name of ['display', 'justify-content', 'align-items', 'text-align', 'padding', 'white-space', 'font', 'line-height', 'letter-spacing']) {
        style.setProperty(name, 'inherit');
    }
    style.setProperty('background', 'var(--doxland-title)');
    style.setProperty('color', 'var(--doxland-bg)');
    style.setProperty('text-decoration', 'none');
    style.setProperty('text-shadow', 'none');
    style.setProperty('overflow', 'hidden');
    style.setProperty('opacity', '0');
    hold(control);
    control.append(node);
    const motion = play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.flash, delay, easing: all.fadeEase });
    void motion.finished.then(() => {
        node.remove();
        letGo(control);
    });
    return motion;
}

export function layer(host: HTMLElement, state: LayerState, on: boolean, fill = false): Motion {
    const all = tokens();
    const existing = Array.from(host.querySelectorAll(`:scope > .state-layer[data-layer="${state}"]`)).find((node): node is HTMLSpanElement => node instanceof HTMLSpanElement) ?? null;
    if (!on && existing === null) {
        return { animation: null, finished: Promise.resolve(true), cancel: () => undefined };
    }
    let node = existing;
    if (node === null) {
        node = overlay(host, 'state-layer');
        node.dataset['layer'] = state;
        node.style.setProperty('inset', '-1px');
        node.style.setProperty('z-index', '-1');
        node.style.setProperty('border', `1px solid ${COLOURS[state]}`);
        if (fill) {
            node.style.setProperty('background', `color-mix(in srgb, ${COLOURS[state]} 12%, transparent)`);
        }
        node.style.setProperty('opacity', '0');
        hold(host);
        host.append(node);
    }
    const target = node;
    const duration = 160;
    if (on) {
        target.style.setProperty('opacity', '1');
        return play(target, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration, easing: all.fadeEase });
    }
    target.style.setProperty('opacity', '0');
    const motion = play(target, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration, easing: all.fadeEase });
    void motion.finished.then((done) => {
        if (done && target.style.getPropertyValue('opacity') === '0') {
            stop(target, 'opacity');
            target.remove();
            letGo(host);
        }
    });
    return motion;
}

export function look(node: HTMLElement): Look | null {
    if (typeof getComputedStyle !== 'function') {
        return null;
    }
    const style = getComputedStyle(node);
    return { background: style.backgroundColor, border: style.borderTopColor, borderWidth: style.borderTopWidth, radius: style.borderTopLeftRadius };
}

export function fadeFrom(host: HTMLElement, from: Look | null, duration?: number): Motion {
    const all = tokens();
    if (from === null || reducedMotion() || typeof host.animate !== 'function') {
        return { animation: null, finished: Promise.resolve(true), cancel: () => undefined };
    }
    const node = overlay(host, 'state-layer');
    const style = node.style;
    style.setProperty('inset', `calc(-1 * ${from.borderWidth})`);
    style.setProperty('background', from.background);
    style.setProperty('border', `${from.borderWidth} solid ${from.border}`);
    style.setProperty('border-radius', from.radius);
    style.setProperty('z-index', '-1');
    style.setProperty('opacity', '0');
    hold(host);
    host.prepend(node);
    const motion = play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: duration ?? 160, easing: all.fadeEase });
    void motion.finished.then(() => {
        node.remove();
        letGo(host);
    });
    return motion;
}
