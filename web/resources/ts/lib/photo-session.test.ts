import { beforeAll, describe, expect, it } from 'vitest';

import { loadE2eWasm } from '../test/vectors';
import { encodeBase64Url } from './base64url';
import { freshRandom, sealFirst, type PasteKeys } from './e2e-v2';
import { parseSessionReply, parseSessionRequest, parsePhotoTask, type WirePhoto } from './photo-protocol';
import { PhotoSession } from './photo-session';
import { runPhotoTask } from './photo-tasks';
import { slotCount, messageSlotCount, paddingCount } from './photo-constants';

const subtle = crypto.subtle;

function image(seed: number, length: number): ArrayBuffer {
    return Uint8Array.from({ length }, (_, index) => (index * 7 + seed) % 256).buffer;
}

async function sealedPaste(): Promise<{ readonly keys: PasteKeys; readonly id: string; readonly armored: string }> {
    const sealed = await sealFirst(subtle, { content: 'photos below', title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false }, { mode: 1, passphrase: null, cost: null }, freshRandom);
    return { keys: sealed.keys, id: encodeBase64Url(sealed.id), armored: sealed.armored };
}

beforeAll(() => {
    loadE2eWasm();
});

describe('photo session in the crypto worker', () => {
    it('seals photos under one root, binds the manifest to the revision and opens it again for an edit', async () => {
        const session = new PhotoSession({ subtle, random: freshRandom });
        const ready = await session.start({ type: 'session_start', edit: null });
        expect(parseSessionReply(ready.message)).toEqual({ type: 'session_ready', kept: [] });
        const sealed = await session.handle({
            type: 'session_seal',
            ref: 1,
            contentType: 1,
            width: 1200,
            height: 900,
            variants: [
                { variant: 1, width: 1200, height: 900, bytes: image(1, 5000) },
                { variant: 0, width: 320, height: 240, bytes: image(2, 900) },
            ],
        });
        const reply = parseSessionReply(sealed.message);
        if (reply?.type !== 'session_sealed') {
            throw new Error('not sealed');
        }
        expect(reply.photo.variants.map((variant) => variant.variant)).toEqual([0, 1]);
        expect(reply.envelopes.every((envelope) => envelope.byteLength >= 4096)).toBe(true);
        expect(sealed.transfer).toHaveLength(2);
        const padded = parseSessionReply((await session.handle({ type: 'session_pad', ref: 2, pattern: reply.photo.variants.map((variant) => ({ variant: variant.variant, bodyLen: variant.bodyLen })) })).message);
        expect(padded?.type).toBe('session_padded');
        const paste = await sealedPaste();
        const finished = parseSessionReply((await session.handle({ type: 'session_finish', ref: 3, keys: paste.keys, envelopeId: paste.id, photos: [{ att: reply.photo.att, alt: 'a red bike' }], maxCount: 8 })).message);
        if (finished?.type !== 'session_manifest') {
            throw new Error('no manifest');
        }
        const editing = new PhotoSession({ subtle, random: freshRandom });
        const reopened = parseSessionReply((await editing.start({ type: 'session_start', edit: { keys: paste.keys, manifest: finished.manifest, envelopeId: paste.id } })).message);
        if (reopened?.type !== 'session_ready') {
            throw new Error('not reopened');
        }
        const kept: WirePhoto | undefined = reopened.kept[0];
        expect(kept?.alt).toBe('a red bike');
        expect(encodeBase64Url(kept?.att ?? new Uint8Array(0))).toBe(encodeBase64Url(reply.photo.att));
        const thumb = kept?.variants.find((variant) => variant.variant === 0);
        const envelope = reply.envelopes[0];
        if (kept === undefined || thumb === undefined || envelope === undefined) {
            throw new Error('missing thumb');
        }
        const opened = parseSessionReply((await editing.handle({ type: 'session_open', ref: 4, att: kept.att, variant: thumb, envelope })).message);
        expect(opened?.type === 'session_opened' ? new Uint8Array(opened.bytes) : null).toEqual(new Uint8Array(image(2, 900)));
        const shown = await runPhotoTask({ subtle }, { type: 'photos_open', keys: paste.keys, manifest: finished.manifest, envelopeId: paste.id, maxCount: 32, slots: [{ att: kept.att, variant: 0, envelope }, { att: crypto.getRandomValues(new Uint8Array(16)), variant: 0, envelope }] });
        expect(shown.result.type === 'photos_opened' ? shown.result.images.map((item) => item?.byteLength ?? null) : null).toEqual([900, null]);
        session.close();
        editing.close();
    });

    it('refuses a manifest for another revision and a photo the session did not seal', async () => {
        const session = new PhotoSession({ subtle, random: freshRandom });
        await session.start({ type: 'session_start', edit: null });
        const paste = await sealedPaste();
        const other = await sealedPaste();
        const failed = parseSessionReply((await session.handle({ type: 'session_finish', ref: 9, keys: paste.keys, envelopeId: other.id, photos: [{ att: crypto.getRandomValues(new Uint8Array(16)), alt: '' }], maxCount: 8 })).message);
        expect(failed).toMatchObject({ type: 'session_failed', ref: 9 });
        const notMine = await session.handle({ type: 'session_open', ref: 10, att: crypto.getRandomValues(new Uint8Array(16)), variant: { variant: 0, width: 1, height: 1, bodyLen: 4096, id: crypto.getRandomValues(new Uint8Array(32)) }, envelope: new ArrayBuffer(4219) });
        expect(parseSessionReply(notMine.message)).toMatchObject({ type: 'session_failed', ref: 10 });
        const refused = await new PhotoSession({ subtle, random: freshRandom }).handle({ type: 'session_pad', ref: 1, pattern: [{ variant: 1, bodyLen: 4096 }] });
        expect(parseSessionReply(refused.message)).toMatchObject({ type: 'session_failed', error: 'unavailable' });
    });

    it('validates every session and task message with exact members and bounds', () => {
        expect(parseSessionRequest({ type: 'session_start', edit: null })).not.toBeNull();
        expect(parseSessionRequest({ type: 'session_start', edit: null, extra: 1 })).toBeNull();
        expect(parseSessionRequest({ type: 'session_seal', ref: 1, contentType: 3, width: 1, height: 1, variants: [] })).toBeNull();
        expect(parseSessionRequest({ type: 'session_seal', ref: 1, contentType: 1, width: 1, height: 1, variants: [{ variant: 0, width: 1, height: 1, bytes: new ArrayBuffer(1) }] })).toBeNull();
        expect(parseSessionRequest({ type: 'session_seal', ref: 1, contentType: 1, width: 1, height: 1, variants: [{ variant: 1, width: 1601, height: 1, bytes: new ArrayBuffer(1) }] })).toBeNull();
        expect(parseSessionRequest({ type: 'session_pad', ref: 1, pattern: [{ variant: 1, bodyLen: 4095 }] })).toBeNull();
        expect(parseSessionRequest({ type: 'session_finish', ref: 1, keys: {}, envelopeId: 'x', photos: [], maxCount: 8 })).toBeNull();
        expect(parsePhotoTask({ type: 'photo_review', token: 'A'.repeat(92), envelope: new ArrayBuffer(10) })).not.toBeNull();
        expect(parsePhotoTask({ type: 'photo_review', token: 'A'.repeat(91), envelope: new ArrayBuffer(10) })).toBeNull();
        expect(parseSessionReply({ type: 'session_failed', ref: 1, error: 'failed', field: 'photo' })).not.toBeNull();
        expect(parseSessionReply({ type: 'session_failed', ref: 1, error: 'oops', field: null })).toBeNull();
    });

    it('pads photo counts to the buckets of E2E-V2 §26.10 within the per-paste cap', () => {
        expect([1, 2, 3, 4, 5, 8, 9, 16, 17, 24].map((n) => slotCount(n, 24))).toEqual([1, 2, 4, 4, 8, 8, 16, 16, 24, 24]);
        expect(slotCount(9, 8)).toBe(0);
        expect(slotCount(0, 8)).toBe(0);
        expect([1, 2, 3, 4, 5].map(messageSlotCount)).toEqual([1, 2, 4, 4, 0]);
        expect([3, 5, 7].map((n) => paddingCount(n, 8))).toEqual([1, 3, 1]);
    });
});
