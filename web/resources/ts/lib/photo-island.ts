import { PHOTO_ENVELOPE_MAX, PHOTO_MAX_COUNT } from './photo-constants';

export const VARIANT_ORDER = ['thumb', 'medium', 'display', 'full'] as const;
export type VariantName = (typeof VARIANT_ORDER)[number];
const EDGE: Readonly<Record<VariantName, number>> = { thumb: 320, medium: 800, display: 1600, full: 4096 };
const ATT = /^[0-9a-f]{32}$/;
const CAP = /^[A-Za-z0-9_-]{72}$/;
const SERVED_URL = /^\/i\/[A-Za-z0-9_-]{22}\/(?:thumb|medium|display|full)$/;
const HELD_URL = /^\/p\/[0-9A-Za-z]{12}\/photos\/(?:0|[1-9][0-9]?)\/(?:thumb|medium|display|full)$/;
const STATES = ['pending', 'review', 'public', 'blocked', 'removed'] as const;
const MAX_IMAGE_BYTES = 12_582_908;
export const ISLAND_MAX = 262_144;

export interface PublicVariant {
    readonly name: VariantName;
    readonly width: number;
    readonly height: number;
    readonly url: string;
}

export interface PublicPhoto {
    readonly att: string;
    readonly position: number;
    readonly state: (typeof STATES)[number];
    readonly width: number;
    readonly height: number;
    readonly alt: string;
    readonly held: boolean;
    readonly variants: readonly [PublicVariant, ...PublicVariant[]];
}

export interface ProtectedSlot {
    readonly att: string;
    readonly position: number;
    readonly variants: Readonly<Partial<Record<VariantName, { readonly cap: string; readonly len: number }>>>;
}

export type PhotoIsland = { readonly world: 'public'; readonly items: readonly PublicPhoto[] } | { readonly world: 'e2e'; readonly manifest: string | null; readonly slots: readonly ProtectedSlot[] };

function fields(value: unknown): Readonly<Record<string, unknown>> | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Readonly<Record<string, unknown>>) : null;
}

function int(value: unknown, min: number, max: number): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max;
}

function isVariantName(value: unknown): value is VariantName {
    return typeof value === 'string' && (VARIANT_ORDER as readonly string[]).includes(value);
}

function readVariant(value: unknown): PublicVariant | null {
    const data = fields(value);
    if (data === null) {
        return null;
    }
    const { name, width, height, url } = data;
    if (!isVariantName(name) || !int(width, 1, 16_384) || !int(height, 1, 16_384) || typeof url !== 'string' || !(SERVED_URL.test(url) || HELD_URL.test(url))) {
        return null;
    }
    return { name, width, height, url };
}

function readPublic(value: unknown): PublicPhoto | null {
    const data = fields(value);
    if (data === null) {
        return null;
    }
    const { att, position, state, width, height, caption, variants } = data;
    if (typeof att !== 'string' || !ATT.test(att) || !int(position, 0, PHOTO_MAX_COUNT - 1) || typeof state !== 'string' || !(STATES as readonly string[]).includes(state) || !int(width, 1, 16_384) || !int(height, 1, 16_384)) {
        return null;
    }
    if (typeof caption !== 'string' || caption.length > 1024 || !Array.isArray(variants) || variants.length === 0 || variants.length > VARIANT_ORDER.length) {
        return null;
    }
    const parsed = variants.map(readVariant);
    const [first, ...rest] = parsed;
    if (first === undefined || first === null || !rest.every((variant): variant is PublicVariant => variant !== null)) {
        return null;
    }
    const list: [PublicVariant, ...PublicVariant[]] = [first, ...rest];
    const held = HELD_URL.test(first.url);
    const ordered = list.every((variant, index) => index === 0 || VARIANT_ORDER.indexOf(variant.name) > VARIANT_ORDER.indexOf(list[index - 1]?.name ?? 'full'));
    if (!ordered || !list.every((variant) => HELD_URL.test(variant.url) === held)) {
        return null;
    }
    return { att, position, state: state as PublicPhoto['state'], width, height, alt: caption, held, variants: list };
}

export function largestVariant(photo: PublicPhoto): PublicVariant {
    return photo.variants[photo.variants.length - 1] ?? photo.variants[0];
}

