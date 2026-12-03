import { afterEach, describe, expect, it, vi } from 'vitest';

import { gestures } from './gesture';

function pointer(type: string, id: number, x: number, y: number): PointerEvent {
    return new PointerEvent(type, { pointerId: id, pointerType: 'touch', clientX: x, clientY: y, bubbles: true, cancelable: true, button: 0 });
}

describe('the gesture tracker', () => {
    afterEach(() => {
        document.body.replaceChildren();
    });

    it('reports a short touch as a tap and the end of a pinch never as one', () => {
        const surface = document.createElement('div');
        surface.setPointerCapture = () => undefined;
        document.body.append(surface);
        const tap = vi.fn();
        const pinchStart = vi.fn();
        const pinchEnd = vi.fn();
        gestures(surface, { tap, pinchStart, pinchEnd });

        surface.dispatchEvent(pointer('pointerdown', 1, 100, 100));
        surface.dispatchEvent(pointer('pointerup', 1, 100, 100));
        expect(tap).toHaveBeenCalledTimes(1);

        surface.dispatchEvent(pointer('pointerdown', 2, 100, 100));
        surface.dispatchEvent(pointer('pointerdown', 3, 200, 100));
        surface.dispatchEvent(pointer('pointermove', 3, 260, 100));
        surface.dispatchEvent(pointer('pointerup', 2, 100, 100));
        surface.dispatchEvent(pointer('pointerup', 3, 260, 100));
        expect(pinchStart).toHaveBeenCalledTimes(1);
        expect(pinchEnd).toHaveBeenCalledTimes(1);
        expect(tap).toHaveBeenCalledTimes(1);

        surface.dispatchEvent(pointer('pointerdown', 4, 120, 120));
        surface.dispatchEvent(pointer('pointerup', 4, 120, 120));
        expect(tap).toHaveBeenCalledTimes(2);
    });
});
