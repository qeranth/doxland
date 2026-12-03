import { tokens } from './ease';
import { read, rect, type Box } from './rects';
import { finishedAll, play, running, stop, type Motion } from './run';

export interface FlipOptions {
    readonly duration?: number;
    readonly easing?: string;
    readonly scale?: boolean;
    readonly enter?: (node: HTMLElement) => Motion | null;
}

export function delta(from: Box, to: Box): { readonly dx: number; readonly dy: number; readonly sx: number; readonly sy: number } {
    return {
        dx: from.left - to.left,
        dy: from.top - to.top,
        sx: to.width > 0 ? from.width / to.width : 1,
        sy: to.height > 0 ? from.height / to.height : 1,
    };
}

export function firstBoxes(targets: readonly Element[]): Map<Element, Box> {
    const out = new Map<Element, Box>();
    for (const node of targets) {
        if (node.isConnected) {
            out.set(node, running(node, 'transform') ? read(node) : (rect(node) ?? read(node)));
        }
    }
    for (const node of out.keys()) {
        stop(node, 'transform');
    }
    return out;
}

export function flip(targets: readonly HTMLElement[], change: () => void, options: FlipOptions = {}): Promise<boolean> {
    const all = tokens();
    const first = firstBoxes(targets);
    change();
    const motions: Motion[] = [];
    const lasts = new Map<HTMLElement, Box>();
    for (const node of targets) {
        if (node.isConnected) {
            lasts.set(node, read(node));
        }
    }
    for (const [node, last] of lasts) {
        const was = first.get(node);
        if (was === undefined) {
            const entered = options.enter?.(node) ?? null;
            if (entered !== null) {
                motions.push(entered);
            }
            continue;
        }
        const move = delta(was, last);
        const duration = options.duration ?? all.morph;
        const easing = options.easing ?? all.navEase;
        const moved = Math.abs(move.dx) > 0.5 || Math.abs(move.dy) > 0.5;
        const scaled = options.scale === true && (Math.abs(move.sx - 1) > 0.01 || Math.abs(move.sy - 1) > 0.01);
        if (scaled) {
            node.style.setProperty('transform-origin', '0 0');
            motions.push(play(node, 'transform', [{ translate: `${String(move.dx)}px ${String(move.dy)}px`, scale: `${String(move.sx)} ${String(move.sy)}` }, { translate: '0px 0px', scale: '1 1' }], { duration, easing }));
        } else if (moved) {
            motions.push(play(node, 'transform', [{ translate: `${String(move.dx)}px ${String(move.dy)}px` }, { translate: '0px 0px' }], { duration, easing }));
        }
    }
    return finishedAll(motions);
}
