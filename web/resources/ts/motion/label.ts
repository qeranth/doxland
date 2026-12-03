import { tokens } from './ease';
import { play, reducedMotion, stop } from './run';

const OUT_MS = 60;
const ROLL_EM = 0.6;
const rolls = new WeakMap<HTMLElement, number>();

export function labelSpans(set: Element): HTMLElement[] {
    return Array.from(set.children).filter((child): child is HTMLElement => child instanceof HTMLElement && child.localName === 'span');
}

function matches(span: HTMLElement, index: number, state: string | number): boolean {
    if (typeof state === 'number') {
        return index === state;
    }
    return Object.values(span.dataset).includes(state);
}

export function shownLabel(set: Element): HTMLElement | null {
    return labelSpans(set).find((span) => !span.hasAttribute('aria-hidden')) ?? null;
}

export function swapLabel(control: Element, state: string | number): boolean {
    const set = control.matches('.w-set') ? control : control.querySelector('.w-set');
    if (set === null) {
        return false;
    }
    const spans = labelSpans(set);
    const next = spans.find((span, index) => matches(span, index, state));
    const old = shownLabel(set);
    if (next === undefined || next === old) {
        return next !== undefined;
    }
    const all = tokens();
    for (const span of spans) {
        if (span === next) {
            span.removeAttribute('aria-hidden');
        } else {
            span.setAttribute('aria-hidden', 'true');
        }
    }
    if (old === null || reducedMotion()) {
        return true;
    }
    old.style.setProperty('visibility', 'visible');
    const out = play(old, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: OUT_MS, easing: all.fadeEase, fill: 'forwards' });
    play(next, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, delay: OUT_MS, easing: all.fadeEase, fill: 'backwards' });
    void out.finished.then(() => {
        if (old.hasAttribute('aria-hidden')) {
            old.style.removeProperty('visibility');
        }
        stop(old, 'opacity');
    });
    return true;
}

export function swapText(node: HTMLElement, text: string): void {
    if (node.textContent === text) {
        return;
    }
    const all = tokens();
    if (node.hidden || node.textContent === '' || reducedMotion() || typeof node.animate !== 'function') {
        node.textContent = text;
        return;
    }
    const out = play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: OUT_MS, easing: all.fadeEase, fill: 'forwards' });
    void out.finished.then((done) => {
        if (!done) {
            return;
        }
        node.textContent = text;
        play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, easing: all.fadeEase });
    });
}

export function roll(counter: HTMLElement, value: string, direction: 1 | -1 = 1): void {
    const before = counter.textContent;
    if (before === value) {
        return;
    }
    const all = tokens();
    if (reducedMotion() || before === '' || counter.hidden || typeof counter.animate !== 'function') {
        counter.textContent = value;
        return;
    }
    const generation = (rolls.get(counter) ?? 0) + 1;
    rolls.set(counter, generation);
    const doc = counter.ownerDocument;
    const old = doc.createElement('span');
    old.setAttribute('aria-hidden', 'true');
    old.textContent = before;
    old.style.setProperty('position', 'absolute');
    old.style.setProperty('inset-inline-start', '0');
    old.style.setProperty('inset-block-start', '0');
    const fresh = doc.createElement('span');
    fresh.textContent = value;
    fresh.style.setProperty('display', 'inline-block');
    counter.style.setProperty('position', 'relative');
    counter.style.setProperty('display', 'inline-block');
    counter.style.setProperty('overflow', 'clip');
    counter.style.setProperty('font-variant-numeric', 'tabular-nums');
    counter.replaceChildren(fresh, old);
    const shift = `${String(ROLL_EM * direction)}em`;
    play(old, 'transform', [{ translate: '0px 0em' }, { translate: `0px ${String(-ROLL_EM * direction)}em` }], { duration: 160, easing: all.navEase, fill: 'forwards' });
    play(old, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: 160, easing: all.fadeEase, fill: 'forwards' });
    const arrive = play(fresh, 'transform', [{ translate: `0px ${shift}` }, { translate: '0px 0em' }], { duration: 160, easing: all.navEase });
    play(fresh, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 160, easing: all.fadeEase });
    void arrive.finished.then(() => {
        if (rolls.get(counter) !== generation) {
            return;
        }
        stop(old, 'transform');
        stop(old, 'opacity');
        counter.textContent = value;
        for (const name of ['position', 'display', 'overflow', 'font-variant-numeric']) {
            counter.style.removeProperty(name);
        }
    });
}
