import { tokens } from '../motion/ease';
import { layer } from '../motion/ink';
import { play, reducedMotion } from '../motion/run';
import { MAX_STAGGERED } from '../motion/stagger';

const ENTER_MS = 200;
const SHIFT_PX = 12;
const SENDING_OPACITY = 0.6;

export type BubbleStates = ReadonlyMap<string, string>;

function stateOf(item: HTMLElement): string {
    return item.querySelector(':scope > .dm-state')?.getAttribute('data-state') ?? (item.hasAttribute('data-mine') ? 'sent' : 'received');
}

export function bubbleStates(list: HTMLElement): Map<string, string> {
    const out = new Map<string, string>();
    for (const item of Array.from(list.querySelectorAll(':scope > li.dm-msg[data-id]'))) {
        if (item instanceof HTMLElement) {
            out.set(item.dataset['id'] ?? '', stateOf(item));
        }
    }
    return out;
}

export function entryShift(mine: boolean, rtl: boolean): number {
    const fromEnd = mine !== rtl;
    return fromEnd ? SHIFT_PX : -SHIFT_PX;
}

export function animateThread(list: HTMLElement, before: BubbleStates | null, follow: boolean): void {
    const all = tokens();
    const rtl = list.ownerDocument.documentElement.dir === 'rtl';
    let entering = 0;
    for (const node of Array.from(list.querySelectorAll(':scope > li.dm-msg[data-id]'))) {
        if (!(node instanceof HTMLElement)) {
            continue;
        }
        const id = node.dataset['id'] ?? '';
        const state = stateOf(node);
        const was = before?.get(id);
        if (state === 'sending') {
            node.style.setProperty('opacity', String(SENDING_OPACITY));
        }
        if (before !== null && was === undefined) {
            const delay = Math.min(entering, MAX_STAGGERED - 1) * all.stagger;
            entering += 1;
            const target = state === 'sending' ? SENDING_OPACITY : 1;
            play(node, 'opacity', [{ opacity: 0 }, { opacity: target }], { duration: ENTER_MS, delay, easing: all.navEase, fill: 'backwards' });
            if (!reducedMotion()) {
                play(node, 'transform', [{ translate: `${String(entryShift(node.hasAttribute('data-mine'), rtl))}px 0px` }, { translate: '0px 0px' }], { duration: ENTER_MS, delay, easing: all.navEase, fill: 'backwards' });
            }
            continue;
        }
        const line = node.querySelector(':scope > .dm-state');
        if (was === 'sending' && state !== 'sending') {
            play(node, 'opacity', [{ opacity: SENDING_OPACITY }, { opacity: 1 }], { duration: ENTER_MS, easing: all.navEase });
            if (line instanceof HTMLElement) {
                play(line, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: 120, delay: 60, easing: all.fadeEase, fill: 'backwards' });
            }
        }
        if (state === 'failed' && was !== 'failed' && was !== undefined) {
            layer(node, 'danger', true);
            if (line instanceof HTMLElement) {
                play(line, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.morph, easing: all.fadeEase });
            }
        }
    }
    if (follow) {
        list.lastElementChild?.scrollIntoView({ block: 'end', behavior: before === null || reducedMotion() ? 'auto' : 'smooth' });
    }
}
