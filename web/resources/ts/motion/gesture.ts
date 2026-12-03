import { mutate } from './frame';

export const AXIS_LOCK_PX = 8;
export const VELOCITY_MS = 80;
export const TAP_MS = 300;

export interface Sample {
    readonly t: number;
    readonly x: number;
    readonly y: number;
}

export interface DragState {
    readonly startX: number;
    readonly startY: number;
    readonly x: number;
    readonly y: number;
    readonly dx: number;
    readonly dy: number;
    readonly axis: 'x' | 'y' | null;
    readonly vx: number;
    readonly vy: number;
    readonly pointerType: string;
}

export interface PinchState {
    readonly scale: number;
    readonly cx: number;
    readonly cy: number;
    readonly startCx: number;
    readonly startCy: number;
}

export interface GestureHandlers {
    readonly accept?: (event: PointerEvent) => boolean;
    readonly dragStart?: (state: DragState) => void;
    readonly dragMove?: (state: DragState) => void;
    readonly dragEnd?: (state: DragState, cancelled: boolean) => void;
    readonly pinchStart?: (state: PinchState) => void;
    readonly pinchMove?: (state: PinchState) => void;
    readonly pinchEnd?: (state: PinchState) => void;
    readonly tap?: (x: number, y: number, event: PointerEvent) => void;
}

interface Pointer {
    readonly id: number;
    readonly type: string;
    readonly downAt: number;
    startX: number;
    startY: number;
    x: number;
    y: number;
    samples: Sample[];
    pinched: boolean;
}

export function velocity(samples: readonly Sample[], now: number, window = VELOCITY_MS): { readonly vx: number; readonly vy: number } {
    const recent = samples.filter((sample) => now - sample.t <= window);
    const first = recent[0];
    const last = recent[recent.length - 1];
    if (first === undefined || last === undefined || last.t - first.t <= 0) {
        return { vx: 0, vy: 0 };
    }
    const dt = last.t - first.t;
    return { vx: (last.x - first.x) / dt, vy: (last.y - first.y) / dt };
}

export function lockAxis(dx: number, dy: number, current: 'x' | 'y' | null, threshold = AXIS_LOCK_PX): 'x' | 'y' | null {
    if (current !== null) {
        return current;
    }
    if (Math.abs(dx) < threshold && Math.abs(dy) < threshold) {
        return null;
    }
    return Math.abs(dx) >= Math.abs(dy) ? 'x' : 'y';
}

export function pinchOf(a: { x: number; y: number }, b: { x: number; y: number }, startDistance: number, startCx: number, startCy: number): PinchState {
    const distance = Math.hypot(a.x - b.x, a.y - b.y);
    return { scale: startDistance > 0 ? distance / startDistance : 1, cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2, startCx, startCy };
}

