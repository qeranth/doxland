import {
    manifest_plan,
    open_manifest_record,
    open_photo_set,
    parse_manifest,
    parse_photo,
    photo_id,
    photo_open_body,
    photo_plan,
    photo_review_token,
    PhotoSetBuilder,
    type PhotoSetView,
    type PhotoView,
} from 'virtual:doxland-e2e-photo';

import { armor, ct_eq, dearmor, parse_review_token } from '../../wasm/e2e/doxland_e2e.js';
import { fail, failureOf, type InternalCode } from './e2e-codes';
import { owned, type PasteKeys, type Random } from './e2e-v2';
import { CHUNK_LEN, COMMIT_LEN, KEY_LEN, MANIFEST_ARMOR_MAX, NONCE_LEN, PHOTO_BODY_MIN, PHOTO_ENVELOPE_MAX, PREFIX_LEN, REVIEW_KIND_PHOTO, ROOT_LEN, SALT_LEN, TAG_LEN, VARIANT_BODY_MAX, type ContentType, type VariantCode } from './photo-constants';

export interface SealedVariant {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bodyLen: number;
    readonly id: Uint8Array<ArrayBuffer>;
    readonly envelope: Uint8Array<ArrayBuffer>;
}

export interface VariantEntry {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bodyLen: number;
    readonly id: Uint8Array<ArrayBuffer>;
}

export interface PhotoEntry {
    readonly att: Uint8Array<ArrayBuffer>;
    readonly contentType: ContentType;
    readonly width: number;
    readonly height: number;
    readonly alt: string;
    readonly variants: readonly VariantEntry[];
}

export interface PhotoSet {
    readonly root: Uint8Array<ArrayBuffer>;
    readonly photos: readonly PhotoEntry[];
}

export interface PlainVariant {
    readonly variant: VariantCode;
    readonly width: number;
    readonly height: number;
    readonly bytes: Uint8Array;
}

interface Freeable {
    free(): void;
}

function release(...items: (Freeable | null | undefined)[]): void {
    for (const item of items) {
        item?.free();
    }
}

export function wipe(...buffers: (Uint8Array | null | undefined)[]): void {
    for (const buffer of buffers) {
        buffer?.fill(0);
    }
}

function wasm<T>(run: () => T, fallback: InternalCode): T {
    try {
        return run();
    } catch (error) {
        throw failureOf(error, fallback);
    }
}

export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && ct_eq(a, b);
}

export function drawn(random: Random, length: number): Uint8Array<ArrayBuffer> {
    const out = random(length);
    if (out.length !== length || out.every((byte) => byte === 0)) {
        wipe(out);
        fail('entropy');
    }
    return out;
}

function concat(parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
    let offset = 0;
    for (const part of parts) {
        out.set(part, offset);
        offset += part.length;
    }
    return out;
}

function hkdf(salt: Uint8Array, info: Uint8Array): HkdfParams {
    return { name: 'HKDF', hash: 'SHA-256', salt: owned(salt), info: owned(info) };
}

function isVariant(value: number): value is VariantCode {
    return value === 0 || value === 1 || value === 2 || value === 3;
}

export async function importRoot(subtle: SubtleCrypto, root: Uint8Array, usages: KeyUsage[] = ['deriveKey']): Promise<CryptoKey> {
    try {
        if (root.length !== ROOT_LEN || root.every((byte) => byte === 0)) {
            fail('random');
        }
        return await subtle.importKey('raw', Uint8Array.from(root), 'HKDF', false, usages);
    } catch (error) {
        throw failureOf(error, 'random');
    }
}

interface PhotoKeys {
    readonly aead: CryptoKey;
    readonly commit: CryptoKey;
}

async function photoKeys(subtle: SubtleCrypto, root: CryptoKey, salt: Uint8Array, info: (label: string) => Uint8Array, usage: 'encrypt' | 'decrypt'): Promise<PhotoKeys> {
    const aead = await subtle.deriveKey(hkdf(salt, info('photo')), root, { name: 'AES-GCM', length: 256 }, false, [usage]);
    const commit = await subtle.deriveKey(hkdf(salt, info('photo-commit')), root, { name: 'HMAC', hash: 'SHA-256', length: 256 }, false, ['sign']);
    return { aead, commit };
}

