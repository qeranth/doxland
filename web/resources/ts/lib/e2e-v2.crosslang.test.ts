import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { beforeAll, describe, expect, it } from 'vitest';

import { dearmor } from '../../wasm/e2e/doxland_e2e.js';
import { loadE2eWasm, queue, toHex } from '../test/vectors';
import { decodeBase64Url } from './base64url';
import { MODE_KEY, openComment, openPaste, pasteReviewToken, reviewPaste, sealComment, sealFirst, sealNext, verifyHistory, type Mode, type PasteKeys } from './e2e-v2';

interface FixtureComment {
    readonly text: string;
    readonly expected: string;
    readonly armored: string;
    readonly nonce_hex?: string;
}

interface FixtureCase {
    readonly name: string;
    readonly fragment: string;
    readonly passphrase: string | null;
    readonly m_kib: number;
    readonly t: number;
    readonly title: string;
    readonly expected_title: string;
    readonly syntax: string;
    readonly expires_at: number;
    readonly burn_after_read: boolean;
    readonly content: string;
    readonly armored: string;
    readonly review_token: string;
    readonly comments: readonly FixtureComment[] | null;
    readonly previous?: string | null;
    readonly paste_salt_hex?: string;
    readonly envelope_salt_hex?: string;
    readonly nonce_prefix_hex?: string;
    readonly envelope_id_hex?: string;
    readonly revisions?: readonly { readonly content: string; readonly armored: string }[] | null;
}

interface Fixture {
    readonly producer: string;
    readonly now: number;
    readonly cases: readonly FixtureCase[];
}

const HERE = dirname(fileURLToPath(import.meta.url));
const subtle = crypto.subtle;

function fixture(name: string): Fixture {
    return JSON.parse(readFileSync(resolve(HERE, '../../../../cli/internal/e2e/testdata', name), 'utf8')) as Fixture;
}

const go = fixture('cli-envelopes-v2.json');
const browser = fixture('browser-envelopes-v2.json');

interface Material {
    readonly mode: Mode;
    readonly pasteSalt: Uint8Array<ArrayBuffer>;
    readonly envelopeSalt: Uint8Array<ArrayBuffer>;
    readonly noncePrefix: Uint8Array<ArrayBuffer>;
    readonly id: string;
}

async function envelopeId(bytes: Uint8Array): Promise<string> {
    const label = new TextEncoder().encode('doxland-e2e-v2 id\0');
    const joined = new Uint8Array(label.length + bytes.length);
    joined.set(label);
    joined.set(bytes, label.length);
    return toHex(new Uint8Array(await subtle.digest('SHA-256', joined)));
}

async function materialOf(armored: string): Promise<Material> {
    const bytes = Uint8Array.from(dearmor(armored));
    const mode = bytes[6];
    if (mode !== 1 && mode !== 2 && mode !== 3) {
        throw new Error('mode');
    }
    return { mode, pasteSalt: bytes.slice(13, 45), envelopeSalt: bytes.slice(81, 113), noncePrefix: bytes.slice(113, 120), id: await envelopeId(bytes) };
}

function inputOf(item: FixtureCase, content = item.content): { content: string; title: string; syntax: string; expiresAt: number; burnAfterRead: boolean } {
    return { content, title: item.title, syntax: item.syntax, expiresAt: item.expires_at, burnAfterRead: item.burn_after_read };
}

function keyOf(item: FixtureCase): Uint8Array<ArrayBuffer>[] {
    const match = /^k2=([A-Za-z0-9_-]{43})$/.exec(item.fragment);
    const key = match?.[1] === undefined ? null : decodeBase64Url(match[1]);
    return key === null ? [] : [key];
}

async function opened(item: FixtureCase, now: number, reviewable = false): Promise<PasteKeys> {
    const result = await openPaste(subtle, item.armored, item.fragment, item.passphrase, now, undefined, reviewable);
    if (result.version !== 2) {
        throw new Error(`${item.name}: v2 expected`);
    }
    expect(result.paste.content, item.name).toBe(item.content);
    expect(result.paste.title, item.name).toBe(item.expected_title);
    expect(result.paste.syntax, item.name).toBe(item.syntax);
    expect(result.paste.expiresAt, item.name).toBe(item.expires_at);
    expect(result.paste.burnAfterRead, item.name).toBe(item.burn_after_read);
    return result.keys;
}

