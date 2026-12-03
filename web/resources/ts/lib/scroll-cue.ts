import { queryAll } from './dom';

const ATTRIBUTE = 'data-overflow';
const SLACK = 1;
const watched = new WeakSet<HTMLElement>();

export function overflows(box: HTMLElement): boolean {
    return box.scrollWidth - box.clientWidth > SLACK;
}

export function markOverflow(box: HTMLElement): void {
    const over = overflows(box);
    if (over !== box.hasAttribute(ATTRIBUTE)) {
        box.toggleAttribute(ATTRIBUTE, over);
    }
}

export function bindScrollCues(root: ParentNode, observe: ((callback: ResizeObserverCallback) => ResizeObserver) | null = typeof ResizeObserver === 'function' ? (callback) => new ResizeObserver(callback) : null): void {
    const boxes = queryAll(root, '[data-scroll-box]', HTMLElement).filter((box) => !watched.has(box));
    if (boxes.length === 0) {
        return;
    }
    for (const box of boxes) {
        watched.add(box);
        markOverflow(box);
    }
    if (observe === null) {
        return;
    }
    const owners = new Map<Element, HTMLElement>();
    const observer = observe((entries) => {
        for (const entry of entries) {
            const box = owners.get(entry.target);
            if (box !== undefined) {
                markOverflow(box);
            }
        }
    });
    for (const box of boxes) {
        owners.set(box, box);
        observer.observe(box);
        const content = box.firstElementChild;
        if (content instanceof HTMLElement) {
            owners.set(content, box);
            observer.observe(content);
        }
    }
}
