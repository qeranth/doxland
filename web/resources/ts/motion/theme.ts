import { forgetTokens, tokens } from './ease';
import { play, reducedMotion, stop } from './run';

export const THEME_MS = 200;
const PSEUDOS = ['::view-transition-old(root)', '::view-transition-new(root)'] as const;

interface ThemeTransition {
    readonly ready: Promise<void>;
    readonly finished: Promise<void>;
}

function cancelRootUa(doc: Document): void {
    if (typeof doc.getAnimations !== 'function') {
        return;
    }
    for (const animation of doc.getAnimations()) {
        const effect = animation.effect;
        if (effect instanceof KeyframeEffect && effect.pseudoElement !== null && [...PSEUDOS, '::view-transition-group(root)'].includes(effect.pseudoElement) && typeof CSSAnimation === 'function' && animation instanceof CSSAnimation) {
            animation.cancel();
        }
    }
}

export function crossfadeRoot(doc: Document, change: () => void): Promise<void> {
    const start: unknown = Reflect.get(doc, 'startViewTransition');
    const root = doc.documentElement;
    if (typeof start !== 'function') {
        change();
        return Promise.resolve();
    }
    const all = tokens(doc);
    const duration = reducedMotion() ? all.reduced : THEME_MS;
    root.setAttribute('data-theme-switching', '');
    let transition: ThemeTransition;
    try {
        transition = Reflect.apply(start, doc, [change]) as ThemeTransition;
    } catch {
        root.removeAttribute('data-theme-switching');
        change();
        return Promise.resolve();
    }
    const tidy = (): void => {
        root.removeAttribute('data-theme-switching');
        forgetTokens();
        for (const pseudo of PSEUDOS) {
            stop(root, 'opacity', pseudo);
        }
    };
    transition.ready.then(
        () => {
            cancelRootUa(doc);
            play(root, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration, easing: all.fadeEase, fill: 'both', pseudoElement: PSEUDOS[0], reduced: false });
            play(root, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration, easing: all.fadeEase, fill: 'both', pseudoElement: PSEUDOS[1], reduced: false });
        },
        () => undefined,
    );
    return transition.finished.then(tidy, tidy);
}
