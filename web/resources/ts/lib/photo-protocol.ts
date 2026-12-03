import { isInputCode, isInternalCode, isPublicClass, type InputCode, type PublicClass } from './e2e-codes';
import { isWireKeys, type WireKeys } from './e2e-protocol';
import { VARIANT_EDGE } from './media-frame';
import { MANIFEST_ARMOR_MAX, PHOTO_ENVELOPE_MAX, PHOTO_MAX_COUNT, VARIANT_BODY_MAX, type ContentType, type VariantCode } from './photo-constants';

export const MAX_ALT_CHARS = 1024;
export const MAX_REF = 1_000_000;
export const MAX_IMAGE_BYTES = 12_582_908;
export const MAX_SOURCE_DIM = 16_384;
export const REVIEW_PHOTO_CHARS = 92;
const ENVELOPE_ID = /^[A-Za-z0-9_-]{43}$/;
const TOKEN = /^[A-Za-z0-9_-]{92}$/;

export interface WireVariant {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bodyLen: number;
    readonly id: Uint8Array<ArrayBuffer>;
}

export interface WirePhoto {
    readonly att: Uint8Array<ArrayBuffer>;
    readonly contentType: ContentType;
    readonly width: number;
    readonly height: number;
    readonly alt: string;
    readonly variants: readonly WireVariant[];
}

export interface WirePlainVariant {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bytes: ArrayBuffer;
}

export interface WireSlotEnvelope {
    readonly att: Uint8Array<ArrayBuffer>;
    readonly variant: VariantCode;
    readonly envelope: ArrayBuffer;
}

export interface WireOrder {
    readonly att: Uint8Array<ArrayBuffer>;
    readonly alt: string;
}

export interface WirePattern {
    readonly variant: VariantCode;
    readonly bodyLen: number;
}

export type SessionRequest =
    | { readonly type: 'session_start'; readonly edit: { readonly keys: WireKeys; readonly manifest: string; readonly envelopeId: string } | null }
    | { readonly type: 'session_seal'; readonly ref: number; readonly contentType: ContentType; readonly width: number; readonly height: number; readonly variants: readonly WirePlainVariant[] }
    | { readonly type: 'session_open'; readonly ref: number; readonly att: Uint8Array<ArrayBuffer>; readonly variant: WireVariant; readonly envelope: ArrayBuffer }
    | { readonly type: 'session_pad'; readonly ref: number; readonly pattern: readonly WirePattern[] }
    | { readonly type: 'session_finish'; readonly ref: number; readonly keys: WireKeys; readonly envelopeId: string; readonly photos: readonly WireOrder[]; readonly maxCount: number };

export type SessionReply =
    | { readonly type: 'session_ready'; readonly kept: readonly WirePhoto[] }
    | { readonly type: 'session_sealed'; readonly ref: number; readonly photo: WirePhoto; readonly envelopes: readonly ArrayBuffer[] }
    | { readonly type: 'session_opened'; readonly ref: number; readonly bytes: ArrayBuffer }
    | { readonly type: 'session_padded'; readonly ref: number; readonly att: Uint8Array<ArrayBuffer>; readonly envelopes: readonly ArrayBuffer[] }
    | { readonly type: 'session_manifest'; readonly ref: number; readonly manifest: string }
    | { readonly type: 'session_failed'; readonly ref: number; readonly error: PublicClass; readonly field: InputCode | null };

export type PhotoTaskRequest =
    | { readonly type: 'photos_open'; readonly keys: WireKeys; readonly manifest: string; readonly envelopeId: string; readonly maxCount: number; readonly slots: readonly WireSlotEnvelope[] }
    | { readonly type: 'photo_token'; readonly keys: WireKeys; readonly manifest: string; readonly envelopeId: string; readonly maxCount: number; readonly att: Uint8Array<ArrayBuffer>; readonly envelope: ArrayBuffer }
    | { readonly type: 'photo_review'; readonly token: string; readonly envelope: ArrayBuffer };

export type PhotoTaskResult =
    | { readonly type: 'photos_opened'; readonly photos: readonly WirePhoto[]; readonly images: readonly (ArrayBuffer | null)[] }
    | { readonly type: 'photo_token'; readonly token: string }
    | { readonly type: 'photo_reviewed'; readonly bytes: ArrayBuffer };

