import { beforeAll, describe, expect, it } from 'vitest';

import { armor, body_len_for, dearmor, parse_envelope, parse_fragment } from '../../wasm/e2e/doxland_e2e.js';
import v1Vectors from '../../../../docs/vectors/e2e.json';
import { applyOps, contentOf, fromHex, loadE2eWasm, loadVectors, queue, sha256Hex, toHex, type NegativeVector, type PasteVector } from '../test/vectors';
import { decodeBase64Url, encodeBase64Url } from './base64url';
import { E2eFailure, isInternalCode, publicClass } from './e2e-codes';
import {
    ARGON_KEY_PASSPHRASE,
    ARGON_PASSPHRASE_ONLY,
    COMMENT_ARMOR_MAX_CHARS,
    COMMENT_ARMOR_MIN_CHARS,
    commentReviewToken,
    freshRandom,
    MODE_KEY,
    MODE_KEY_PASSPHRASE,
    MODE_PASSPHRASE,
    openComment,
    openPaste,
    pasteReviewToken,
    PASSPHRASE_ONLY_MIN_CHARS,
    reviewComment,
    reviewPaste,
    sealComment,
    sealFirst,
    sealNext,
    SITE_ARMOR_MAX_CHARS,
    SITE_CONTENT_MAX_BYTES,
    verifyHistory,
    type Mode,
    type PasteKeys,
} from './e2e-v2';

const subtle = crypto.subtle;
const { main, large } = loadVectors();
const pastes = new Map<string, PasteVector>(main.pastes.map((item) => [item.name, item]));
const keys = new Map<string, PasteKeys>();
const reviewKeys = new Map<string, PasteKeys>();

function paste(name: string): PasteVector {
    const found = pastes.get(name);
    if (found === undefined) {
        throw new Error(`unknown paste ${name}`);
    }
    return found;
}

function armoredOf(name: string): string {
    const item = paste(name);
    const text = item.armored ?? (item.armored_in === undefined ? undefined : large.armored[name]);
    if (text === undefined) {
        throw new Error(`${name} has no stored envelope`);
    }
    return text;
}

function keysOf(name: string): PasteKeys {
    const found = keys.get(name);
    if (found === undefined) {
        throw new Error(`no keys for ${name}`);
    }
    return found;
}

function modeOf(item: PasteVector): Mode {
    return item.mode === 'key' ? MODE_KEY : item.mode === 'key_passphrase' ? MODE_KEY_PASSPHRASE : MODE_PASSPHRASE;
}

function inputOf(item: PasteVector): { content: string; title: string; syntax: string; expiresAt: number; burnAfterRead: boolean } {
    return { content: contentOf(item), title: item.input.title, syntax: item.input.syntax, expiresAt: item.input.expires_at, burnAfterRead: item.input.burn_after_read };
}

async function failure(promise: Promise<unknown>): Promise<E2eFailure> {
    try {
        await promise;
    } catch (error) {
        if (error instanceof E2eFailure) {
            return error;
        }
        throw error;
    }
    throw new Error('expected a failure');
}

function syncFailure(run: () => unknown): string {
    try {
        run();
    } catch (error) {
        return error instanceof Error ? error.message : 'unknown';
    }
    return 'none';
}

beforeAll(async () => {
    loadE2eWasm();
    for (const item of main.pastes) {
        if (item.name === 'key_max') {
            continue;
        }
        const opened = await openPaste(subtle, armoredOf(item.name), item.fragment, item.passphrase, main.now);
        if (opened.version !== 2) {
            throw new Error('v2 expected');
        }
        keys.set(item.name, opened.keys);
        const reviewable = await openPaste(subtle, armoredOf(item.name), item.fragment, item.passphrase, main.now, undefined, true);
        if (reviewable.version === 2) {
            reviewKeys.set(item.name, reviewable.keys);
        }
    }
}, 240_000);

