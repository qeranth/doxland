import { beforeAll, describe, expect, it } from 'vitest';

import { armor, dearmor } from '../../wasm/e2e/doxland_e2e.js';
import { fromHex, loadE2eWasm, loadVectors, queue, toHex, type PasteVector } from '../test/vectors';
import { E2eFailure, failureOf, publicClass } from './e2e-codes';
import { openPaste, type PasteKeys } from './e2e-v2';
import { decodePhotoSet, encodePhotoSet, envelopeId, importRoot, openManifest, openVariant, paddingVariant, photoReviewToken, reviewVariant, sealManifest, sealVariant, type PhotoEntry, type PhotoSet, type VariantEntry } from './photo-crypto';
import { idBytes } from './photo-session';
import type { VariantCode } from './photo-constants';

interface ImageSpec {
    readonly bytes: number;
    readonly repeat_hex: string;
}

interface VariantVector {
    readonly variant: number;
    readonly width: number;
    readonly height: number;
    readonly body_len: number;
    readonly att_salt_hex: string;
    readonly nonce_prefix_hex: string;
    readonly envelope_id_hex: string;
    readonly envelope_sha256_hex: string;
    readonly image: ImageSpec;
}

interface PhotoVector {
    readonly alt: string;
    readonly att_id_hex: string;
    readonly content_type: number;
    readonly orig_width: number;
    readonly orig_height: number;
    readonly variants: readonly VariantVector[];
}

interface PositiveVector {
    readonly name: string;
    readonly paste: string;
    readonly fragment: string;
    readonly passphrase: string | null;
    readonly paste_envelope_id_hex: string;
    readonly root_hex: string;
    readonly max_count: number;
    readonly photos: readonly PhotoVector[];
    readonly envelopes: readonly { readonly armored: string; readonly id_hex: string }[];
    readonly manifest: { readonly armored: string; readonly manifest_salt_hex: string; readonly nonce_hex: string };
}

interface NegativeVector {
    readonly name: string;
    readonly operation: string;
    readonly armored: string;
    readonly expect: { readonly error: string; readonly public: string };
    readonly expected_id_hex?: string;
    readonly root_hex?: string;
    readonly paste_envelope_id_hex?: string;
}

interface PhotoVectors {
    readonly positive: readonly PositiveVector[];
    readonly negative: readonly NegativeVector[];
    readonly review: { readonly display_armored: string; readonly expected_image_sha256_hex: string; readonly target_hex: string; readonly token: string };
    readonly message: { readonly root_hex: string; readonly photo_set_hex: string; readonly max_count: number };
}

const subtle = crypto.subtle;
const { main } = loadVectors();
const photos = (main as unknown as { readonly photos: PhotoVectors }).photos;
const pastes = new Map<string, PasteVector>(main.pastes.map((item) => [item.name, item]));
const keys = new Map<string, PasteKeys>();

function image(spec: ImageSpec): Uint8Array<ArrayBuffer> {
    const block = fromHex(spec.repeat_hex);
    return Uint8Array.from({ length: spec.bytes }, (_, index) => block[index % block.length] ?? 0);
}

async function sha256(bytes: Uint8Array): Promise<string> {
    return toHex(new Uint8Array(await subtle.digest('SHA-256', Uint8Array.from(bytes))));
}

function entryOf(vector: VariantVector): VariantEntry {
    return { variant: vector.variant as VariantCode, width: vector.width, height: vector.height, bodyLen: vector.body_len, id: fromHex(vector.envelope_id_hex) };
}

function photoOf(vector: PhotoVector): PhotoEntry {
    return { att: fromHex(vector.att_id_hex), contentType: vector.content_type as 1 | 2, width: vector.orig_width, height: vector.orig_height, alt: vector.alt, variants: vector.variants.map(entryOf) };
}

async function keysOf(vector: PositiveVector): Promise<PasteKeys> {
    const cached = keys.get(vector.name);
    if (cached !== undefined) {
        return cached;
    }
    const paste = pastes.get(vector.paste);
    if (paste?.armored === undefined) {
        throw new Error(`paste ${vector.paste} has no armored envelope`);
    }
    const opened = await openPaste(subtle, paste.armored, vector.fragment, vector.passphrase, 1);
    if (opened.version !== 2) {
        throw new Error('expected a v2 paste');
    }
    keys.set(vector.name, opened.keys);
    return opened.keys;
}

async function codeOf(run: () => Promise<unknown>): Promise<string> {
    try {
        await run();
    } catch (error) {
        return failureOf(error, 'decrypt').code;
    }
    return 'none';
}

beforeAll(() => {
    loadE2eWasm();
});

