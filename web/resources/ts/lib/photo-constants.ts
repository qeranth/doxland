export const ATT_ID_LEN = 16;
export const ROOT_LEN = 32;
export const ID_LEN = 32;
export const KEY_LEN = 32;
export const SALT_LEN = 32;
export const PREFIX_LEN = 7;
export const NONCE_LEN = 12;
export const COMMIT_LEN = 32;
export const TAG_LEN = 16;
export const CHUNK_LEN = 65_536;
export const PHOTO_MAX_COUNT = 32;
export const MESSAGE_MAX_COUNT = 4;
export const MANIFEST_ARMOR_MAX = 52_074;
export const PHOTO_ENVELOPE_MAX = 12_586_091;
export const PHOTO_BODY_MIN = 4096;
export const ALT_MAX_CHARS = 280;
export const REVIEW_KIND_PHOTO = 3;
export const PASTE_BUCKETS = [1, 2, 4, 8, 16, 24, 32] as const;
export const MESSAGE_BUCKETS = [1, 2, 4] as const;

export type VariantCode = 0 | 1 | 2 | 3;
export type ContentType = 1 | 2;

export const VARIANT_BODY_MAX: Readonly<Record<VariantCode, number>> = { 0: 262_144, 1: 4_194_304, 2: 12_582_912, 3: 1_048_576 };
export const VARIANT_NAMES: Readonly<Record<VariantCode, 'thumb' | 'display' | 'full' | 'medium'>> = { 0: 'thumb', 1: 'display', 2: 'full', 3: 'medium' };
export const VARIANT_BY_NAME: Readonly<Record<'thumb' | 'display' | 'full' | 'medium', VariantCode>> = { thumb: 0, display: 1, full: 2, medium: 3 };

export function slotCount(photos: number, cap: number): number {
    if (!Number.isInteger(photos) || !Number.isInteger(cap) || photos < 1 || photos > cap) {
        return 0;
    }
    const bucket = PASTE_BUCKETS.find((size) => size >= photos) ?? 0;
    return bucket === 0 ? 0 : Math.min(bucket, cap);
}

export function messageSlotCount(photos: number): number {
    if (!Number.isInteger(photos) || photos < 1) {
        return 0;
    }
    return MESSAGE_BUCKETS.find((size) => size >= photos) ?? 0;
}

export function paddingCount(photos: number, cap: number): number {
    const slots = slotCount(photos, cap);
    return slots === 0 ? 0 : slots - photos;
}

export function photosThatFit(slotsLeft: number, current: number, cap: number): number {
    let fit = 0;
    const base = slotCount(current, cap) || 0;
    for (let extra = 1; current + extra <= cap; extra += 1) {
        const needed = slotCount(current + extra, cap) - base;
        if (needed > slotsLeft) {
            break;
        }
        fit = extra;
    }
    return fit;
}