async function commitmentHolds(subtle: SubtleCrypto, key: CryptoKey, message: Uint8Array, commitment: Uint8Array): Promise<boolean> {
    const tag = new Uint8Array(await subtle.sign('HMAC', key, owned(message)));
    try {
        return sameBytes(tag, commitment);
    } finally {
        wipe(tag);
    }
}

async function decryptBody(subtle: SubtleCrypto, key: CryptoKey, view: PhotoView): Promise<Uint8Array<ArrayBuffer>> {
    const bodyLen = view.body_len();
    const count = view.chunk_count();
    const body = new Uint8Array(bodyLen);
    let offset = 0;
    try {
        for (let index = 0; index < count; index += 1) {
            const plain = new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: owned(view.chunk_nonce(index)), additionalData: owned(view.chunk_aad(index)), tagLength: 128 }, key, owned(view.chunk(index))));
            if (offset + plain.length > bodyLen) {
                wipe(plain);
                fail('decrypt');
            }
            body.set(plain, offset);
            offset += plain.length;
            wipe(plain);
        }
        if (offset !== bodyLen) {
            fail('decrypt');
        }
        return owned(wasm(() => photo_open_body(body), 'decrypt'));
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        wipe(body);
    }
}

function photoView(envelope: Uint8Array): PhotoView {
    return wasm(() => parse_photo(Uint8Array.from(envelope)), 'field');
}

export function envelopeId(envelope: Uint8Array): Uint8Array<ArrayBuffer> {
    return owned(photo_id(envelope));
}

export async function openVariant(subtle: SubtleCrypto, root: CryptoKey, envelope: Uint8Array, expected: VariantEntry, att: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    if (envelope.length > PHOTO_ENVELOPE_MAX || !sameBytes(envelopeId(envelope), expected.id)) {
        fail('decrypt');
    }
    const view = photoView(envelope);
    try {
        if (view.variant() !== expected.variant || view.body_len() !== expected.bodyLen || !sameBytes(view.att_id(), att)) {
            fail('decrypt');
        }
        const keys = await photoKeys(subtle, root, view.att_salt(), (label) => view.info(label), 'decrypt');
        if (!(await commitmentHolds(subtle, keys.commit, view.commit_message(), view.commitment()))) {
            fail('decrypt');
        }
        return await decryptBody(subtle, keys.aead, view);
    } finally {
        release(view);
    }
}

export async function sealVariant(subtle: SubtleCrypto, root: CryptoKey, att: Uint8Array, plain: PlainVariant, random: Random): Promise<SealedVariant> {
    const salt = drawn(random, SALT_LEN);
    const prefix = drawn(random, PREFIX_LEN);
    const plan = wasm(() => photo_plan(att, plain.variant, salt, prefix, plain.bytes.length), 'photo');
    let body: Uint8Array<ArrayBuffer> | null = null;
    try {
        body = owned(wasm(() => plan.body(Uint8Array.from(plain.bytes)), 'photo'));
        const keys = await photoKeys(subtle, root, salt, (label) => plan.info(label), 'encrypt');
        const commitment = new Uint8Array(await subtle.sign('HMAC', keys.commit, owned(plan.commit_message())));
        const parts: Uint8Array[] = [];
        const count = plan.chunk_count();
        for (let index = 0; index < count; index += 1) {
            const slice = body.slice(index * CHUNK_LEN, Math.min(body.length, (index + 1) * CHUNK_LEN));
            parts.push(new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: owned(plan.chunk_nonce(index)), additionalData: owned(plan.chunk_aad(index)), tagLength: 128 }, keys.aead, slice)));
            wipe(slice);
        }
        const envelope = owned(wasm(() => plan.assemble(commitment, concat(parts)), 'photo'));
        const id = envelopeId(envelope);
        const entry: VariantEntry = { variant: plain.variant, width: plain.width, height: plain.height, bodyLen: plan.body_len(), id };
        const reopened = await openVariant(subtle, root, envelope, entry, att);
        const same = sameBytes(reopened, plain.bytes);
        wipe(reopened);
        if (!same) {
            fail('decrypt');
        }
        return { ...entry, envelope };
    } finally {
        wipe(body, salt, prefix);
        release(plan);
    }
}

const RANDOM_STEP = 65_536;

export function fill(random: Random, length: number): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(length);
    for (let offset = 0; offset < length; offset += RANDOM_STEP) {
        out.set(drawn(random, Math.min(RANDOM_STEP, length - offset)), offset);
    }
    return out;
}

