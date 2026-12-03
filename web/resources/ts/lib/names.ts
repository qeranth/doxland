const EFFECTS = '.nm-fx-shimmer, .nm-fx-sparkle, .nm-fx-glitch';
const observers = new WeakMap<Document, IntersectionObserver>();
const watched = new WeakSet<Element>();

function setPlaying(node: Element, playing: boolean): void {
    for (const animation of node.getAnimations({ subtree: true })) {
        if (typeof CSSAnimation === 'function' && animation instanceof CSSAnimation) {
            if (playing && animation.playState === 'paused') {
                animation.play();
            } else if (!playing && animation.playState === 'running') {
                animation.pause();
            }
        }
    }
}

function observer(doc: Document): IntersectionObserver | null {
    const known = observers.get(doc);
    if (known !== undefined) {
        return known;
    }
    if (typeof IntersectionObserver !== 'function') {
        return null;
    }
    const made = new IntersectionObserver(
        (entries) => {
            for (const entry of entries) {
                if (typeof entry.target.getAnimations === 'function') {
                    setPlaying(entry.target, entry.isIntersecting);
                }
            }
        },
        { rootMargin: '64px 0px' },
    );
    observers.set(doc, made);
    return made;
}

export function watchNames(root: ParentNode, doc: Document = document): void {
    const watcher = observer(doc);
    if (watcher === null) {
        return;
    }
    for (const node of Array.from(root.querySelectorAll(EFFECTS))) {
        const host = node.closest('.nm-wrap') ?? node;
        if (!watched.has(host)) {
            watched.add(host);
            watcher.observe(host);
        }
    }
}