type Fields = Readonly<Record<string, unknown>>;

function record(value: unknown, keys: readonly string[]): Fields | null {
    if (typeof value !== 'object' || value === null || Array.isArray(value)) {
        return null;
    }
    const own = Object.keys(value);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(value, key)) ? (value as Fields) : null;
}

function int(value: unknown, min: number, max: number): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max;
}

function bytes(value: unknown, length: number): value is Uint8Array<ArrayBuffer> {
    return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer && value.length === length && !value.every((byte) => byte === 0);
}

function buffer(value: unknown, max: number): value is ArrayBuffer {
    return value instanceof ArrayBuffer && value.byteLength > 0 && value.byteLength <= max;
}

function isVariantCode(value: unknown): value is VariantCode {
    return value === 0 || value === 1 || value === 2 || value === 3;
}

function isContentType(value: unknown): value is ContentType {
    return value === 1 || value === 2;
}

function text(value: unknown, max: number): value is string {
    return typeof value === 'string' && value.length <= max;
}

export function isWireVariant(value: unknown): value is WireVariant {
    const data = record(value, ['variant', 'width', 'height', 'bodyLen', 'id']);
    if (data === null || !isVariantCode(data['variant'])) {
        return false;
    }
    const edge = VARIANT_EDGE[data['variant']];
    return int(data['width'], 1, edge) && int(data['height'], 1, edge) && int(data['bodyLen'], 4096, VARIANT_BODY_MAX[data['variant']]) && bytes(data['id'], 32);
}

export function isWirePhoto(value: unknown): value is WirePhoto {
    const data = record(value, ['att', 'contentType', 'width', 'height', 'alt', 'variants']);
    const variants = data?.['variants'];
    return (
        data !== null &&
        bytes(data['att'], 16) &&
        isContentType(data['contentType']) &&
        int(data['width'], 1, MAX_SOURCE_DIM) &&
        int(data['height'], 1, MAX_SOURCE_DIM) &&
        text(data['alt'], MAX_ALT_CHARS) &&
        Array.isArray(variants) &&
        variants.length >= 1 &&
        variants.length <= 4 &&
        variants.every(isWireVariant) &&
        new Set(variants.map((item) => item.variant)).size === variants.length &&
        variants.some((item) => item.variant === 1)
    );
}

function isPlainVariant(value: unknown): value is WirePlainVariant {
    const data = record(value, ['variant', 'width', 'height', 'bytes']);
    if (data === null || !isVariantCode(data['variant'])) {
        return false;
    }
    const edge = VARIANT_EDGE[data['variant']];
    return int(data['width'], 1, edge) && int(data['height'], 1, edge) && buffer(data['bytes'], MAX_IMAGE_BYTES);
}

function isOrder(value: unknown): value is WireOrder {
    const data = record(value, ['att', 'alt']);
    return data !== null && bytes(data['att'], 16) && text(data['alt'], MAX_ALT_CHARS);
}

function isPattern(value: unknown): value is WirePattern {
    const data = record(value, ['variant', 'bodyLen']);
    return data !== null && isVariantCode(data['variant']) && int(data['bodyLen'], 4096, VARIANT_BODY_MAX[data['variant']]);
}

function isSlot(value: unknown): value is WireSlotEnvelope {
    const data = record(value, ['att', 'variant', 'envelope']);
    return data !== null && bytes(data['att'], 16) && isVariantCode(data['variant']) && buffer(data['envelope'], PHOTO_ENVELOPE_MAX);
}

function isManifest(value: unknown): value is string {
    return typeof value === 'string' && value.length >= 1 && value.length <= MANIFEST_ARMOR_MAX && /^[A-Za-z0-9_-]+$/.test(value);
}

function isEnvelopeId(value: unknown): value is string {
    return typeof value === 'string' && ENVELOPE_ID.test(value);
}

function list<T>(value: unknown, max: number, item: (entry: unknown) => entry is T, min = 0): value is T[] {
    return Array.isArray(value) && value.length >= min && value.length <= max && value.every(item);
}

