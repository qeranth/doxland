import { tokens } from '../motion/ease';
import { swapText as crossfadeText } from '../motion/label';
import { close, morphing, open } from '../motion/morph';
import { play, reducedMotion, stop } from '../motion/run';

const GROW_MS = 200;

export function reveal(node: HTMLElement): void {
    if (!node.hidden && morphing(node) !== 'closing') {
        return;
    }
    const all = tokens();
    if (reducedMotion()) {
        node.hidden = false;
        play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: all.reduced, easing: all.fadeEase });
        return;
    }
    play(node, 'opacity', [{ opacity: 0 }, { opacity: 1 }], { duration: GROW_MS, easing: all.navEase });
    void open(node, {
        duration: GROW_MS,
        easing: all.navEase,
        change: () => {
            node.hidden = false;
        },
    });
}

export function conceal(node: HTMLElement, after: () => void = () => undefined): void {
    if (node.hidden) {
        after();
        return;
    }
    const all = tokens();
    if (reducedMotion()) {
        void play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: all.reduced, easing: all.fadeEase, fill: 'forwards' }).finished.then((done) => {
            if (done) {
                node.hidden = true;
                stop(node, 'opacity');
                after();
            }
        });
        return;
    }
    play(node, 'opacity', [{ opacity: 1 }, { opacity: 0 }], { duration: GROW_MS, easing: all.fadeEase, fill: 'forwards' });
    void close(node, {
        duration: GROW_MS,
        easing: all.fadeEase,
        change: () => {
            node.hidden = true;
            stop(node, 'opacity');
        },
    }).then((done) => {
        if (done) {
            after();
        }
    });
}

export function swapText(node: HTMLElement, text: string): void {
    crossfadeText(node, text);
}
