import { describe, expect, it } from 'vitest';

import { glideDuration, insetWithin, parseInset } from './glide';
import { lockAxis, pinchOf, velocity } from './gesture';
import { originOf } from './pop';
import { staggerDelay } from './stagger';
import { sampledTranslate, groupMorph } from './transitions';
import { clipOf, contain, tileFrame, transformOf } from './zoom';

describe('geometry of the engine', () => {
    it('places a contained photo and maps it onto a cover tile with the crop that the tile shows', () => {
        const stage = { left: 0, top: 0, width: 400, height: 800 };
        const full = contain(stage, 1600, 1200);
        expect(full).toEqual({ left: 0, top: 250, width: 400, height: 300 });
        const tile = { left: 20, top: 1000, width: 100, height: 100 };
        const { placement, crop } = tileFrame(full, tile, 'cover');
        expect(placement.scale).toBeCloseTo(1 / 3, 6);
        expect(placement.x + full.left + 400 * placement.scale).toBeCloseTo(tile.left + tile.width + (400 / 3 - 100) / 2, 6);
        expect(crop.top).toBeCloseTo(0, 6);
        expect(crop.left).toBeCloseTo(50, 6);
        expect(crop.right).toBeCloseTo(50, 6);
        const visibleWidth = (400 - crop.left - crop.right) * placement.scale;
        expect(visibleWidth).toBeCloseTo(100, 6);
        expect(transformOf(placement)).toBe('translate(3.333px, 750px) scale(0.333)');
        expect(clipOf(crop, 2, placement.scale)).toBe('inset(0px 50px 0px 50px round 6px)');
        expect(tileFrame(full, tile, 'contain').crop).toEqual({ top: 0, right: 0, bottom: 0, left: 0 });
    });

    it('locks the axis after 8 px and measures velocity over the last 80 ms', () => {
        expect(lockAxis(5, 7, null)).toBeNull();
        expect(lockAxis(9, 3, null)).toBe('x');
        expect(lockAxis(2, -12, null)).toBe('y');
        expect(lockAxis(100, 0, 'y')).toBe('y');
        const samples = [
            { t: 0, x: 0, y: 0 },
            { t: 100, x: 10, y: 0 },
            { t: 140, x: 30, y: 4 },
            { t: 180, x: 50, y: 8 },
        ];
        const speed = velocity(samples, 180);
        expect(speed.vx).toBeCloseTo(0.5, 6);
        expect(speed.vy).toBeCloseTo(0.1, 6);
        expect(pinchOf({ x: 0, y: 0 }, { x: 200, y: 0 }, 100, 50, 0)).toEqual({ scale: 2, cx: 100, cy: 0, startCx: 50, startCy: 0 });
    });

    it('keeps the round 8 glide durations and reads insets', () => {
        expect(glideDuration(0, true)).toBe(200);
        expect(glideDuration(400, true)).toBe(270);
        expect(glideDuration(1000, false)).toBe(340);
        expect(insetWithin({ left: 0, top: 0, width: 300, height: 44 }, { left: 100, top: 0, width: 100, height: 44 })).toEqual({ top: 0, right: 100, bottom: 0, left: 100 });
        expect(parseInset('inset(1px 2px 3px 4px round 2px)')).toEqual({ top: 1, right: 2, bottom: 3, left: 4 });
        expect(parseInset('none')).toBeNull();
    });

    it('staggers at most eight entries and puts the pop origin at the trigger', () => {
        expect([0, 1, 7, 8, 12].map((index) => staggerDelay(index, 30))).toEqual([0, 30, 210, 210, 210]);
        expect(originOf({ left: 100, top: 200, width: 200, height: 100 }, { left: 250, top: 160, width: 40, height: 30 })).toBe('170px 0px');
        expect(originOf({ left: 100, top: 200, width: 200, height: 100 }, null)).toBe('50% 50%');
    });

    it('turns a UA group size animation into one transform from the old place scaled by the width ratio', () => {
        expect(groupMorph({ transform: 'matrix(1, 0, 0, 1, 10, 20)', width: '600px', height: '200px' }, { transform: 'matrix(1, 0, 0, 1, 0, 0)', width: '400px', height: '60px' })).toEqual({ from: 'matrix(1, 0, 0, 1, 10, 20) scale(1.5)', to: 'matrix(1, 0, 0, 1, 0, 0) scale(1)' });
        const frames = sampledTranslate([{ distance: 100, duration: 300, delay: 0, easing: (p) => p }], 300, 4);
        expect(frames.map((frame) => frame.translate)).toEqual(['0px 100px', '0px 75px', '0px 50px', '0px 25px', '0px 0px']);
    });
});