describe('e2e v2 constants', () => {
    it('match the reference', () => {
        expect(SITE_CONTENT_MAX_BYTES).toBe(main.constants.site_content_max_bytes);
        expect(SITE_ARMOR_MAX_CHARS).toBe(main.constants.site_armor_max_chars);
        expect(COMMENT_ARMOR_MIN_CHARS).toBe(main.constants.comment_armor_min_chars);
        expect(COMMENT_ARMOR_MAX_CHARS).toBe(main.constants.comment_armor_max_chars);
        expect(PASSPHRASE_ONLY_MIN_CHARS).toBe(main.constants.argon2id.passphrase_only_min_chars);
        expect([ARGON_KEY_PASSPHRASE[0]?.m, ARGON_KEY_PASSPHRASE[0]?.t]).toEqual(main.constants.argon2id.key_passphrase_default);
        expect([ARGON_PASSPHRASE_ONLY[0]?.m, ARGON_PASSPHRASE_ONLY[0]?.t]).toEqual(main.constants.argon2id.passphrase_only_default);
    });

    it('pad bodies exactly like the reference', () => {
        for (const [content, padded] of main.sizes.body_len_from_content_len) {
            expect(body_len_for(content)).toBe(padded);
        }
    });
});

describe('e2e v2 pastes', () => {
    it('seal every positive case byte for byte and open it again', async () => {
        for (const item of main.pastes) {
            if (item.name === 'key_max') {
                continue;
            }
            const random = queue(
                item.previous === null
                    ? [fromHex(item.paste_salt_hex), ...(item.master_key === null ? [] : [decodeBase64Url(item.master_key) ?? new Uint8Array()]), fromHex(item.envelope_salt_hex), fromHex(item.nonce_prefix_hex)]
                    : [fromHex(item.envelope_salt_hex), fromHex(item.nonce_prefix_hex)],
            );
            const sealed =
                item.previous === null
                    ? await sealFirst(subtle, inputOf(item), { mode: modeOf(item), passphrase: item.passphrase, cost: item.argon2id === null ? null : { m: item.argon2id.m_kib, t: item.argon2id.t } }, random)
                    : await sealNext(subtle, inputOf(item), armoredOf(item.previous), keysOf(item.previous), random);
            expect(sealed.armored, item.name).toBe(armoredOf(item.name));
            expect(toHex(sealed.id), item.name).toBe(item.envelope_id_hex);
            expect(sealed.revision, item.name).toBe(item.revision);
            if (item.previous === null) {
                expect(`#${sealed.fragment}`, item.name).toBe(item.fragment.startsWith('#') ? item.fragment : `#${item.fragment}`);
            }
            const view = parse_envelope(dearmor(sealed.armored));
            expect(toHex(view.header()), item.name).toBe(item.intermediate.header_hex);
            expect(toHex(view.commitment()), item.name).toBe(item.intermediate.commitment_hex);
            expect(toHex(view.context()), item.name).toBe(item.intermediate.context_hex);
            expect(view.bytes().length, item.name).toBe(item.envelope_len);
            view.free();

            const opened = await openPaste(subtle, sealed.armored, item.fragment, item.passphrase, main.now);
            if (opened.version !== 2) {
                throw new Error('v2 expected');
            }
            expect(opened.paste.title, item.name).toBe(item.expected.title);
            expect(opened.paste.syntax, item.name).toBe(item.expected.syntax);
            expect(opened.paste.expiresAt, item.name).toBe(item.expected.expires_at);
            expect(opened.paste.burnAfterRead, item.name).toBe(item.expected.burn_after_read);
            expect(new TextEncoder().encode(opened.paste.content).length, item.name).toBe(item.expected.content_len);
            expect(await sha256Hex(opened.paste.content), item.name).toBe(item.expected.content_sha256_hex);
            expect(opened.paste.content, item.name).toBe(contentOf(item));
            expect(opened.paste.revision, item.name).toBe(item.revision);
            expect(toHex(opened.paste.parent), item.name).toBe(item.parent_hex);
            expect(opened.keys.base.extractable).toBe(false);
            expect(opened.keys.base.usages).toEqual(['deriveKey']);
        }
    }, 240_000);

    it('refuses the 2 MiB format maximum because the site limit applies to everything the browser seals', async () => {
        const item = paste('key_max');
        expect(contentOf(item).length).toBeGreaterThan(SITE_CONTENT_MAX_BYTES);
        const error = await failure(sealFirst(subtle, inputOf(item), { mode: MODE_KEY, passphrase: null, cost: null }, queue([fromHex(item.paste_salt_hex), decodeBase64Url(item.master_key ?? '') ?? new Uint8Array(), fromHex(item.envelope_salt_hex), fromHex(item.nonce_prefix_hex)])));
        expect(error.code).toBe('content');
        expect(error.publicClass).toBe('bad_input');
        const limit = await sealFirst(subtle, { ...inputOf(item), content: 'a'.repeat(SITE_CONTENT_MAX_BYTES) }, { mode: MODE_KEY, passphrase: null, cost: null }, freshRandom);
        expect(limit.armored.length).toBeLessThanOrEqual(SITE_ARMOR_MAX_CHARS);
    }, 60_000);
});