function uniqueVariants(variants: readonly { readonly variant: VariantCode }[]): boolean {
    return new Set(variants.map((item) => item.variant)).size === variants.length && variants.some((item) => item.variant === 1);
}

export function parseSessionRequest(value: unknown): SessionRequest | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    switch (Reflect.get(value, 'type')) {
        case 'session_start': {
            const data = record(value, ['type', 'edit']);
            if (data === null) {
                return null;
            }
            if (data['edit'] === null) {
                return { type: 'session_start', edit: null };
            }
            const edit = record(data['edit'], ['keys', 'manifest', 'envelopeId']);
            if (edit === null || !isWireKeys(edit['keys']) || !isManifest(edit['manifest']) || !isEnvelopeId(edit['envelopeId'])) {
                return null;
            }
            return { type: 'session_start', edit: { keys: edit['keys'], manifest: edit['manifest'], envelopeId: edit['envelopeId'] } };
        }
        case 'session_seal': {
            const data = record(value, ['type', 'ref', 'contentType', 'width', 'height', 'variants']);
            const variants = data?.['variants'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !isContentType(data['contentType']) || !int(data['width'], 1, MAX_SOURCE_DIM) || !int(data['height'], 1, MAX_SOURCE_DIM) || !list(variants, 4, isPlainVariant, 1) || !uniqueVariants(variants)) {
                return null;
            }
            return { type: 'session_seal', ref: data['ref'], contentType: data['contentType'], width: data['width'], height: data['height'], variants };
        }
        case 'session_open': {
            const data = record(value, ['type', 'ref', 'att', 'variant', 'envelope']);
            if (data === null || !int(data['ref'], 0, MAX_REF) || !bytes(data['att'], 16) || !isWireVariant(data['variant']) || !buffer(data['envelope'], PHOTO_ENVELOPE_MAX)) {
                return null;
            }
            return { type: 'session_open', ref: data['ref'], att: data['att'], variant: data['variant'], envelope: data['envelope'] };
        }
        case 'session_pad': {
            const data = record(value, ['type', 'ref', 'pattern']);
            const pattern = data?.['pattern'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !list(pattern, 4, isPattern, 1) || !uniqueVariants(pattern)) {
                return null;
            }
            return { type: 'session_pad', ref: data['ref'], pattern };
        }
        case 'session_finish': {
            const data = record(value, ['type', 'ref', 'keys', 'envelopeId', 'photos', 'maxCount']);
            const photos = data?.['photos'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !isWireKeys(data['keys']) || !isEnvelopeId(data['envelopeId']) || !int(data['maxCount'], 1, PHOTO_MAX_COUNT) || !list(photos, data['maxCount'], isOrder, 1)) {
                return null;
            }
            return { type: 'session_finish', ref: data['ref'], keys: data['keys'], envelopeId: data['envelopeId'], photos, maxCount: data['maxCount'] };
        }
        default:
            return null;
    }
}

export function parseSessionReply(value: unknown): SessionReply | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    switch (Reflect.get(value, 'type')) {
        case 'session_ready': {
            const data = record(value, ['type', 'kept']);
            const kept = data?.['kept'];
            return data !== null && list(kept, PHOTO_MAX_COUNT, isWirePhoto) ? { type: 'session_ready', kept } : null;
        }
        case 'session_sealed': {
            const data = record(value, ['type', 'ref', 'photo', 'envelopes']);
            const photo = data?.['photo'];
            const envelopes = data?.['envelopes'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !isWirePhoto(photo) || !Array.isArray(envelopes) || envelopes.length !== photo.variants.length || !envelopes.every((item) => buffer(item, PHOTO_ENVELOPE_MAX))) {
                return null;
            }
            return { type: 'session_sealed', ref: data['ref'], photo, envelopes };
        }
        case 'session_opened': {
            const data = record(value, ['type', 'ref', 'bytes']);
            return data !== null && int(data['ref'], 0, MAX_REF) && buffer(data['bytes'], MAX_IMAGE_BYTES) ? { type: 'session_opened', ref: data['ref'], bytes: data['bytes'] } : null;
        }
        case 'session_padded': {
            const data = record(value, ['type', 'ref', 'att', 'envelopes']);
            const envelopes = data?.['envelopes'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !bytes(data['att'], 16) || !Array.isArray(envelopes) || envelopes.length < 1 || envelopes.length > 4 || !envelopes.every((item) => buffer(item, PHOTO_ENVELOPE_MAX))) {
                return null;
            }
            return { type: 'session_padded', ref: data['ref'], att: data['att'], envelopes };
        }
        case 'session_manifest': {
            const data = record(value, ['type', 'ref', 'manifest']);
            return data !== null && int(data['ref'], 0, MAX_REF) && isManifest(data['manifest']) ? { type: 'session_manifest', ref: data['ref'], manifest: data['manifest'] } : null;
        }
        case 'session_failed': {
            const data = record(value, ['type', 'ref', 'error', 'field']);
            const field = data?.['field'];
            if (data === null || !int(data['ref'], 0, MAX_REF) || !isPublicClass(data['error']) || !(field === null || (isInternalCode(field) && isInputCode(field)))) {
                return null;
            }
            return { type: 'session_failed', ref: data['ref'], error: data['error'], field };
        }
        default:
            return null;
    }
}

