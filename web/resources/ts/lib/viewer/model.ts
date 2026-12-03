import type { Box } from '../../motion/rects';

export const SWIPE_FRACTION = 0.25;
export const SWIPE_SPEED = 0.3;
export const EDGE_DAMPING = 0.35;
export const CLOSE_FRACTION = 0.18;
export const CLOSE_SPEED = 0.5;
export const SHEET_FRACTION = 0.3;
export const SHEET_SPEED = 0.5;
export const DOUBLE_TAP_SCALE = 2.5;
export const DOUBLE_TAP_MS = 250;
export const SLIDE_GAP = 16;
export const MIN_ZOOM = 1;

export interface Zoom {
    readonly scale: number;
    readonly x: number;
    readonly y: number;
}

export const NO_ZOOM: Zoom = Object.freeze({ scale: 1, x: 0, y: 0 });

export function maxZoom(naturalWidth: number, shownWidth: number): number {
    if (!(shownWidth > 0) || !(naturalWidth > 0)) {
        return 4;
    }
    return Math.max(4, (naturalWidth / shownWidth) * 2);
}

export function swipeDistance(dx: number, index: number, count: number, rtl: boolean): number {
    const forward = rtl ? dx > 0 : dx < 0;
    const atEdge = forward ? index >= count - 1 : index <= 0;
    return atEdge ? dx * EDGE_DAMPING : dx;
}

export type SwipeOutcome = 'next' | 'previous' | 'stay';

export function swipeOutcome(dx: number, vx: number, width: number, index: number, count: number, rtl: boolean): SwipeOutcome {
    const fling = Math.abs(vx) > SWIPE_SPEED && Math.sign(vx) === Math.sign(dx);
    if (Math.abs(dx) < width * SWIPE_FRACTION && !fling) {
        return 'stay';
    }
    const forward = rtl ? dx > 0 : dx < 0;
    if (forward) {
        return index < count - 1 ? 'next' : 'stay';
    }
    return index > 0 ? 'previous' : 'stay';
}

export function settleDuration(remaining: number, width: number): number {
    const fraction = width > 0 ? Math.min(1, Math.max(0, Math.abs(remaining) / width)) : 1;
    return Math.min(300, Math.max(180, 300 * fraction));
}

export function pullScale(dy: number, height: number): number {
    return 1 - Math.min(0.15, (Math.max(0, dy) / Math.max(1, height)) * 0.3);
}

export function pullDim(dy: number, height: number): number {
    return Math.min(1, Math.max(0, 1 - Math.max(0, dy) / Math.max(1, height / 2)));
}

export function pullCloses(dy: number, vy: number, height: number): boolean {
    return dy > height * CLOSE_FRACTION || (vy > CLOSE_SPEED && dy > 0);
}

export function sheetLeaves(dy: number, vy: number, height: number): boolean {
    return dy > height * SHEET_FRACTION || (vy > SHEET_SPEED && dy > 0);
}

function axis(offset: number, size: number, stageStart: number, stageSize: number, imageStart: number): number {
    if (size <= stageSize) {
        return stageStart + (stageSize - size) / 2 - imageStart;
    }
    const min = stageStart + stageSize - size - imageStart;
    const max = stageStart - imageStart;
    return Math.min(max, Math.max(min, offset));
}

export function clampZoom(zoom: Zoom, image: Box, stage: Box, max: number): Zoom {
    const scale = Math.min(max, Math.max(MIN_ZOOM, zoom.scale));
    if (scale === 1) {
        return NO_ZOOM;
    }
    return {
        scale,
        x: axis(zoom.x, image.width * scale, stage.left, stage.width, image.left),
        y: axis(zoom.y, image.height * scale, stage.top, stage.height, image.top),
    };
}

export function zoomAround(zoom: Zoom, image: Box, pointX: number, pointY: number, scale: number, anchorX = pointX, anchorY = pointY): Zoom {
    const u = (anchorX - image.left - zoom.x) / zoom.scale;
    const v = (anchorY - image.top - zoom.y) / zoom.scale;
    return { scale, x: pointX - image.left - u * scale, y: pointY - image.top - v * scale };
}

export function zoomTransform(zoom: Zoom): string {
    const n = (value: number): string => String(Math.round(value * 1000) / 1000);
    return `translate(${n(zoom.x)}px, ${n(zoom.y)}px) scale(${n(zoom.scale)})`;
}

export function slideOffset(slot: -1 | 0 | 1, width: number, rtl: boolean): number {
    return slot * (width + SLIDE_GAP) * (rtl ? -1 : 1);
}

export function asciiColumns(boxWidth: number, charWidth: number): number {
    if (!(charWidth > 0) || !(boxWidth > 0)) {
        return 40;
    }
    return Math.min(160, Math.max(40, Math.floor(boxWidth / charWidth)));
}

export function inViewport(box: Box, viewport: { readonly width: number; readonly height: number }): boolean {
    return box.width > 0 && box.height > 0 && box.left + box.width > 0 && box.top + box.height > 0 && box.left < viewport.width && box.top < viewport.height;
}
