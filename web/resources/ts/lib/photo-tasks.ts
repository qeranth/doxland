import { fail } from './e2e-codes';
import { importRoot, openManifest, openVariant, photoReviewToken, reviewVariant, wipe, type PhotoEntry } from './photo-crypto';
import type { PhotoTaskRequest, PhotoTaskResult, WirePhoto } from './photo-protocol';
import { hex, idBytes } from './photo-session';

export interface PhotoTaskContext {
    readonly subtle: SubtleCrypto;
}

export interface PhotoTaskOutput {
    readonly result: PhotoTaskResult;
    readonly transfer: Transferable[];
}

function wirePhoto(photo: PhotoEntry): WirePhoto {
    return { att: photo.att, contentType: photo.contentType, width: photo.width, height: photo.height, alt: photo.alt, variants: photo.variants.map((variant) => ({ ...variant })) };
}

export async function runPhotoTask(context: PhotoTaskContext, request: PhotoTaskRequest): Promise<PhotoTaskOutput> {
    switch (request.type) {
        case 'photos_open': {
            const set = await openManifest(context.subtle, request.keys, request.manifest, idBytes(request.envelopeId), request.maxCount);
            const root = await importRoot(context.subtle, set.root);
            wipe(set.root);
            const byAtt = new Map(set.photos.map((photo) => [hex(photo.att), photo]));
            const images: (ArrayBuffer | null)[] = [];
            for (const slot of request.slots) {
                const photo = byAtt.get(hex(slot.att));
                const pinned = photo?.variants.find((item) => item.variant === slot.variant);
                if (photo === undefined || pinned === undefined) {
                    images.push(null);
                    continue;
                }
                try {
                    images.push((await openVariant(context.subtle, root, new Uint8Array(slot.envelope), pinned, photo.att)).buffer);
                } catch {
                    images.push(null);
                }
            }
            const transfer = images.filter((item): item is ArrayBuffer => item !== null);
            return { result: { type: 'photos_opened', photos: set.photos.map(wirePhoto), images }, transfer };
        }
        case 'photo_token': {
            const set = await openManifest(context.subtle, request.keys, request.manifest, idBytes(request.envelopeId), request.maxCount);
            try {
                const photo = set.photos.find((item) => hex(item.att) === hex(request.att));
                const display = photo?.variants.find((item) => item.variant === 1);
                if (photo === undefined || display === undefined) {
                    fail('decrypt');
                }
                const token = await photoReviewToken(context.subtle, set.root, new Uint8Array(request.envelope), display, photo.att);
                return { result: { type: 'photo_token', token }, transfer: [] };
            } finally {
                wipe(set.root);
            }
        }
        case 'photo_review': {
            const bytes = await reviewVariant(context.subtle, request.token, new Uint8Array(request.envelope));
            return { result: { type: 'photo_reviewed', bytes: bytes.buffer }, transfer: [bytes.buffer] };
        }
    }
}
