import { describe, expect, it } from 'vitest';

import { asciiColumns, clampZoom, inViewport, maxZoom, NO_ZOOM, pullCloses, pullDim, pullScale, settleDuration, sheetLeaves, slideOffset, swipeDistance, swipeOutcome, zoomAround, zoomTransform } from './model';

const STAGE = { left: 0, top: 0, width: 400, height: 800 };
const IMAGE = { left: 0, top: 250, width: 400, height: 300 };

describe('viewer gesture maths', () => {
    it('moves to a neighbour after a quarter of the width or a fling, damps the edges and mirrors right-to-left', () => {
        expect(swipeOutcome(-99, 0, 400, 1, 3, false)).toBe('stay');
        expect(swipeOutcome(-101, 0, 400, 1, 3, false)).toBe('next');
        expect(swipeOutcome(40, 0.31, 400, 1, 3, false)).toBe('previous');
        expect(swipeOutcome(40, -0.31, 400, 1, 3, false)).toBe('stay');
        expect(swipeOutcome(-300, 0, 400, 2, 3, false)).toBe('stay');
        expect(swipeOutcome(150, 0, 400, 1, 3, true)).toBe('next');
        expect(swipeDistance(-100, 2, 3, false)).toBeCloseTo(-35, 6);
        expect(swipeDistance(-100, 1, 3, false)).toBe(-100);
        expect(swipeDistance(100, 0, 3, true)).toBe(100);
        expect(swipeDistance(-100, 0, 3, true)).toBeCloseTo(-35, 6);
        expect(slideOffset(1, 400, false)).toBe(416);
        expect(slideOffset(1, 400, true)).toBe(-416);
        expect(settleDuration(400, 400)).toBe(300);
        expect(settleDuration(100, 400)).toBe(180);
        expect(settleDuration(300, 400)).toBe(225);
    });

    it('pulls down to close with shrink and dim, and returns below the thresholds', () => {
        expect(pullScale(0, 800)).toBe(1);
        expect(pullScale(200, 800)).toBeCloseTo(0.925, 6);
        expect(pullScale(2000, 800)).toBeCloseTo(0.85, 6);
        expect(pullDim(200, 800)).toBeCloseTo(0.5, 6);
        expect(pullDim(-50, 800)).toBe(1);
        expect(pullCloses(143, 0, 800)).toBe(false);
        expect(pullCloses(145, 0, 800)).toBe(true);
        expect(pullCloses(20, 0.6, 800)).toBe(true);
        expect(sheetLeaves(59, 0, 200)).toBe(false);
        expect(sheetLeaves(61, 0, 200)).toBe(true);
    });

    it('zooms around a point, keeps the edges outside the stage and centres what is smaller', () => {
        const zoomed = zoomAround(NO_ZOOM, IMAGE, 100, 400, 2.5);
        expect(zoomed).toEqual({ scale: 2.5, x: -150, y: -225 });
        const clamped = clampZoom(zoomed, IMAGE, STAGE, 4);
        expect(clamped.x).toBe(-150);
        expect(clamped.y).toBeCloseTo(-225, 6);
        expect(clampZoom({ scale: 9, x: 0, y: 0 }, IMAGE, STAGE, 4).scale).toBe(4);
        expect(clampZoom({ scale: 0.5, x: 30, y: 30 }, IMAGE, STAGE, 4)).toBe(NO_ZOOM);
        expect(clampZoom({ scale: 2, x: 50, y: 0 }, IMAGE, STAGE, 4).x).toBe(0);
        expect(maxZoom(4000, 400)).toBe(20);
        expect(maxZoom(320, 400)).toBe(4);
        expect(zoomTransform({ scale: 2, x: 1.23456, y: 0 })).toBe('translate(1.235px, 0px) scale(2)');
    });

    it('sizes the ascii view and tells whether a tile is on screen', () => {
        expect(asciiColumns(0, 8)).toBe(40);
        expect(asciiColumns(100_000, 8)).toBe(160);
        expect(asciiColumns(800, 8)).toBe(100);
        expect(inViewport({ left: 0, top: -50, width: 100, height: 40 }, { width: 400, height: 800 })).toBe(false);
        expect(inViewport({ left: 0, top: -50, width: 100, height: 60 }, { width: 400, height: 800 })).toBe(true);
    });
});
