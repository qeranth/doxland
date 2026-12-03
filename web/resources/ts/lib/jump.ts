import { layer } from '../motion/ink';
import { reducedMotion } from '../motion/run';

const HOLD_MS = 1200;
const ID = /^#[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const boundDocuments = new WeakSet<Document>();
const LAYERED = new Set(['div', 'section', 'article', 'details', 'li', 'p', 'pre', 'dl', 'figure', 'aside']);

export function highlight(node: HTMLElement): void {
    if (!LAYERED.has(node.localName)) {
        return;
    }
    layer(node, 'target', true, true);
    setTimeout(() => {
        layer(node, 'target', false);
    }, HOLD_MS);
}

export function jumpTo(node: HTMLElement, block: ScrollLogicalPosition = 'nearest'): void {
    if (typeof node.scrollIntoView === 'function') {
        node.scrollIntoView({ block, inline: 'nearest', behavior: reducedMotion() ? 'auto' : 'smooth' });
    }
    highlight(node);
}

export function bindJumps(doc: Document): void {
    if (boundDocuments.has(doc)) {
        return;
    }
    boundDocuments.add(doc);
    doc.addEventListener('click', (event) => {
        if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
            return;
        }
        const link = event.target instanceof Element ? event.target.closest('a[href^="#"]') : null;
        const hash = link?.getAttribute('href') ?? '';
        if (!(link instanceof HTMLAnchorElement) || !ID.test(hash) || hash === '#main' || link.hasAttribute('data-about-open')) {
            return;
        }
        const target = doc.getElementById(hash.slice(1));
        if (!(target instanceof HTMLElement) || target.closest('#main') === null) {
            return;
        }
        const root = doc.documentElement;
        if (!reducedMotion()) {
            root.style.setProperty('scroll-behavior', 'smooth');
            setTimeout(() => {
                root.style.removeProperty('scroll-behavior');
            }, 0);
        }
        setTimeout(() => {
            highlight(target);
        }, 0);
    });
}
