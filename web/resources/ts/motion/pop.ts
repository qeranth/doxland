import { tokens } from './ease';
import { read, rect, type Box } from './rects';
import { combine, current, play, type Motion } from './run';

export function originOf(box: Box, trigger: Box | null): string {
    if (trigger === null) {
        return '50% 50%';
    }
    const cx = trigger.left + trigger.width / 2;
    const cy = trigger.top + trigger.height / 2;
    const x = Math.min(box.width, Math.max(0, cx - box.left));
    const y = cy <= box.top ? 0 : cy >= box.top + box.height ? box.height : cy - box.top;
    return `${String(Math.round(x))}px ${String(Math.round(y))}px`;
}

function place(node: HTMLElement, origin: Element | null): void {
    const box = rect(node) ?? read(node);
    const trigger = origin === null ? null : (rect(origin) ?? read(origin));
    node.style.setProperty('transform-origin', originOf(box, trigger));
}

export function popIn(node: HTMLElement, origin: Element | null = null): Motion {
    const all = tokens();
    place(node, origin);
    const opacity = current(node, 'opacity')?.opacity ?? '0';
    const scale = current(node, 'transform')?.scale ?? '0.96';
    return combine([
        play(node, 'opacity', [{ opacity }, { opacity: 1 }], { duration: all.popIn, easing: all.navEase }),
        play(node, 'transform', [{ scale }, { scale: '1' }], { duration: all.popIn, easing: all.navEase }),
    ]);
}

export function popOut(node: HTMLElement, origin: Element | null = null): Motion {
    const all = tokens();
    place(node, origin);
    const opacity = current(node, 'opacity')?.opacity ?? '1';
    const scale = current(node, 'transform')?.scale ?? '1';
    return combine([
        play(node, 'opacity', [{ opacity }, { opacity: 0 }], { duration: all.popOut, easing: all.fadeEase, fill: 'forwards' }),
        play(node, 'transform', [{ scale }, { scale: '0.98' }], { duration: all.popOut, easing: all.fadeEase, fill: 'forwards' }),
    ]);
}
