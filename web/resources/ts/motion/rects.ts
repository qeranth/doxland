export interface Box {
    readonly left: number;
    readonly top: number;
    readonly width: number;
    readonly height: number;
}

const boxes = new WeakMap<Element, Box>();
const tracked = new Set<Element>();
const listeners = new WeakMap<Element, Set<(box: Box) => void>>();
let observer: ResizeObserver | null = null;

function scroll(): { readonly x: number; readonly y: number } {
    return typeof window === 'object' ? { x: window.scrollX, y: window.scrollY } : { x: 0, y: 0 };
}

export function read(node: Element): Box {
    const rect = node.getBoundingClientRect();
    const offset = scroll();
    return { left: rect.left + offset.x, top: rect.top + offset.y, width: rect.width, height: rect.height };
}

function store(node: Element, box: Box): void {
    const old = boxes.get(node);
    boxes.set(node, box);
    if (old !== undefined && old.left === box.left && old.top === box.top && old.width === box.width && old.height === box.height) {
        return;
    }
    for (const listener of listeners.get(node) ?? []) {
        try {
            listener(box);
        } catch {
            continue;
        }
    }
}

function observe(): ResizeObserver | null {
    if (observer === null && typeof ResizeObserver === 'function') {
        observer = new ResizeObserver(() => {
            refresh();
        });
    }
    return observer;
}

export function track(node: Element, listener?: (box: Box) => void): void {
    if (listener !== undefined) {
        const set = listeners.get(node) ?? new Set();
        set.add(listener);
        listeners.set(node, set);
    }
    if (tracked.has(node)) {
        return;
    }
    tracked.add(node);
    observe()?.observe(node);
}

export function untrack(node: Element): void {
    tracked.delete(node);
    boxes.delete(node);
    listeners.delete(node);
    observer?.unobserve(node);
}

export function rect(node: Element): Box | null {
    return boxes.get(node) ?? null;
}

export function refresh(): void {
    for (const node of Array.from(tracked)) {
        if (!node.isConnected) {
            untrack(node);
            continue;
        }
        store(node, read(node));
    }
}

export function relative(inner: Box, outer: Box): Box {
    return { left: inner.left - outer.left, top: inner.top - outer.top, width: inner.width, height: inner.height };
}