async function checkComments(item: FixtureCase, keys: PasteKeys, revisionId: string): Promise<void> {
    for (const comment of item.comments ?? []) {
        const bytes = Uint8Array.from(dearmor(comment.armored));
        const nonce = bytes.slice(38, 50);
        if (comment.nonce_hex !== undefined) {
            expect(toHex(nonce), item.name).toBe(comment.nonce_hex);
        }
        const read = await openComment(subtle, item.armored, comment.armored, keys);
        expect(read.text, item.name).toBe(comment.expected);
        expect(toHex(read.revisionId), item.name).toBe(revisionId);
        const again = await sealComment(subtle, item.armored, comment.text, keys, queue([nonce]));
        expect(again.armored, `${item.name}: comment resealed byte for byte`).toBe(comment.armored);
    }
}

async function checkReview(item: FixtureCase, now: number): Promise<void> {
    const reviewed = await reviewPaste(subtle, item.review_token, item.armored);
    expect(reviewed.content, item.name).toBe(item.content);
    expect(await pasteReviewToken(subtle, item.armored, await opened(item, now, true)), `${item.name}: review token rebuilt`).toBe(item.review_token);
}

async function resealFirst(item: FixtureCase, material: Material): Promise<string> {
    const cost = material.mode === MODE_KEY ? null : { m: item.m_kib, t: item.t };
    const random = queue([material.pasteSalt, ...keyOf(item), material.envelopeSalt, material.noncePrefix]);
    const sealed = await sealFirst(subtle, inputOf(item), { mode: material.mode, passphrase: item.passphrase, cost }, random);
    expect(sealed.fragment, item.name).toBe(item.fragment);
    return sealed.armored;
}

beforeAll(() => {
    loadE2eWasm();
});

describe('envelopes sealed by the Go client', () => {
    it('open, reseal byte for byte, and carry the same comments and review tokens in TypeScript', async () => {
        expect(go.producer).toBe('go');
        expect(go.cases.length).toBeGreaterThanOrEqual(5);
        const keys = new Map<string, PasteKeys>();
        const armored = new Map<string, string>();
        for (const item of go.cases) {
            const material = await materialOf(item.armored);
            expect(toHex(material.pasteSalt), item.name).toBe(item.paste_salt_hex);
            expect(toHex(material.envelopeSalt), item.name).toBe(item.envelope_salt_hex);
            expect(toHex(material.noncePrefix), item.name).toBe(item.nonce_prefix_hex);
            expect(material.id, item.name).toBe(item.envelope_id_hex);
            const own = await opened(item, go.now);
            const previous = item.previous ?? null;
            let again: string;
            if (previous === null) {
                again = await resealFirst(item, material);
            } else {
                const base = keys.get(previous);
                const prior = armored.get(previous);
                if (base === undefined || prior === undefined) {
                    throw new Error(`${item.name}: previous case missing`);
                }
                again = (await sealNext(subtle, inputOf(item), prior, base, queue([material.envelopeSalt, material.noncePrefix]))).armored;
                const ids = await verifyHistory(subtle, [prior, item.armored], base);
                expect(ids.map((id) => (id === null ? null : toHex(id))), item.name).toEqual([await envelopeId(dearmor(prior)), material.id]);
            }
            expect(again, `${item.name}: TypeScript reseals the Go envelope byte for byte`).toBe(item.armored);
            await checkComments(item, own, material.id);
            await checkReview(item, go.now);
            keys.set(item.name, own);
            armored.set(item.name, item.armored);
        }
    }, 240_000);
});

describe('envelopes sealed by the browser client', () => {
    it('stay byte for byte what this client seals, for every revision, comment and review token', async () => {
        expect(browser.producer).toBe('typescript');
        expect(browser.cases.length).toBeGreaterThanOrEqual(4);
        for (const item of browser.cases) {
            const material = await materialOf(item.armored);
            const keys = await opened(item, browser.now);
            expect(await resealFirst(item, material), item.name).toBe(item.armored);
            const chain = [item.armored];
            for (const [index, revision] of (item.revisions ?? []).entries()) {
                const next = await materialOf(revision.armored);
                const sealed = await sealNext(subtle, inputOf(item, revision.content), chain[chain.length - 1] ?? '', keys, queue([next.envelopeSalt, next.noncePrefix]));
                expect(sealed.armored, `${item.name}: revision ${index + 1}`).toBe(revision.armored);
                expect(sealed.revision, item.name).toBe(index + 1);
                chain.push(sealed.armored);
            }
            const ids = await verifyHistory(subtle, chain, keys);
            expect(ids.length, item.name).toBe(chain.length);
            expect(toHex(ids[0] ?? new Uint8Array()), item.name).toBe(material.id);
            await checkComments(item, keys, material.id);
            await checkReview(item, browser.now);
        }
    }, 240_000);
});