export function gestures(surface: HTMLElement, handlers: GestureHandlers, signal?: AbortSignal): void {
    const pointers = new Map<number, Pointer>();
    let axis: 'x' | 'y' | null = null;
    let dragging = false;
    let pinching: { startDistance: number; startCx: number; startCy: number; last: PinchState } | null = null;
    let scheduled = false;
    const now = (): number => (typeof performance === 'object' ? performance.now() : Date.now());
    surface.style.setProperty('touch-action', 'none');
    const dragState = (pointer: Pointer): DragState => {
        const speed = velocity(pointer.samples, now());
        return { startX: pointer.startX, startY: pointer.startY, x: pointer.x, y: pointer.y, dx: pointer.x - pointer.startX, dy: pointer.y - pointer.startY, axis, vx: speed.vx, vy: speed.vy, pointerType: pointer.type };
    };
    const first = (): Pointer | null => pointers.values().next().value ?? null;
    const frame = (): void => {
        if (scheduled) {
            return;
        }
        scheduled = true;
        void mutate(() => {
            scheduled = false;
            if (pinching !== null) {
                const [a, b] = Array.from(pointers.values());
                if (a !== undefined && b !== undefined) {
                    pinching.last = pinchOf(a, b, pinching.startDistance, pinching.startCx, pinching.startCy);
                    handlers.pinchMove?.(pinching.last);
                }
                return;
            }
            const pointer = first();
            if (pointer !== null && dragging) {
                handlers.dragMove?.(dragState(pointer));
            }
        });
    };
    const startPinch = (): void => {
        const [a, b] = Array.from(pointers.values());
        if (a === undefined || b === undefined) {
            return;
        }
        if (dragging) {
            const pointer = first();
            if (pointer !== null) {
                handlers.dragEnd?.(dragState(pointer), true);
            }
            dragging = false;
        }
        a.pinched = true;
        b.pinched = true;
        const startCx = (a.x + b.x) / 2;
        const startCy = (a.y + b.y) / 2;
        const startDistance = Math.hypot(a.x - b.x, a.y - b.y);
        pinching = { startDistance, startCx, startCy, last: { scale: 1, cx: startCx, cy: startCy, startCx, startCy } };
        handlers.pinchStart?.(pinching.last);
    };
    const options = signal === undefined ? {} : { signal };
    surface.addEventListener(
        'pointerdown',
        (event) => {
            if (pointers.size >= 2 || (event.pointerType === 'mouse' && event.button !== 0) || handlers.accept?.(event) === false) {
                return;
            }
            try {
                surface.setPointerCapture(event.pointerId);
            } catch {
                return;
            }
            const t = now();
            pointers.set(event.pointerId, { id: event.pointerId, type: event.pointerType, downAt: t, startX: event.clientX, startY: event.clientY, x: event.clientX, y: event.clientY, samples: [{ t, x: event.clientX, y: event.clientY }], pinched: false });
            if (pointers.size === 2) {
                startPinch();
            } else {
                axis = null;
                dragging = false;
            }
        },
        options,
    );
    surface.addEventListener(
        'pointermove',
        (event) => {
            const pointer = pointers.get(event.pointerId);
            if (pointer === undefined) {
                return;
            }
            const t = now();
            pointer.x = event.clientX;
            pointer.y = event.clientY;
            pointer.samples.push({ t, x: event.clientX, y: event.clientY });
            if (pointer.samples.length > 12) {
                pointer.samples = pointer.samples.slice(-12);
            }
            if (pinching === null && !dragging) {
                axis = lockAxis(pointer.x - pointer.startX, pointer.y - pointer.startY, axis);
                if (axis !== null) {
                    dragging = true;
                    handlers.dragStart?.(dragState(pointer));
                }
            }
            if (dragging || pinching !== null) {
                frame();
            }
        },
        { passive: true, ...options },
    );
    const finish = (event: PointerEvent): void => {
        const pointer = pointers.get(event.pointerId);
        if (pointer === undefined) {
            return;
        }
        const cancelled = event.type === 'pointercancel';
        if (pinching !== null) {
            pointers.delete(event.pointerId);
            const ended = pinching.last;
            pinching = null;
            handlers.pinchEnd?.(ended);
            const rest = first();
            if (rest !== null) {
                rest.startX = rest.x;
                rest.startY = rest.y;
                rest.samples = [{ t: now(), x: rest.x, y: rest.y }];
                axis = null;
                dragging = false;
            }
            return;
        }
        pointers.delete(event.pointerId);
        if (dragging) {
            dragging = false;
            handlers.dragEnd?.(dragState(pointer), cancelled);
            return;
        }
        if (!cancelled && !pointer.pinched && now() - pointer.downAt <= TAP_MS * 2) {
            handlers.tap?.(pointer.x, pointer.y, event);
        }
    };
    surface.addEventListener('pointerup', finish, options);
    surface.addEventListener('pointercancel', finish, options);
    surface.addEventListener(
        'dragstart',
        (event) => {
            event.preventDefault();
        },
        options,
    );
}
