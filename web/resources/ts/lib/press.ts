import { tokens } from '../motion/ease';
import { current, play, reducedMotion, stop } from '../motion/run';

const TARGETS = 'a[href], button:not([disabled]), summary, label.card, .ph-view, [role="button"]';
const SKIP = 'dialog.viewer, input, textarea, select, [data-no-press]';
const DIM = 0.6;
const SINK = 0.97;
const boundDocuments = new WeakSet<Document>();

interface Pressed {
    readonly node: HTMLElement;
    readonly box: boolean;
    readonly pointer: number;
    shown: boolean;
}

export function pressTarget(target: EventTarget | null): HTMLElement | null {
    if (!(target instanceof Element) || target.closest(SKIP) !== null) {
        return null;
    }
    const node = target.closest(TARGETS);
    if (node instanceof HTMLElement) {
        return node;
    }
    const label = target.closest('label');
    return label instanceof HTMLLabelElement && label.querySelector(':scope > input[type="radio"]') !== null ? label : null;
}

export function boxLike(style: Pick<CSSStyleDeclaration, 'display' | 'borderTopWidth' | 'backgroundColor'>): boolean {
    if (style.display === 'inline' || style.display === 'contents') {
        return false;
    }
    const border = Number.parseFloat(style.borderTopWidth) > 0;
    const filled = style.backgroundColor !== '' && style.backgroundColor !== 'transparent' && !/^rgba\([^)]*,\s*0\)$/.test(style.backgroundColor);
    return border || filled;
}

function press(pressed: Pressed): void {
    const all = tokens();
    const node = pressed.node;
    if (pressed.box && !reducedMotion()) {
        const from = current(node, 'transform')?.scale ?? '1';
        play(node, 'transform', [{ scale: from }, { scale: String(SINK) }], { duration: all.press, easing: all.fadeEase, fill: 'forwards' });
        return;
    }
    const from = current(node, 'opacity')?.opacity ?? '1';
    play(node, 'opacity', [{ opacity: from }, { opacity: DIM }], { duration: all.press, easing: all.fadeEase, fill: 'forwards', reduced: false });
}

function release(pressed: Pressed, now: boolean): void {
    const all = tokens();
    const node = pressed.node;
    const group = pressed.box && !reducedMotion() ? 'transform' : 'opacity';
    if (!pressed.shown) {
        pressed.shown = true;
        return;
    }
    if (now) {
        stop(node, group);
        return;
    }
    const values = current(node, group);
    const moved = group === 'transform' ? Number.parseFloat(values?.scale ?? '1') : Number.parseFloat(values?.opacity ?? '1');
    if (!Number.isFinite(moved) || Math.abs(1 - moved) < 0.02) {
        stop(node, group);
        return;
    }
    const motion =
        group === 'transform'
            ? play(node, 'transform', [{ scale: values?.scale ?? String(SINK) }, { scale: '1' }], { duration: all.reduced, easing: all.navEase })
            : play(node, 'opacity', [{ opacity: values?.opacity ?? String(DIM) }, { opacity: 1 }], { duration: all.reduced, easing: all.navEase, reduced: false });
    void motion.finished.then((done) => {
        if (done) {
            stop(node, group);
        }
    });
}

export function bindPress(doc: Document): void {
    if (boundDocuments.has(doc) || typeof matchMedia !== 'function') {
        return;
    }
    boundDocuments.add(doc);
    let pressed: Pressed | null = null;
    const end = (event: PointerEvent, now: boolean): void => {
        if (pressed !== null && event.pointerId === pressed.pointer) {
            release(pressed, now);
            pressed = null;
        }
    };
    doc.addEventListener(
        'pointerdown',
        (event) => {
            if (event.pointerType === 'mouse' || !event.isPrimary || !matchMedia('(pointer: coarse)').matches) {
                return;
            }
            const node = pressTarget(event.target);
            if (node === null) {
                return;
            }
            if (pressed !== null) {
                release(pressed, true);
            }
            const made: Pressed = { node, box: boxLike(getComputedStyle(node)), pointer: event.pointerId, shown: false };
            pressed = made;
            requestAnimationFrame(() => {
                if (!made.shown) {
                    made.shown = true;
                    press(made);
                }
            });
        },
        { passive: true, capture: true },
    );
    doc.addEventListener(
        'pointerup',
        (event) => {
            end(event, false);
        },
        { passive: true, capture: true },
    );
    doc.addEventListener(
        'pointercancel',
        (event) => {
            end(event, true);
        },
        { passive: true, capture: true },
    );
}
