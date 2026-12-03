import { el } from './dom';
import { TIP_TEXT } from './when';

export const TIP_TARGETS = 'time[data-when][tabindex], button[data-reaction][title], button[data-reaction][data-tip-text], span.badge[title], span.rank[title], [data-tip][title], [data-tip-text]';
const TIP_ID = 'doxland-tip';
const SHOW_DELAY_MS = 300;
const HIDE_DELAY_MS = 100;
const GAP = 4;
const MAX_TIP_CHARS = 300;

interface Tip {
    readonly node: HTMLElement;
    trigger: HTMLElement | null;
    showTimer: ReturnType<typeof setTimeout> | null;
    hideTimer: ReturnType<typeof setTimeout> | null;
}

const bound = new WeakSet<Document>();
let tip: Tip | null = null;

function adopt(target: HTMLElement): string {
    const title = target.getAttribute('title');
    if (title !== null) {
        target.dataset[TIP_TEXT] = title;
        target.removeAttribute('title');
    }
    return (target.dataset[TIP_TEXT] ?? '').slice(0, MAX_TIP_CHARS);
}

function triggerOf(node: EventTarget | null): HTMLElement | null {
    if (!(node instanceof Element)) {
        return null;
    }
    const found = node.closest(TIP_TARGETS);
    return found instanceof HTMLElement ? found : null;
}

function state(doc: Document): Tip {
    if (tip === null || !doc.body.contains(tip.node)) {
        const node = el('span', { className: 'tooltip', attrs: { id: TIP_ID, role: 'tooltip' } });
        node.hidden = true;
        doc.body.append(node);
        tip = { node, trigger: null, showTimer: null, hideTimer: null };
        node.addEventListener('pointerenter', () => {
            cancelHide();
        });
        node.addEventListener('pointerleave', () => {
            scheduleHide();
        });
    }
    return tip;
}

function describedBy(target: HTMLElement, on: boolean): void {
    const ids = (target.getAttribute('aria-describedby') ?? '').split(/\s+/).filter((id) => id !== '' && id !== TIP_ID);
    if (on) {
        ids.push(TIP_ID);
    }
    if (ids.length === 0) {
        target.removeAttribute('aria-describedby');
    } else {
        target.setAttribute('aria-describedby', ids.join(' '));
    }
}

function position(node: HTMLElement, target: HTMLElement): void {
    const anchor = target.getBoundingClientRect();
    const box = node.getBoundingClientRect();
    const width = document.documentElement.clientWidth || innerWidth;
    const above = anchor.top - box.height - GAP;
    const below = above < 0;
    node.classList.toggle('tooltip-below', below);
    const top = (below ? anchor.bottom + GAP : above) + scrollY;
    const centred = anchor.left + anchor.width / 2 - box.width / 2;
    const left = Math.max(GAP, Math.min(centred, width - box.width - GAP)) + scrollX;
    node.style.top = `${String(Math.round(top))}px`;
    node.style.left = `${String(Math.round(left))}px`;
}

function cancelHide(): void {
    if (tip !== null && tip.hideTimer !== null) {
        clearTimeout(tip.hideTimer);
        tip.hideTimer = null;
    }
}

function cancelShow(): void {
    if (tip !== null && tip.showTimer !== null) {
        clearTimeout(tip.showTimer);
        tip.showTimer = null;
    }
}

export function hideTooltip(): boolean {
    if (tip === null) {
        return false;
    }
    cancelShow();
    cancelHide();
    const wasShown = !tip.node.hidden;
    if (tip.trigger !== null) {
        describedBy(tip.trigger, false);
    }
    tip.trigger = null;
    tip.node.hidden = true;
    tip.node.textContent = '';
    return wasShown;
}

function scheduleHide(): void {
    if (tip === null) {
        return;
    }
    cancelShow();
    cancelHide();
    tip.hideTimer = setTimeout(() => {
        hideTooltip();
    }, HIDE_DELAY_MS);
}

export function showTooltip(target: HTMLElement): void {
    const text = adopt(target);
    if (text === '') {
        return;
    }
    const current = state(target.ownerDocument);
    cancelShow();
    cancelHide();
    if (current.trigger !== null && current.trigger !== target) {
        describedBy(current.trigger, false);
    }
    current.trigger = target;
    current.node.textContent = text;
    current.node.hidden = false;
    describedBy(target, true);
    position(current.node, target);
}

function scheduleShow(target: HTMLElement): void {
    const current = state(target.ownerDocument);
    cancelHide();
    if (current.trigger === target && !current.node.hidden) {
        return;
    }
    cancelShow();
    current.showTimer = setTimeout(() => {
        current.showTimer = null;
        showTooltip(target);
    }, SHOW_DELAY_MS);
}

export function bindTooltips(doc: Document): void {
    for (const node of doc.querySelectorAll(TIP_TARGETS)) {
        if (node instanceof HTMLElement) {
            adopt(node);
        }
    }
    if (bound.has(doc)) {
        return;
    }
    bound.add(doc);
    doc.addEventListener('pointerover', (event) => {
        const target = triggerOf(event.target);
        if (target !== null && event.pointerType !== 'touch') {
            adopt(target);
            scheduleShow(target);
        }
    });
    doc.addEventListener('pointerout', (event) => {
        const target = triggerOf(event.target);
        const next = event.relatedTarget;
        if (target !== null && !(next instanceof Node && (target.contains(next) || tip?.node.contains(next) === true))) {
            scheduleHide();
        }
    });
    doc.addEventListener('focusin', (event) => {
        const target = triggerOf(event.target);
        if (target !== null) {
            showTooltip(target);
        }
    });
    doc.addEventListener('focusout', (event) => {
        if (triggerOf(event.target) !== null) {
            hideTooltip();
        }
    });
    doc.addEventListener('keydown', (event) => {
        if (event.key === 'Escape' && tip !== null && !tip.node.hidden) {
            hideTooltip();
        }
    });
}
