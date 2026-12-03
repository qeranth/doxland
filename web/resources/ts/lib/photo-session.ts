import { decodeBase64Url } from './base64url';
import { fail, failureOf, isInputCode } from './e2e-codes';
import type { Random } from './e2e-v2';
import { PHOTO_MAX_COUNT, ROOT_LEN, ATT_ID_LEN, type VariantCode } from './photo-constants';
import { drawn, importRoot, openManifest, openVariant, paddingVariant, sealManifest, sealVariant, wipe, type PhotoEntry, type PhotoSet, type VariantEntry } from './photo-crypto';
import type { SessionReply, SessionRequest, WireOrder, WirePhoto, WireVariant } from './photo-protocol';

export interface SessionContext {
    readonly subtle: SubtleCrypto;
    readonly random: Random;
}

export interface Outgoing {
    readonly message: SessionReply;
    readonly transfer: Transferable[];
}

export function idBytes(text: string): Uint8Array<ArrayBuffer> {
    const bytes = decodeBase64Url(text);
    if (bytes === null || bytes.length !== 32) {
        fail('encoding');
    }
    return bytes;
}

export function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function wirePhoto(photo: PhotoEntry): WirePhoto {
    return { att: photo.att, contentType: photo.contentType, width: photo.width, height: photo.height, alt: photo.alt, variants: photo.variants.map((variant): WireVariant => ({ ...variant })) };
}

function failed(ref: number, error: unknown): Outgoing {
    const failure = failureOf(error, 'decrypt');
    return { message: { type: 'session_failed', ref, error: failure.publicClass, field: isInputCode(failure.code) ? failure.code : null }, transfer: [] };
}

export class PhotoSession {
    private rootBytes: Uint8Array<ArrayBuffer> | null = null;
    private root: CryptoKey | null = null;
    private readonly photos = new Map<string, PhotoEntry>();

    constructor(private readonly context: SessionContext) {}

    async start(request: Extract<SessionRequest, { type: 'session_start' }>): Promise<Outgoing> {
        if (this.root !== null) {
            return failed(0, new Error('unsupported'));
        }
        try {
            let kept: PhotoEntry[] = [];
            if (request.edit === null) {
                this.rootBytes = drawn(this.context.random, ROOT_LEN);
            } else {
                const set = await openManifest(this.context.subtle, request.edit.keys, request.edit.manifest, idBytes(request.edit.envelopeId), PHOTO_MAX_COUNT);
                this.rootBytes = set.root;
                kept = [...set.photos];
            }
            this.root = await importRoot(this.context.subtle, this.rootBytes);
            for (const photo of kept) {
                this.photos.set(hex(photo.att), photo);
            }
            return { message: { type: 'session_ready', kept: kept.map(wirePhoto) }, transfer: [] };
        } catch (error) {
            this.close();
            return failed(0, error);
        }
    }

    async handle(request: Exclude<SessionRequest, { type: 'session_start' }>): Promise<Outgoing> {
        const root = this.root;
        if (root === null || this.rootBytes === null) {
            return failed(request.ref, new Error('unsupported'));
        }
        try {
            switch (request.type) {
                case 'session_seal':
                    return await this.seal(root, request);
                case 'session_open': {
                    const photo = this.photos.get(hex(request.att));
                    const pinned = photo?.variants.find((item) => item.variant === request.variant.variant);
                    if (photo === undefined || pinned === undefined) {
                        return failed(request.ref, new Error('decrypt'));
                    }
                    const image = await openVariant(this.context.subtle, root, new Uint8Array(request.envelope), pinned, photo.att);
                    return { message: { type: 'session_opened', ref: request.ref, bytes: image.buffer }, transfer: [image.buffer] };
                }
                case 'session_pad': {
                    const att = drawn(this.context.random, ATT_ID_LEN);
                    const envelopes = request.pattern.map((item) => paddingVariant(att, item.variant, item.bodyLen, this.context.random).buffer);
                    return { message: { type: 'session_padded', ref: request.ref, att, envelopes }, transfer: [...envelopes] };
                }
                case 'session_finish':
                    return await this.finish(request);
            }
        } catch (error) {
            return failed(request.ref, error);
        }
    }

    private async seal(root: CryptoKey, request: Extract<SessionRequest, { type: 'session_seal' }>): Promise<Outgoing> {
        const att = drawn(this.context.random, ATT_ID_LEN);
        const ordered = [...request.variants].sort((a, b) => b.bytes.byteLength - a.bytes.byteLength);
        const sealed: { readonly variant: VariantCode; readonly entry: VariantEntry; readonly envelope: ArrayBuffer }[] = [];
        for (const variant of ordered) {
            const plain = new Uint8Array(variant.bytes);
            const result = await sealVariant(this.context.subtle, root, att, { variant: variant.variant, width: variant.width, height: variant.height, bytes: plain }, this.context.random);
            plain.fill(0);
            const { envelope, ...entry } = result;
            sealed.push({ variant: variant.variant, entry, envelope: envelope.buffer });
        }
        sealed.sort((a, b) => a.variant - b.variant);
        const photo: PhotoEntry = { att, contentType: request.contentType, width: request.width, height: request.height, alt: '', variants: sealed.map((item) => item.entry) };
        this.photos.set(hex(att), photo);
        const envelopes = sealed.map((item) => item.envelope);
        return { message: { type: 'session_sealed', ref: request.ref, photo: wirePhoto(photo), envelopes }, transfer: [...envelopes] };
    }

    private async finish(request: Extract<SessionRequest, { type: 'session_finish' }>): Promise<Outgoing> {
        const rootBytes = this.rootBytes;
        if (rootBytes === null) {
            return failed(request.ref, new Error('unsupported'));
        }
        const photos = request.photos.map((order: WireOrder): PhotoEntry => {
            const photo = this.photos.get(hex(order.att));
            if (photo === undefined) {
                throw new Error('manifest');
            }
            return { ...photo, alt: order.alt };
        });
        if (new Set(photos.map((photo) => hex(photo.att))).size !== photos.length) {
            return failed(request.ref, new Error('manifest'));
        }
        const set: PhotoSet = { root: rootBytes, photos };
        const manifest = await sealManifest(this.context.subtle, request.keys, idBytes(request.envelopeId), set, request.maxCount, this.context.random);
        return { message: { type: 'session_manifest', ref: request.ref, manifest }, transfer: [] };
    }

    close(): void {
        wipe(this.rootBytes);
        this.rootBytes = null;
        this.root = null;
        this.photos.clear();
    }
}