describe('e2e v2 comments, histories and reviews', () => {
    it('open and reseal every comment', async () => {
        for (const item of main.comments) {
            const opened = await openComment(subtle, armoredOf(item.revision), item.armored, keysOf(item.paste));
            expect(opened.text, item.name).toBe(item.expected);
            expect(toHex(opened.id), item.name).toBe(item.comment_id_hex);
            expect(toHex(opened.revisionId), item.name).toBe(item.paste_envelope_id_hex);
            const resealed = await sealComment(subtle, armoredOf(item.revision), item.input, keysOf(item.paste), queue([fromHex(item.nonce_hex)]));
            expect(resealed.armored, item.name).toBe(item.armored);
            expect(resealed.text, item.name).toBe(item.expected);
            expect(item.armored.length).toBeGreaterThanOrEqual(COMMENT_ARMOR_MIN_CHARS);
        }
    }, 60_000);

    it('pad comments exactly like the reference', async () => {
        const key = keysOf('key_unicode');
        for (const [length, padded] of main.sizes.comment_body_len_from_text_len) {
            const text = '\u{1F600}'.repeat(Math.floor(length / 4)) + 'x'.repeat(length % 4);
            expect(new TextEncoder().encode(text).length).toBe(length);
            const sealed = await sealComment(subtle, armoredOf('key_unicode'), text, key, freshRandom);
            const view = parse_envelope(dearmor(sealed.armored));
            expect(view.body_len(), String(length)).toBe(padded);
            view.free();
        }
    });

    it('verify every history and attest removed revisions', async () => {
        for (const item of main.histories) {
            const ids = await verifyHistory(
                subtle,
                item.envelopes.map((name) => (name === null ? null : armoredOf(name))),
                keysOf(item.paste),
            );
            expect(ids.length).toBe(item.envelopes.length);
            item.envelopes.forEach((name, index) => {
                const attested = item.attested?.[index] ?? null;
                const expected = name !== null ? paste(name).envelope_id_hex : attested === null ? null : paste(attested).envelope_id_hex;
                const id = ids[index];
                expect(id === null || id === undefined ? null : toHex(id), `${item.name} ${index}`).toBe(expected);
            });
        }
    });

    it('open reviews and rebuild the exact review tokens', async () => {
        for (const item of main.reviews) {
            if (item.comment !== undefined) {
                const comment = main.comments.find((entry) => entry.name === item.comment);
                if (comment === undefined) {
                    throw new Error('comment missing');
                }
                expect((await reviewComment(subtle, item.token, comment.armored)).text).toBe(item.expected);
                const reviewable = reviewKeys.get(item.paste);
                if (reviewable === undefined) {
                    throw new Error('reviewable keys missing');
                }
                expect(await commentReviewToken(subtle, armoredOf(comment.revision), comment.armored, reviewable)).toBe(item.token);
            } else {
                const opened = await reviewPaste(subtle, item.token, armoredOf(item.paste));
                expect(await sha256Hex(opened.content)).toBe(item.expected_content_sha256_hex);
                if (item.now !== undefined) {
                    const reader = await failure(openPaste(subtle, armoredOf(item.paste), paste(item.paste).fragment, null, item.now));
                    expect(reader.code, item.name).toBe('expired');
                }
                const reviewable = reviewKeys.get(item.paste);
                if (reviewable === undefined) {
                    throw new Error('reviewable keys missing');
                }
                expect(await pasteReviewToken(subtle, armoredOf(item.paste), reviewable)).toBe(item.token);
            }
        }
    });

    it('never builds a review token from keys that cannot derive bits', async () => {
        const error = await failure(pasteReviewToken(subtle, armoredOf('key_passphrase_min'), keysOf('key_passphrase_min')));
        expect(error.publicClass).toBe('failed');
    });

    it('open the v1 vectors through the v2 dispatch', async () => {
        for (const item of main.v1) {
            const opened = await openPaste(subtle, item.text, item.fragment, item.passphrase, main.now);
            expect(opened).toEqual({ version: 1, content: item.expected });
        }
        for (const item of v1Vectors.vectors) {
            const opened = await openPaste(subtle, item.envelope, item.fragment, item.passphrase, main.now);
            expect(opened, item.name).toEqual({ version: 1, content: item.plaintext });
        }
    }, 60_000);
});

