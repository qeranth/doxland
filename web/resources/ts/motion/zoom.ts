import { tokens } from './ease';
import type { Box } from './rects';
import { combine, play, type Motion } from './run';

export interface Placement {
    readonly x: number;
    readonly y: number;
    readonly scale: number;
}

export interface Crop {
    readonly top: number;
    readonly right: number;
    readonly bottom: number;
    readonly left: number;
}

export interface ZoomFrame {
    readonly transform: string;
    readonly clip: string;
}

export function contain(stage: Box, width: number, height: number): Box {
    if (width <= 0 || height <= 0 || stage.width <= 0 || stage.height <= 0) {
        return { left: stage.left, top: stage.top, width: 0, height: 0 };
    }
    const scale = Math.min(stage.width / width, stage.height / height);
    const w = width * scale;
    const h = height * scale;
    return { left: stage.left + (stage.width - w) / 2, top: stage.top + (stage.height - h) / 2, width: w, height: h };
}

export function tileFrame(full: Box, tile: Box, fit: 'cover' | 'contain'): { readonly placement: Placement; readonly crop: Crop } {
    if (full.width <= 0 || full.height <= 0 || tile.width <= 0 || tile.height <= 0) {
        return { placement: { x: 0, y: 0, scale: 1 }, crop: { top: 0, right: 0, bottom: 0, left: 0 } };
    }
    const scale = fit === 'cover' ? Math.max(tile.width / full.width, tile.height / full.height) : Math.min(tile.width / full.width, tile.height / full.height);
    const width = full.width * scale;
    const height = full.height * scale;
    const left = tile.left + (tile.width - width) / 2;
    const top = tile.top + (tile.height - height) / 2;
    const placement = { x: left - full.left, y: top - full.top, scale };
    if (fit === 'contain') {
        return { placement, crop: { top: 0, right: 0, bottom: 0, left: 0 } };
    }
    return {
        placement,
        crop: {
            top: Math.max(0, (tile.top - top) / scale),
            right: Math.max(0, (left + width - (tile.left + tile.width)) / scale),
            bottom: Math.max(0, (top + height - (tile.top + tile.height)) / scale),
            left: Math.max(0, (tile.left - left) / scale),
        },
    };
}

function n(value: number): string {
    return String(Math.round(value * 1000) / 1000);
}

export function transformOf(placement: Placement): string {
    return `translate(${n(placement.x)}px, ${n(placement.y)}px) scale(${n(placement.scale)})`;
}

export function clipOf(crop: Crop, radius: number, scale: number): string {
    const r = scale > 0 ? radius / scale : radius;
    return `inset(${n(crop.top)}px ${n(crop.right)}px ${n(crop.bottom)}px ${n(crop.left)}px round ${n(r)}px)`;
}

export const IDENTITY: Placement = { x: 0, y: 0, scale: 1 };
export const NO_CROP: Crop = { top: 0, right: 0, bottom: 0, left: 0 };

export function zoomFrames(from: Placement, fromCrop: Crop, to: Placement, toCrop: Crop, radius: number): { readonly transform: readonly [string, string]; readonly clip: readonly [string, string] } {
    return {
        transform: [transformOf(from), transformOf(to)],
        clip: [clipOf(fromCrop, radius, from.scale), clipOf(toCrop, radius, to.scale)],
    };
}

export function zoomIn(image: HTMLElement, placement: Placement, crop: Crop, duration?: number): Motion {
    const all = tokens();
    image.style.setProperty('transform-origin', '0 0');
    const frames = zoomFrames(placement, crop, IDENTITY, NO_CROP, all.radius);
    const time = duration ?? all.zoom;
    return combine([
        play(image, 'transform', [{ transform: frames.transform[0] }, { transform: frames.transform[1] }], { duration: time, easing: all.navEase }),
        play(image, 'clip', [{ clipPath: frames.clip[0] }, { clipPath: frames.clip[1] }], { duration: time, easing: all.navEase }),
    ]);
}

export function zoomOut(image: HTMLElement, from: Placement, placement: Placement, crop: Crop, duration?: number): Motion {
    const all = tokens();
    image.style.setProperty('transform-origin', '0 0');
    const frames = zoomFrames(from, NO_CROP, placement, crop, all.radius);
    const time = duration ?? all.zoom;
    return combine([
        play(image, 'transform', [{ transform: frames.transform[0] }, { transform: frames.transform[1] }], { duration: time, easing: all.navEase, fill: 'forwards' }),
        play(image, 'clip', [{ clipPath: frames.clip[0] }, { clipPath: frames.clip[1] }], { duration: time, easing: all.navEase, fill: 'forwards' }),
    ]);
}