export function paddingVariant(att: Uint8Array, variant: VariantCode, bodyLen: number, random: Random): Uint8Array<ArrayBuffer> {
    if (!Number.isInteger(bodyLen) || bodyLen < PHOTO_BODY_MIN || bodyLen > VARIANT_BODY_MAX[variant]) {
        fail('size');
    }
    const plan = wasm(() => photo_plan(att, variant, drawn(random, SALT_LEN), drawn(random, PREFIX_LEN), bodyLen - 4), 'photo');
    try {
        if (plan.body_len() !== bodyLen) {
            fail('size');
        }
        const chunks = plan.chunk_count();
        const fieldLen = bodyLen + TAG_LEN * chunks;
        const envelope = owned(wasm(() => plan.assemble(drawn(random, COMMIT_LEN), fill(random, fieldLen)), 'photo'));
        const view = photoView(envelope);
        release(view);
        return envelope;
    } finally {
        release(plan);
    }
}

function manifestKeys(subtle: SubtleCrypto, keys: PasteKeys, info: (label: string) => Uint8Array, usage: 'encrypt' | 'decrypt'): Promise<PhotoKeys> {
    return Promise.all([
        subtle.deriveKey(hkdf(keys.salt, info('manifest')), keys.base, { name: 'AES-GCM', length: 256 }, false, [usage]),
        subtle.deriveKey(hkdf(keys.salt, info('manifest-commit')), keys.base, { name: 'HMAC', hash: 'SHA-256', length: 256 }, false, ['sign']),
    ]).then(([aead, commit]) => ({ aead, commit }));
}

function builderOf(set: PhotoSet): PhotoSetBuilder {
    const builder = wasm(() => new PhotoSetBuilder(Uint8Array.from(set.root)), 'manifest');
    try {
        for (const photo of set.photos) {
            const index = wasm(() => builder.add_photo(photo.att, photo.contentType, photo.width, photo.height, photo.alt), 'manifest');
            for (const variant of [...photo.variants].sort((a, b) => a.variant - b.variant)) {
                wasm(() => {
                    builder.add_variant(index, variant.variant, variant.width, variant.height, variant.bodyLen, variant.id);
                }, 'manifest');
            }
        }
        return builder;
    } catch (error) {
        release(builder);
        throw error;
    }
}

function readSet(view: PhotoSetView): PhotoSet {
    const photos: PhotoEntry[] = [];
    const count = view.count();
    for (let index = 0; index < count; index += 1) {
        const contentType = view.content_type(index);
        const size = view.orig_size(index);
        const codes = [...view.variants(index)];
        if ((contentType !== 1 && contentType !== 2) || size.length !== 2) {
            fail('decrypt');
        }
        const variants = codes.map((code): VariantEntry => {
            if (!isVariant(code)) {
                fail('decrypt');
            }
            const [width, height, bodyLen] = view.variant_size(index, code);
            if (width === undefined || height === undefined || bodyLen === undefined) {
                fail('decrypt');
            }
            return { variant: code, width, height, bodyLen, id: owned(view.variant_id(index, code)) };
        });
        photos.push({ att: owned(view.att_id(index)), contentType, width: size[0] ?? 0, height: size[1] ?? 0, alt: view.alt(index), variants });
    }
    return { root: owned(view.root()), photos };
}

export async function sealManifest(subtle: SubtleCrypto, keys: PasteKeys, pasteEnvelopeId: Uint8Array, set: PhotoSet, maxCount: number, random: Random): Promise<string> {
    const builder = builderOf(set);
    const salt = drawn(random, SALT_LEN);
    const nonce = drawn(random, NONCE_LEN);
    const plan = wasm(() => manifest_plan(pasteEnvelopeId, salt, nonce, builder, maxCount), 'manifest');
    let record: Uint8Array<ArrayBuffer> | null = null;
    try {
        record = owned(plan.record());
        const derived = await manifestKeys(subtle, keys, (label) => plan.info(label, keys.context), 'encrypt');
        const commitment = new Uint8Array(await subtle.sign('HMAC', derived.commit, owned(plan.commit_message())));
        const ciphertext = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: owned(plan.aad()), tagLength: 128 }, derived.aead, record));
        const armored = armor(wasm(() => plan.assemble(commitment, ciphertext), 'manifest'));
        const reopened = await openManifest(subtle, keys, armored, pasteEnvelopeId, maxCount);
        const same = sameSet(reopened, set);
        wipe(reopened.root);
        if (!same) {
            fail('decrypt');
        }
        return armored;
    } finally {
        wipe(record, salt, nonce);
        release(plan, builder);
    }
}