describe('protected photo vectors (E2E-V2 §26.9)', () => {
    it('opens every positive manifest and variant and reseals them byte for byte', async () => {
        for (const vector of photos.positive) {
            const pasteKeys = await keysOf(vector);
            const set = await openManifest(subtle, pasteKeys, vector.manifest.armored, fromHex(vector.paste_envelope_id_hex), vector.max_count);
            expect(toHex(set.root), vector.name).toBe(vector.root_hex);
            expect(set.photos.map((photo) => [toHex(photo.att), photo.contentType, photo.width, photo.height, photo.alt]), vector.name).toEqual(vector.photos.map((photo) => [photo.att_id_hex, photo.content_type, photo.orig_width, photo.orig_height, photo.alt]));
            const root = await importRoot(subtle, fromHex(vector.root_hex));
            let envelopeIndex = 0;
            for (const photo of vector.photos) {
                for (const variant of photo.variants) {
                    const armored = vector.envelopes[envelopeIndex]?.armored ?? '';
                    envelopeIndex += 1;
                    const envelope = dearmor(armored);
                    expect(toHex(envelopeId(envelope)), `${vector.name} id`).toBe(variant.envelope_id_hex);
                    const opened = await openVariant(subtle, root, envelope, entryOf(variant), fromHex(photo.att_id_hex));
                    expect(await sha256(opened), `${vector.name} image`).toBe(await sha256(image(variant.image)));
                    const resealed = await sealVariant(subtle, root, fromHex(photo.att_id_hex), { variant: variant.variant as VariantCode, width: variant.width, height: variant.height, bytes: image(variant.image) }, queue([fromHex(variant.att_salt_hex), fromHex(variant.nonce_prefix_hex)]));
                    expect(armor(resealed.envelope), `${vector.name} reseal`).toBe(armored);
                    expect(await sha256(resealed.envelope)).toBe(variant.envelope_sha256_hex);
                }
            }
            const set2: PhotoSet = { root: fromHex(vector.root_hex), photos: vector.photos.map(photoOf) };
            const manifest = await sealManifest(subtle, pasteKeys, fromHex(vector.paste_envelope_id_hex), set2, vector.max_count, queue([fromHex(vector.manifest.manifest_salt_hex), fromHex(vector.manifest.nonce_hex)]));
            expect(manifest, `${vector.name} manifest`).toBe(vector.manifest.armored);
        }
    });

    it('refuses every negative case with its code and public class', async () => {
        const first = photos.positive[0];
        if (first === undefined) {
            throw new Error('no positive vector');
        }
        const pasteKeys = await keysOf(first);
        const root = await importRoot(subtle, fromHex(first.root_hex));
        for (const vector of photos.negative) {
            let code: string;
            switch (vector.operation) {
                case 'validate_photo':
                case 'open_photo': {
                    const envelope = dearmor(vector.armored);
                    const header = envelope.length >= 65 ? new DataView(envelope.buffer, envelope.byteOffset, envelope.byteLength) : null;
                    const variant = (header?.getUint8(21) ?? 1) as VariantCode;
                    const entry: VariantEntry = { variant, width: 1, height: 1, bodyLen: header?.getUint32(61) ?? 0, id: vector.expected_id_hex === undefined ? envelopeId(envelope) : fromHex(vector.expected_id_hex) };
                    const vectorRoot = vector.root_hex === undefined ? root : await importRoot(subtle, fromHex(vector.root_hex));
                    code = await codeOf(() => openVariant(subtle, vectorRoot, envelope, entry, envelope.slice(5, 21)));
                    break;
                }
                case 'open_manifest':
                case 'validate_manifest':
                    code = await codeOf(() => openManifest(subtle, pasteKeys, vector.armored, fromHex(vector.paste_envelope_id_hex ?? first.paste_envelope_id_hex), first.max_count));
                    break;
                default:
                    continue;
            }
            if (vector.operation === 'validate_photo' || vector.operation === 'validate_manifest') {
                expect([vector.expect.error, 'decrypt'], vector.name).toContain(code);
            } else {
                expect(code, vector.name).toBe(vector.expect.error);
            }
            expect(publicClass(new E2eFailure(code === 'none' ? 'decrypt' : (code as 'decrypt')).code), vector.name).toBe(vector.expect.public);
        }
    });

    it('opens the photo review token vector and builds the same token from the display envelope', async () => {
        const review = photos.review;
        const display = dearmor(review.display_armored);
        expect(toHex(envelopeId(display))).toBe(review.target_hex);
        const opened = await reviewVariant(subtle, review.token, display);
        expect(await sha256(opened)).toBe(review.expected_image_sha256_hex);
        const first = photos.positive[0];
        const photo = first?.photos[0];
        const variant = photo?.variants.find((item) => item.variant === 1);
        if (first !== undefined && photo !== undefined && variant !== undefined && variant.envelope_id_hex === review.target_hex) {
            const token = await photoReviewToken(subtle, fromHex(first.root_hex), display, entryOf(variant), fromHex(photo.att_id_hex));
            expect(token).toBe(review.token);
        }
        expect(await codeOf(() => reviewVariant(subtle, review.token, dearmor(first?.envelopes[0]?.armored ?? '')))).toBe('decrypt');
    });

    it('encodes and decodes the message photo set', () => {
        const set = decodePhotoSet(fromHex(photos.message.photo_set_hex), photos.message.max_count);
        expect(toHex(set.root)).toBe(photos.message.root_hex);
        expect(toHex(encodePhotoSet(set, photos.message.max_count))).toBe(photos.message.photo_set_hex);
    });

    it('builds padding slots that pass the structural checks and that the photo root does not open', async () => {
        const first = photos.positive[0];
        const variant = first?.photos[0]?.variants[1];
        if (first === undefined || variant === undefined) {
            throw new Error('no vector');
        }
        const att = crypto.getRandomValues(new Uint8Array(16));
        const padding = paddingVariant(att, variant.variant as VariantCode, variant.body_len, (length) => crypto.getRandomValues(new Uint8Array(length)));
        const root = await importRoot(subtle, fromHex(first.root_hex));
        expect(await codeOf(() => openVariant(subtle, root, padding, { ...entryOf(variant), id: envelopeId(padding) }, att))).toBe('decrypt');
        expect(padding.length).toBe(dearmor(first.envelopes[1]?.armored ?? '').length);
        expect(idBytes(armor(fromHex('00'.repeat(32))))).toHaveLength(32);
    });
});