export function displayVariant(photo: PublicPhoto): PublicVariant {
    return photo.variants.find((variant) => variant.name === 'display') ?? photo.variants.filter((variant) => variant.name !== 'full').at(-1) ?? photo.variants[0];
}

function readSlot(value: unknown): ProtectedSlot | null {
    const data = fields(value);
    const variants = fields(data?.['variants']);
    if (data === null || variants === null || typeof data['att'] !== 'string' || !ATT.test(data['att']) || !int(data['position'], 0, PHOTO_MAX_COUNT - 1)) {
        return null;
    }
    const out: Partial<Record<VariantName, { readonly cap: string; readonly len: number }>> = {};
    for (const [name, entry] of Object.entries(variants)) {
        const item = fields(entry);
        if (!isVariantName(name) || item === null || typeof item['cap'] !== 'string' || !CAP.test(item['cap']) || !int(item['len'], 1, PHOTO_ENVELOPE_MAX)) {
            return null;
        }
        out[name] = { cap: item['cap'], len: item['len'] };
    }
    return out.display === undefined ? null : { att: data['att'], position: data['position'], variants: out };
}

export function parsePhotoIsland(value: unknown): PhotoIsland | null {
    const data = fields(value);
    if (data === null) {
        return null;
    }
    if (data['world'] === 'public') {
        const items = data['items'];
        if (!Array.isArray(items) || items.length > PHOTO_MAX_COUNT) {
            return null;
        }
        const parsed = items.map(readPublic);
        return parsed.every((item): item is PublicPhoto => item !== null) ? { world: 'public', items: parsed } : null;
    }
    if (data['world'] === 'e2e') {
        const slots = data['slots'];
        const manifest = data['manifest'];
        if (!(manifest === null || (typeof manifest === 'string' && manifest.length <= 52_074 && /^[A-Za-z0-9_-]+$/.test(manifest))) || !Array.isArray(slots) || slots.length > PHOTO_MAX_COUNT) {
            return null;
        }
        const parsed = slots.map(readSlot);
        return parsed.every((slot): slot is ProtectedSlot => slot !== null) ? { world: 'e2e', manifest, slots: parsed } : null;
    }
    return null;
}

export function gridVariant(tileWidth: number, pixelRatio: number): VariantName {
    const need = Math.max(1, tileWidth) * Math.max(1, Math.min(3, pixelRatio));
    const fit = (['thumb', 'medium', 'display'] as const).find((name) => EDGE[name] >= need);
    return fit ?? 'display';
}

export function slotVariant(slot: ProtectedSlot, wanted: VariantName): VariantName {
    return slot.variants[wanted] === undefined ? 'display' : wanted;
}

export function hexBytes(hex: string): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(hex.length / 2);
    for (let index = 0; index < out.length; index += 1) {
        out[index] = Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16);
    }
    return out;
}

export function hexOf(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export async function fetchBytes(path: string, accept: 'ciphertext' | 'image', signal?: AbortSignal): Promise<{ readonly bytes: ArrayBuffer; readonly type: string } | null> {
    try {
        const response = await fetch(path, { method: 'GET', mode: 'same-origin', credentials: accept === 'ciphertext' ? 'omit' : 'same-origin', cache: 'default', redirect: 'error', referrerPolicy: 'no-referrer', ...(signal === undefined ? {} : { signal }) });
        const type = (response.headers.get('content-type') ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
        const typeOk = accept === 'ciphertext' ? type === 'application/octet-stream' : type === 'image/jpeg' || type === 'image/webp';
        if (!response.ok || !typeOk || response.body === null) {
            await response.body?.cancel().catch(() => undefined);
            return null;
        }
        const reader = response.body.getReader();
        const parts: Uint8Array[] = [];
        let total = 0;
        for (;;) {
            const { done, value } = await reader.read();
            if (done) {
                break;
            }
            total += value.byteLength;
            if (total > (accept === 'ciphertext' ? PHOTO_ENVELOPE_MAX : MAX_IMAGE_BYTES)) {
                await reader.cancel().catch(() => undefined);
                return null;
            }
            parts.push(value);
        }
        const bytes = new Uint8Array(total);
        let offset = 0;
        for (const part of parts) {
            bytes.set(part, offset);
            offset += part.byteLength;
        }
        return { bytes: bytes.buffer, type };
    } catch {
        return null;
    }
}