describe('e2e v2 links', () => {
    it('parse every valid fragment to its secret kind and pin', () => {
        const kinds = ['none', 'v1', 'key', 'passphrase'];
        for (const item of main.links.valid) {
            const view = parse_fragment(item.fragment);
            expect(kinds[view.kind], item.fragment).toBe(item.secret ?? 'none');
            expect(view.pin().length === 0 ? null : encodeBase64Url(view.pin()), item.fragment).toBe(item.pin);
            view.free();
        }
    });

    it('refuse every invalid fragment before touching the envelope', async () => {
        for (const fragment of main.links.invalid) {
            const error = await failure(openPaste(subtle, armoredOf('key_one_byte'), fragment, null, main.now));
            expect(error.code, fragment).toBe('link');
            expect(error.publicClass, fragment).toBe('bad_link');
        }
    });
});

function baseBytes(item: NegativeVector): Uint8Array<ArrayBuffer> {
    if (item.armored !== undefined) {
        return Uint8Array.from(dearmor(item.armored));
    }
    if (item.text !== undefined) {
        return new TextEncoder().encode(item.text);
    }
    return applyOps(dearmor(armoredOf(item.base ?? '')), item.ops ?? []);
}

async function negativeCode(item: NegativeVector): Promise<string> {
    switch (item.operation) {
        case 'open': {
            const base = item.base === undefined ? null : paste(item.base);
            const text = item.text ?? armor(baseBytes(item));
            const fragment = item.fragment ?? base?.fragment ?? '';
            const passphrase = Object.hasOwn(item, 'passphrase') ? (item.passphrase ?? null) : (base?.passphrase ?? null);
            return (await failure(openPaste(subtle, text, fragment, passphrase, item.now ?? main.now))).code;
        }
        case 'validate':
            return syncFailure(() => parse_envelope(baseBytes(item)).free());
        case 'comment': {
            let text = item.armored;
            if (text === undefined) {
                const base = main.comments.find((entry) => entry.name === item.base_comment);
                text = armor(applyOps(dearmor(base?.armored ?? ''), item.ops ?? []));
            }
            const owner = item.paste ?? '';
            return (await failure(openComment(subtle, armoredOf(owner), text, keysOf(owner)))).code;
        }
        case 'history':
            return (await failure(verifyHistory(subtle, (item.envelopes ?? []).map((name) => (name === null ? null : armoredOf(name))), keysOf(item.paste ?? '')))).code;
        case 'review':
            return (await failure(reviewPaste(subtle, item.token ?? '', armoredOf(item.envelope ?? '')))).code;
        case 'review_comment': {
            const comment = main.comments.find((entry) => entry.name === item.comment);
            return (await failure(reviewComment(subtle, item.token ?? '', comment?.armored ?? ''))).code;
        }
    }
}

describe('e2e v2 negative vectors', () => {
    it('fail every case with its internal and public code', async () => {
        expect(main.negative.length).toBeGreaterThanOrEqual(106);
        for (const item of main.negative) {
            const code = await negativeCode(item);
            expect(code, item.name).toBe(item.expect.error);
            expect(isInternalCode(code) ? publicClass(code) : null, item.name).toBe(item.expect.public);
        }
    }, 240_000);

    it('never build a review token for an envelope or comment that does not open', async () => {
        let checked = 0;
        for (const item of main.negative) {
            const armored = item.armored;
            if (armored === undefined) {
                continue;
            }
            if (item.operation === 'open') {
                const owner = main.pastes.find((entry) => entry.fragment === item.fragment && entry.passphrase === (item.passphrase ?? null));
                const reviewable = owner === undefined ? undefined : reviewKeys.get(owner.name);
                if (reviewable !== undefined) {
                    expect((await failure(pasteReviewToken(subtle, armored, reviewable))).publicClass, item.name).toBe('failed');
                    checked += 1;
                }
            } else if (item.operation === 'comment') {
                const owner = item.paste ?? '';
                const reviewable = reviewKeys.get(owner);
                if (reviewable !== undefined) {
                    expect((await failure(commentReviewToken(subtle, armoredOf(owner), armored, reviewable))).publicClass, item.name).toBe('failed');
                    checked += 1;
                }
            }
        }
        expect(checked).toBeGreaterThanOrEqual(30);
    }, 240_000);
});