function sameSet(a: PhotoSet, b: PhotoSet): boolean {
    return (
        sameBytes(a.root, b.root) &&
        a.photos.length === b.photos.length &&
        a.photos.every((photo, index) => {
            const other = b.photos[index];
            return (
                other !== undefined &&
                sameBytes(photo.att, other.att) &&
                photo.contentType === other.contentType &&
                photo.width === other.width &&
                photo.height === other.height &&
                photo.variants.length === other.variants.length &&
                photo.variants.every((variant) => other.variants.some((item) => item.variant === variant.variant && item.width === variant.width && item.height === variant.height && item.bodyLen === variant.bodyLen && sameBytes(item.id, variant.id)))
            );
        })
    );
}

export async function openManifest(subtle: SubtleCrypto, keys: PasteKeys, armored: string, pasteEnvelopeId: Uint8Array, maxCount: number): Promise<PhotoSet> {
    if (armored.length > MANIFEST_ARMOR_MAX) {
        fail('too_large');
    }
    const view = wasm(() => parse_manifest(dearmor(armored)), 'field');
    let record: Uint8Array<ArrayBuffer> | null = null;
    let set: PhotoSetView | null = null;
    try {
        if (!sameBytes(view.paste_envelope_id(), pasteEnvelopeId)) {
            fail('decrypt');
        }
        const derived = await manifestKeys(subtle, keys, (label) => view.info(label, keys.context), 'decrypt');
        if (!(await commitmentHolds(subtle, derived.commit, view.commit_message(), view.commitment()))) {
            fail('decrypt');
        }
        try {
            record = new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: owned(view.nonce()), additionalData: owned(view.aad()), tagLength: 128 }, derived.aead, owned(view.ciphertext())));
        } catch {
            fail('decrypt');
        }
        const opened = record;
        set = wasm(() => open_manifest_record(opened, maxCount), 'decrypt');
        return readSet(set);
    } finally {
        wipe(record);
        release(view, set);
    }
}

export function encodePhotoSet(set: PhotoSet, maxCount: number): Uint8Array<ArrayBuffer> {
    const builder = builderOf(set);
    try {
        return owned(wasm(() => builder.encode(maxCount), 'manifest'));
    } finally {
        release(builder);
    }
}

export function decodePhotoSet(bytes: Uint8Array, maxCount: number): PhotoSet {
    const view = wasm(() => open_photo_set(Uint8Array.from(bytes), maxCount), 'decrypt');
    try {
        return readSet(view);
    } finally {
        release(view);
    }
}

export async function photoReviewToken(subtle: SubtleCrypto, rootBytes: Uint8Array, envelope: Uint8Array, entry: VariantEntry, att: Uint8Array): Promise<string> {
    if (entry.variant !== 1) {
        fail('field');
    }
    const root = await importRoot(subtle, rootBytes, ['deriveKey', 'deriveBits']);
    const image = await openVariant(subtle, root, envelope, entry, att);
    wipe(image);
    const view = photoView(envelope);
    let key: Uint8Array<ArrayBuffer> | null = null;
    try {
        key = new Uint8Array(await subtle.deriveBits(hkdf(view.att_salt(), view.info('photo')), root, KEY_LEN * 8));
        const material = key;
        return wasm(() => photo_review_token(entry.id, material), 'field');
    } finally {
        wipe(key);
        release(view);
    }
}

export async function reviewVariant(subtle: SubtleCrypto, token: string, envelope: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    const review = wasm(() => parse_review_token(token), 'link');
    let raw: Uint8Array<ArrayBuffer> | null = null;
    try {
        if (review.kind !== REVIEW_KIND_PHOTO || !sameBytes(envelopeId(envelope), review.target())) {
            fail('decrypt');
        }
        const view = photoView(envelope);
        try {
            if (view.variant() !== 1) {
                fail('decrypt');
            }
            raw = owned(review.key(0));
            const key = await subtle.importKey('raw', raw, { name: 'AES-GCM' }, false, ['decrypt']);
            return await decryptBody(subtle, key, view);
        } finally {
            release(view);
        }
    } finally {
        wipe(raw);
        release(review);
    }
}