export function parsePhotoTask(value: unknown): PhotoTaskRequest | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    switch (Reflect.get(value, 'type')) {
        case 'photos_open': {
            const data = record(value, ['type', 'keys', 'manifest', 'envelopeId', 'maxCount', 'slots']);
            const slots = data?.['slots'];
            if (data === null || !isWireKeys(data['keys']) || !isManifest(data['manifest']) || !isEnvelopeId(data['envelopeId']) || !int(data['maxCount'], 1, PHOTO_MAX_COUNT) || !list(slots, PHOTO_MAX_COUNT * 4, isSlot)) {
                return null;
            }
            return { type: 'photos_open', keys: data['keys'], manifest: data['manifest'], envelopeId: data['envelopeId'], maxCount: data['maxCount'], slots };
        }
        case 'photo_token': {
            const data = record(value, ['type', 'keys', 'manifest', 'envelopeId', 'maxCount', 'att', 'envelope']);
            if (data === null || !isWireKeys(data['keys']) || !isManifest(data['manifest']) || !isEnvelopeId(data['envelopeId']) || !int(data['maxCount'], 1, PHOTO_MAX_COUNT) || !bytes(data['att'], 16) || !buffer(data['envelope'], PHOTO_ENVELOPE_MAX)) {
                return null;
            }
            return { type: 'photo_token', keys: data['keys'], manifest: data['manifest'], envelopeId: data['envelopeId'], maxCount: data['maxCount'], att: data['att'], envelope: data['envelope'] };
        }
        case 'photo_review': {
            const data = record(value, ['type', 'token', 'envelope']);
            if (data === null || typeof data['token'] !== 'string' || !TOKEN.test(data['token']) || !buffer(data['envelope'], PHOTO_ENVELOPE_MAX)) {
                return null;
            }
            return { type: 'photo_review', token: data['token'], envelope: data['envelope'] };
        }
        default:
            return null;
    }
}

export function parsePhotoTaskResult(value: unknown): PhotoTaskResult | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    switch (Reflect.get(value, 'type')) {
        case 'photos_opened': {
            const data = record(value, ['type', 'photos', 'images']);
            const photos = data?.['photos'];
            const images = data?.['images'];
            if (data === null || !list(photos, PHOTO_MAX_COUNT, isWirePhoto) || !Array.isArray(images) || images.length > PHOTO_MAX_COUNT * 4 || !images.every((item) => item === null || buffer(item, MAX_IMAGE_BYTES))) {
                return null;
            }
            return { type: 'photos_opened', photos, images };
        }
        case 'photo_token': {
            const data = record(value, ['type', 'token']);
            return data !== null && typeof data['token'] === 'string' && TOKEN.test(data['token']) ? { type: 'photo_token', token: data['token'] } : null;
        }
        case 'photo_reviewed': {
            const data = record(value, ['type', 'bytes']);
            return data !== null && buffer(data['bytes'], MAX_IMAGE_BYTES) ? { type: 'photo_reviewed', bytes: data['bytes'] } : null;
        }
        default:
            return null;
    }
}
