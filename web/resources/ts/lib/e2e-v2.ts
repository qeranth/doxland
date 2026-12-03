import {
    armor,
    check_paste_link,
    comment_plan,
    create_argon2id,
    ct_eq,
    dearmor,
    derive_argon2id,
    normalize_passphrase,
    parse_body,
    parse_comment_text,
    parse_envelope,
    parse_fragment,
    parse_meta,
    parse_review_token,
    parse_title,
    paste_context,
    PasteDraft,
    review_token,
    seal_first,
    seal_next,
    type EnvelopeView,
    type FragmentView,
    type SealPlan,
} from '../../wasm/e2e/doxland_e2e.js';
import { encodeBase64Url } from './base64url';
import { E2eFailure, fail, failureOf, type InternalCode } from './e2e-codes';
import { isV1, needsPassphrase, openV1, parseV1 } from './e2e';

export { SITE_ARMOR_MAX_CHARS, SITE_CONTENT_MAX_BYTES } from './e2e-size';

export const MODE_KEY = 1;
export const MODE_KEY_PASSPHRASE = 2;
export const MODE_PASSPHRASE = 3;
export type Mode = typeof MODE_KEY | typeof MODE_KEY_PASSPHRASE | typeof MODE_PASSPHRASE;

export const KIND_PASTE = 1;
export const KIND_COMMENT = 2;

export const KEY_LEN = 32;
export const SALT_LEN = 32;
export const NONCE_PREFIX_LEN = 7;
export const NONCE_LEN = 12;
export const ARMOR_MAX_CHARS = 2_797_931;
export const COMMENT_ARMOR_MIN_CHARS = 491;
export const COMMENT_ARMOR_MAX_CHARS = 11_072;
export const PASSPHRASE_MAX_INPUT_BYTES = 4096;
export const PASSPHRASE_ONLY_MIN_CHARS = 12;
export const EXPIRES_AT_MAX = 253_402_300_799;
export const MAX_HEADER_REVISION = 99;

export interface ArgonCost {
    readonly m: number;
    readonly t: number;
}

export const ARGON_KEY_PASSPHRASE: readonly ArgonCost[] = [
    { m: 65_536, t: 3 },
    { m: 262_144, t: 3 },
    { m: 1_048_576, t: 4 },
];
export const ARGON_PASSPHRASE_ONLY: readonly ArgonCost[] = [
    { m: 262_144, t: 3 },
    { m: 524_288, t: 4 },
    { m: 1_048_576, t: 4 },
];

export type Phase = 'kdf' | 'verify' | 'decrypt' | 'encrypt' | 'check' | 'comments' | 'history';

export interface ProgressInfo {
    readonly phase: Phase;
    readonly done: number;
    readonly total: number;
    readonly memory: number;
    readonly passes: number;
}

export type Progress = (info: ProgressInfo) => void;

export interface Random {
    (length: number): Uint8Array<ArrayBuffer>;
}

export interface PasteKeys {
    readonly base: CryptoKey;
    readonly salt: Uint8Array<ArrayBuffer>;
    readonly context: Uint8Array<ArrayBuffer>;
}

export interface OpenedPaste {
    readonly content: string;
    readonly title: string;
    readonly titleRecord: Uint8Array<ArrayBuffer>;
    readonly syntax: string;
    readonly expiresAt: number;
    readonly burnAfterRead: boolean;
    readonly revision: number;
    readonly mode: Mode;
    readonly id: Uint8Array<ArrayBuffer>;
    readonly parent: Uint8Array<ArrayBuffer>;
}

export type OpenResult = { readonly version: 1; readonly content: string } | { readonly version: 2; readonly paste: OpenedPaste; readonly keys: PasteKeys };

export interface SealInput {
    readonly content: string;
    readonly title: string;
    readonly syntax: string;
    readonly expiresAt: number;
    readonly burnAfterRead: boolean;
}

export interface NewSecret {
    readonly mode: Mode;
    readonly passphrase: string | null;
    readonly cost: ArgonCost | null;
}

export interface Sealed {
    readonly armored: string;
    readonly id: Uint8Array<ArrayBuffer>;
    readonly revision: number;
    readonly fragment: string;
    readonly keys: PasteKeys;
    readonly entry: string | null;
    readonly titleRecord: string;
}

export interface CreatedSecret {
    readonly mode: Mode;
    readonly key: Uint8Array | null;
    readonly argon: Uint8Array | null;
    readonly anchor: Uint8Array | null;
    readonly revision: number;
    readonly titleRecord: Uint8Array;
    readonly root: Uint8Array<ArrayBuffer>;
}

export type EntryMaker = (secret: CreatedSecret) => Promise<string | null>;

export interface EntryIkm {
    readonly mode: number;
    readonly anchor: Uint8Array;
    ikm(): Uint8Array;
}

export interface OpenedComment {
    readonly id: Uint8Array<ArrayBuffer>;
    readonly revisionId: Uint8Array<ArrayBuffer>;
    readonly text: string;
}

export type CommentOutcome = { readonly status: 'ok'; readonly comment: OpenedComment } | { readonly status: 'failed' } | { readonly status: 'unbound' } | { readonly status: 'duplicate' };

export type HistoryIds = readonly (Uint8Array<ArrayBuffer> | null)[];

interface ReadKeys {
    readonly title: CryptoKey;
    readonly meta: CryptoKey;
    readonly content: CryptoKey;
}

interface Freeable {
    free(): void;
}

const NO_PROGRESS: Progress = () => undefined;

export function owned(view: Uint8Array): Uint8Array<ArrayBuffer> {
    return view.buffer instanceof ArrayBuffer ? new Uint8Array(view.buffer, view.byteOffset, view.byteLength) : Uint8Array.from(view);
}

function release(...items: (Freeable | null | undefined)[]): void {
    for (const item of items) {
        item?.free();
    }
}

function wipe(...buffers: (Uint8Array | null | undefined)[]): void {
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

function concat(parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
    let offset = 0;
    for (const part of parts) {
        out.set(part, offset);
        offset += part.length;
    }
    return out;
}

function equalBytes(a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && ct_eq(a, b);
}

export function freshRandom(length: number): Uint8Array<ArrayBuffer> {
    const out = crypto.getRandomValues(new Uint8Array(length));
    if (out.every((byte) => byte === 0)) {
        fail('entropy');
    }
    return out;
}

function checkedRandom(random: Random, length: number): Uint8Array<ArrayBuffer> {
    const out = random(length);
    if (out.length !== length || out.every((byte) => byte === 0)) {
        wipe(out);
        fail('entropy');
    }
    return out;
}

function costOf(view: EnvelopeView): ArgonCost {
    return { m: view.argon_m_kib(), t: view.argon_t() };
}

function modeOf(byte: number): Mode {
    if (byte === MODE_KEY || byte === MODE_KEY_PASSPHRASE || byte === MODE_PASSPHRASE) {
        return byte;
    }
    fail('mode');
}

function pasteView(bytes: Uint8Array): EnvelopeView {
    const view = wasm(() => parse_envelope(bytes), 'field');
    if (view.kind !== KIND_PASTE) {
        release(view);
        fail('kind');
    }
    return view;
}

export function parseArmoredPaste(text: string): EnvelopeView {
    if (text.length > ARMOR_MAX_CHARS) {
        fail('too_large');
    }
    return pasteView(wasm(() => dearmor(text), 'encoding'));
}

function commentView(text: string): EnvelopeView {
    if (text.length > ARMOR_MAX_CHARS) {
        fail('too_large');
    }
    const bytes = wasm(() => dearmor(text), 'encoding');
    const view = wasm(() => parse_envelope(bytes), 'field');
    if (view.kind !== KIND_COMMENT) {
        release(view);
        fail('kind');
    }
    return view;
}

function normalized(passphrase: string, mode: Mode, creating: boolean): Uint8Array<ArrayBuffer> {
    if (passphrase.length > PASSPHRASE_MAX_INPUT_BYTES) {
        fail('passphrase');
    }
    return owned(wasm(() => normalize_passphrase(passphrase, mode, creating), 'passphrase'));
}

async function importBase(subtle: SubtleCrypto, ikm: Uint8Array<ArrayBuffer>, reviewable: boolean): Promise<CryptoKey> {
    try {
        return await subtle.importKey('raw', ikm, 'HKDF', false, reviewable ? ['deriveKey', 'deriveBits'] : ['deriveKey']);
    } finally {
        wipe(ikm);
    }
}

function stretch(run: () => Uint8Array, cost: ArgonCost, progress: Progress): Uint8Array<ArrayBuffer> {
    progress({ phase: 'kdf', done: 0, total: 1, memory: cost.m, passes: cost.t });
    const out = owned(wasm(run, 'memory'));
    progress({ phase: 'kdf', done: 1, total: 1, memory: cost.m, passes: cost.t });
    return out;
}

async function deriveForView(subtle: SubtleCrypto, view: EnvelopeView, fragment: FragmentView, passphrase: string | null, reviewable: boolean, progress: Progress): Promise<PasteKeys> {
    const mode = modeOf(view.mode());
    const salt = owned(view.paste_salt());
    const context = owned(view.context());
    let ikm: Uint8Array<ArrayBuffer>;
    if (mode === MODE_KEY) {
        ikm = owned(fragment.key());
    } else {
        const pass = normalized(passphrase ?? '', mode, false);
        let stretched: Uint8Array<ArrayBuffer>;
        try {
            stretched = stretch(() => derive_argon2id(pass, view), costOf(view), progress);
        } finally {
            wipe(pass);
        }
        if (mode === MODE_KEY_PASSPHRASE) {
            const key = owned(fragment.key());
            ikm = concat([key, stretched]);
            wipe(key, stretched);
        } else {
            ikm = stretched;
        }
    }
    return { base: await importBase(subtle, ikm, reviewable), salt, context };
}

function hkdf(salt: Uint8Array<ArrayBuffer>, info: Uint8Array): HkdfParams {
    return { name: 'HKDF', hash: 'SHA-256', salt, info: owned(info) };
}

async function hmacKey(subtle: SubtleCrypto, keys: PasteKeys, info: Uint8Array): Promise<CryptoKey> {
    return subtle.deriveKey(hkdf(keys.salt, info), keys.base, { name: 'HMAC', hash: 'SHA-256', length: 256 }, false, ['sign']);
}

async function aesKey(subtle: SubtleCrypto, keys: PasteKeys, info: Uint8Array, usages: KeyUsage[]): Promise<CryptoKey> {
    return subtle.deriveKey(hkdf(keys.salt, info), keys.base, { name: 'AES-GCM', length: 256 }, false, usages);
}

async function verifyCommitment(subtle: SubtleCrypto, key: CryptoKey, message: Uint8Array, commitment: Uint8Array): Promise<void> {
    const tag = new Uint8Array(await subtle.sign('HMAC', key, owned(message)));
    const ok = equalBytes(tag, commitment);
    wipe(tag);
    if (!ok) {
        fail('decrypt');
    }
}

async function authenticate(subtle: SubtleCrypto, view: EnvelopeView, keys: PasteKeys): Promise<void> {
    if (!equalBytes(owned(view.context()), keys.context)) {
        fail('decrypt');
    }
    try {
        await verifyCommitment(subtle, await hmacKey(subtle, keys, view.info('commit')), view.commit_message(), view.commitment());
    } catch (error) {
        throw failureOf(error, 'decrypt');
    }
}

async function readKeys(subtle: SubtleCrypto, view: EnvelopeView, keys: PasteKeys): Promise<ReadKeys> {
    return {
        title: await aesKey(subtle, keys, view.info('title'), ['decrypt']),
        meta: await aesKey(subtle, keys, view.info('meta'), ['decrypt']),
        content: await aesKey(subtle, keys, view.info('content'), ['decrypt']),
    };
}

async function aeadOpen(subtle: SubtleCrypto, key: CryptoKey, nonce: Uint8Array, aad: Uint8Array, data: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    return new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: owned(nonce), additionalData: owned(aad), tagLength: 128 }, key, owned(data)));
}

async function aeadSeal(subtle: SubtleCrypto, key: CryptoKey, nonce: Uint8Array, aad: Uint8Array, data: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    return new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: owned(nonce), additionalData: owned(aad), tagLength: 128 }, key, owned(data)));
}

interface Records {
    readonly content: string;
    readonly title: string;
    readonly titleRecord: Uint8Array<ArrayBuffer>;
    readonly syntax: string;
    readonly expiresAt: number;
    readonly burnAfterRead: boolean;
}

async function readRecords(subtle: SubtleCrypto, view: EnvelopeView, keys: ReadKeys, now: number | null, progress: Progress): Promise<Records> {
    let records: Records;
    let expired = false;
    try {
        const metaPlain = await aeadOpen(subtle, keys.meta, view.meta_nonce(), view.meta_aad(), view.meta());
        const meta = parse_meta(metaPlain, view);
        wipe(metaPlain);
        try {
            const titlePlain = await aeadOpen(subtle, keys.title, view.title_nonce(), view.title_aad(), view.title());
            const title = parse_title(titlePlain);
            const titleRecord = Uint8Array.from(titlePlain);
            wipe(titlePlain);
            const count = view.chunk_count();
            const body = new Uint8Array(view.body_len());
            let offset = 0;
            try {
                for (let index = 0; index < count; index += 1) {
                    progress({ phase: 'decrypt', done: index, total: count, memory: 0, passes: 0 });
                    const chunk = await aeadOpen(subtle, keys.content, view.chunk_nonce(index), view.chunk_aad(index), view.chunk(index));
                    if (offset + chunk.length > body.length) {
                        wipe(chunk);
                        fail('decrypt');
                    }
                    body.set(chunk, offset);
                    offset += chunk.length;
                    wipe(chunk);
                }
                if (offset !== body.length) {
                    fail('decrypt');
                }
                progress({ phase: 'decrypt', done: count, total: count, memory: 0, passes: 0 });
                records = {
                    content: parse_body(body, meta.content_len),
                    title,
                    titleRecord,
                    syntax: meta.syntax(),
                    expiresAt: Number(meta.expires_at),
                    burnAfterRead: meta.burn_after_read,
                };
            } finally {
                wipe(body);
            }
            expired = now !== null && meta.expired(BigInt(Math.max(0, Math.floor(now))));
        } finally {
            release(meta);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    }
    if (expired) {
        fail('expired');
    }
    return records;
}

function openedFrom(view: EnvelopeView, records: Records): OpenedPaste {
    return {
        ...records,
        revision: view.revision(),
        mode: modeOf(view.mode()),
        id: owned(view.id),
        parent: owned(view.parent()),
    };
}

function fragmentOf(text: string): FragmentView {
    if (text.length > 8192 * 3) {
        fail('link');
    }
    return wasm(() => parse_fragment(text), 'link');
}

function passphraseOrNull(passphrase: string | null): string | null {
    return passphrase === null || passphrase === '' ? null : passphrase;
}

async function openLegacy(subtle: SubtleCrypto, text: string, fragment: FragmentView, passphrase: string | null): Promise<OpenResult> {
    if (fragment.kind === 0) {
        fail('key_missing');
    }
    if (fragment.kind !== 1) {
        fail('decrypt');
    }
    const envelope = parseV1(text);
    const pass = passphrase === null || !needsPassphrase(envelope) ? null : normalized(passphrase, MODE_KEY_PASSPHRASE, false);
    const key = owned(fragment.key());
    try {
        return { version: 1, content: await openV1(subtle, envelope, key, pass) };
    } finally {
        wipe(key, pass);
    }
}

export async function openPaste(subtle: SubtleCrypto, text: string, fragmentText: string, passphraseText: string | null, now: number, progress: Progress = NO_PROGRESS, reviewable = false): Promise<OpenResult> {
    const passphrase = passphraseOrNull(passphraseText);
    const fragment = fragmentOf(fragmentText);
    try {
        if (isV1(text)) {
            return await openLegacy(subtle, text, fragment, passphrase);
        }
        const view = parseArmoredPaste(text);
        try {
            wasm(() => {
                check_paste_link(view, fragment, passphrase !== null);
            }, 'decrypt');
            const keys = await deriveForView(subtle, view, fragment, passphrase, reviewable, progress);
            progress({ phase: 'verify', done: 0, total: 1, memory: 0, passes: 0 });
            await authenticate(subtle, view, keys);
            const records = await readRecords(subtle, view, await readKeys(subtle, view, keys), now, progress);
            return { version: 2, paste: openedFrom(view, records), keys };
        } finally {
            release(view);
        }
    } finally {
        release(fragment);
    }
}

export async function openWithKeys(subtle: SubtleCrypto, text: string, keys: PasteKeys, now: number, progress: Progress = NO_PROGRESS): Promise<OpenedPaste> {
    const view = parseArmoredPaste(text);
    try {
        await authenticate(subtle, view, keys);
        return openedFrom(view, await readRecords(subtle, view, await readKeys(subtle, view, keys), now, progress));
    } finally {
        release(view);
    }
}

function draftOf(input: SealInput): PasteDraft {
    if (!Number.isSafeInteger(input.expiresAt) || input.expiresAt < 0 || input.expiresAt > EXPIRES_AT_MAX) {
        fail('expiry');
    }
    return wasm(() => new PasteDraft(input.content, input.title, input.syntax, BigInt(input.expiresAt), input.burnAfterRead), 'content');
}

async function encryptPlan(subtle: SubtleCrypto, plan: SealPlan, keys: PasteKeys, progress: Progress): Promise<Uint8Array<ArrayBuffer>> {
    const commitKey = await hmacKey(subtle, keys, plan.info('commit'));
    const commitment = new Uint8Array(await subtle.sign('HMAC', commitKey, owned(plan.commit_message())));
    const titleRecord = owned(plan.title_record());
    const metaRecord = owned(plan.meta_record());
    try {
        const title = await aeadSeal(subtle, await aesKey(subtle, keys, plan.info('title'), ['encrypt']), plan.title_nonce(), plan.title_aad(), titleRecord);
        const meta = await aeadSeal(subtle, await aesKey(subtle, keys, plan.info('meta'), ['encrypt']), plan.meta_nonce(), plan.meta_aad(), metaRecord);
        const contentKey = await aesKey(subtle, keys, plan.info('content'), ['encrypt']);
        const count = plan.chunk_count();
        const chunks: Uint8Array[] = [];
        for (let index = 0; index < count; index += 1) {
            progress({ phase: 'encrypt', done: index, total: count, memory: 0, passes: 0 });
            const plain = owned(plan.chunk(index));
            chunks.push(await aeadSeal(subtle, contentKey, plan.chunk_nonce(index), plan.chunk_aad(index), plain));
            wipe(plain);
        }
        progress({ phase: 'encrypt', done: count, total: count, memory: 0, passes: 0 });
        return owned(plan.assemble(commitment, title, meta, concat(chunks)));
    } finally {
        wipe(titleRecord, metaRecord);
    }
}

async function selfCheck(subtle: SubtleCrypto, envelope: Uint8Array<ArrayBuffer>, plan: SealPlan, input: SealInput, keys: PasteKeys, progress: Progress): Promise<EnvelopeView> {
    progress({ phase: 'check', done: 0, total: 1, memory: 0, passes: 0 });
    const expectedTitle = wasm(() => parse_title(plan.title_record()), 'title');
    const view = pasteView(envelope);
    try {
        await authenticate(subtle, view, keys);
        const records = await readRecords(subtle, view, await readKeys(subtle, view, keys), null, NO_PROGRESS);
        const same =
            records.content === input.content &&
            records.title === expectedTitle &&
            records.syntax === input.syntax &&
            records.expiresAt === input.expiresAt &&
            records.burnAfterRead === input.burnAfterRead &&
            equalBytes(owned(view.header()), owned(plan.header()));
        if (!same) {
            fail('decrypt');
        }
        return view;
    } catch (error) {
        release(view);
        throw failureOf(error, 'decrypt');
    }
}

function keyFragment(key: Uint8Array): string {
    return `k2=${encodeBase64Url(key)}`;
}

export async function sealFirst(subtle: SubtleCrypto, input: SealInput, secret: NewSecret, random: Random, progress: Progress = NO_PROGRESS, makeEntry: EntryMaker | null = null): Promise<Sealed> {
    const draft = draftOf(input);
    const passphrase = passphraseOrNull(secret.passphrase);
    let plan: SealPlan | null = null;
    let key: Uint8Array<ArrayBuffer> | null = null;
    let argon: Uint8Array<ArrayBuffer> | null = null;
    try {
        if ((secret.mode === MODE_KEY) !== (passphrase === null)) {
            fail('passphrase');
        }
        if ((secret.mode === MODE_KEY) !== (secret.cost === null)) {
            fail('params');
        }
        const pass = passphrase === null ? null : normalized(passphrase, secret.mode, true);
        const cost = secret.cost ?? { m: 0, t: 0 };
        let context: Uint8Array<ArrayBuffer>;
        try {
            const pasteSalt = checkedRandom(random, SALT_LEN);
            context = owned(wasm(() => paste_context(secret.mode, cost.m, cost.t, pasteSalt), 'params'));
            key = secret.mode === MODE_PASSPHRASE ? null : checkedRandom(random, KEY_LEN);
            let ikm: Uint8Array<ArrayBuffer>;
            if (pass === null) {
                ikm = Uint8Array.from(key ?? fail('passphrase'));
            } else {
                const stretched = stretch(() => create_argon2id(pass, context), cost, progress);
                argon = makeEntry === null ? null : Uint8Array.from(stretched);
                ikm = key === null ? stretched : concat([key, stretched]);
                if (key !== null) {
                    wipe(stretched);
                }
            }
            const keys: PasteKeys = { base: await importBase(subtle, ikm, false), salt: owned(context.slice(13, 45)), context };
            const envelopeSalt = checkedRandom(random, SALT_LEN);
            const noncePrefix = checkedRandom(random, NONCE_PREFIX_LEN);
            plan = wasm(() => seal_first(draft, context, envelopeSalt, noncePrefix), 'content');
            const envelope = await encryptPlan(subtle, plan, keys, progress);
            const view = await selfCheck(subtle, envelope, plan, input, keys, progress);
            try {
                const root = owned(view.id);
                let entry: string | null = null;
                if (makeEntry !== null) {
                    const titleRecord = owned(plan.title_record());
                    try {
                        entry = await makeEntry({
                            mode: secret.mode,
                            key: secret.mode === MODE_PASSPHRASE ? null : key,
                            argon: secret.mode === MODE_KEY ? null : argon,
                            anchor: secret.mode === MODE_PASSPHRASE ? owned(view.anchor()) : null,
                            revision: 0,
                            titleRecord,
                            root,
                        });
                    } finally {
                        wipe(titleRecord);
                    }
                }
                return {
                    armored: armor(envelope),
                    id: root,
                    revision: 0,
                    fragment: key === null ? `p2=${encodeBase64Url(owned(view.anchor()))}` : keyFragment(key),
                    keys,
                    entry,
                    titleRecord: encodeBase64Url(owned(plan.title_record())),
                };
            } finally {
                release(view);
            }
        } finally {
            wipe(pass);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        wipe(key, argon);
        release(plan, draft);
    }
}

export async function openWithEntry(subtle: SubtleCrypto, text: string, entry: EntryIkm, now: number, progress: Progress = NO_PROGRESS): Promise<OpenResult> {
    const view = parseArmoredPaste(text);
    try {
        if (entry.mode !== view.mode()) {
            fail('decrypt');
        }
        if (entry.mode === MODE_PASSPHRASE && !equalBytes(owned(entry.anchor), owned(view.paste_salt()).slice(0, 16))) {
            fail('decrypt');
        }
        const keys: PasteKeys = { base: await importBase(subtle, owned(entry.ikm()), false), salt: owned(view.paste_salt()), context: owned(view.context()) };
        progress({ phase: 'verify', done: 0, total: 1, memory: 0, passes: 0 });
        await authenticate(subtle, view, keys);
        const records = await readRecords(subtle, view, await readKeys(subtle, view, keys), now, progress);
        return { version: 2, paste: openedFrom(view, records), keys };
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        release(view);
    }
}

export async function sealNext(subtle: SubtleCrypto, input: SealInput, previous: string, keys: PasteKeys, random: Random, progress: Progress = NO_PROGRESS): Promise<Sealed> {
    const draft = draftOf(input);
    let plan: SealPlan | null = null;
    let prior: EnvelopeView | null = null;
    try {
        prior = parseArmoredPaste(previous);
        await authenticate(subtle, prior, keys);
        const envelopeSalt = checkedRandom(random, SALT_LEN);
        const noncePrefix = checkedRandom(random, NONCE_PREFIX_LEN);
        const base = prior;
        plan = wasm(() => seal_next(draft, base, envelopeSalt, noncePrefix), 'content');
        const envelope = await encryptPlan(subtle, plan, keys, progress);
        const view = await selfCheck(subtle, envelope, plan, input, keys, progress);
        try {
            if (view.revision() !== prior.revision() + 1 || !equalBytes(owned(view.parent()), owned(prior.id))) {
                fail('history');
            }
            return { armored: armor(envelope), id: owned(view.id), revision: view.revision(), fragment: '', keys, entry: null, titleRecord: encodeBase64Url(owned(plan.title_record())) };
        } finally {
            release(view);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        release(plan, prior, draft);
    }
}

export async function verifyHistory(subtle: SubtleCrypto, entries: readonly (string | null)[], keys: PasteKeys, progress: Progress = NO_PROGRESS): Promise<HistoryIds> {
    if (entries.length === 0 || entries[entries.length - 1] === null || entries.length > MAX_HEADER_REVISION + 1) {
        fail('history');
    }
    const ids: (Uint8Array<ArrayBuffer> | null)[] = [];
    let previous: Uint8Array<ArrayBuffer> | null = null;
    for (const [index, entry] of entries.entries()) {
        progress({ phase: 'history', done: index, total: entries.length, memory: 0, passes: 0 });
        if (entry === null) {
            ids.push(null);
            previous = null;
            continue;
        }
        const view = parseArmoredPaste(entry);
        try {
            await authenticate(subtle, view, keys);
            const parent = owned(view.parent());
            if (view.revision() !== index || (previous !== null && !equalBytes(previous, parent))) {
                fail('history');
            }
            if (index > 0 && ids[index - 1] === null) {
                ids[index - 1] = parent;
            }
            previous = owned(view.id);
            ids.push(previous);
        } finally {
            release(view);
        }
    }
    progress({ phase: 'history', done: entries.length, total: entries.length, memory: 0, passes: 0 });
    return ids;
}

interface CommentKeys {
    readonly text: CryptoKey;
    readonly commit: CryptoKey;
}

async function commentKeys(subtle: SubtleCrypto, keys: PasteKeys, info: (label: string) => Uint8Array, usages: KeyUsage[]): Promise<CommentKeys> {
    return {
        text: await aesKey(subtle, keys, info('comment'), usages),
        commit: await hmacKey(subtle, keys, info('comment-commit')),
    };
}

async function commentKeysFor(subtle: SubtleCrypto, keys: PasteKeys, anchorText: string, usages: KeyUsage[]): Promise<CommentKeys> {
    const view = parseArmoredPaste(anchorText);
    try {
        if (!equalBytes(owned(view.context()), keys.context)) {
            fail('decrypt');
        }
        return await commentKeys(subtle, keys, (label) => view.info(label), usages);
    } finally {
        release(view);
    }
}

async function openCommentWith(subtle: SubtleCrypto, text: string, keys: CommentKeys): Promise<OpenedComment> {
    const view = commentView(text);
    try {
        await verifyCommitment(subtle, keys.commit, view.commit_message(), view.commitment());
        const record = await aeadOpen(subtle, keys.text, view.nonce(), view.text_aad(), view.text());
        try {
            return { id: owned(view.id), revisionId: owned(view.paste_envelope_id()), text: parse_comment_text(record) };
        } finally {
            wipe(record);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        release(view);
    }
}

export async function openComments(subtle: SubtleCrypto, pasteText: string, comments: readonly string[], keys: PasteKeys, accepted: HistoryIds, progress: Progress = NO_PROGRESS): Promise<CommentOutcome[]> {
    if (comments.length === 0) {
        return [];
    }
    const ckeys = await commentKeysFor(subtle, keys, pasteText, ['decrypt']);
    const allowed = accepted.filter((id): id is Uint8Array<ArrayBuffer> => id !== null);
    const seen: Uint8Array[] = [];
    const out: CommentOutcome[] = [];
    for (const [index, text] of comments.entries()) {
        progress({ phase: 'comments', done: index, total: comments.length, memory: 0, passes: 0 });
        let comment: OpenedComment;
        try {
            comment = await openCommentWith(subtle, text, ckeys);
        } catch (error) {
            if (!(error instanceof E2eFailure)) {
                throw error;
            }
            out.push({ status: 'failed' });
            continue;
        }
        if (!allowed.some((id) => equalBytes(id, comment.revisionId))) {
            out.push({ status: 'unbound' });
        } else if (seen.some((id) => equalBytes(id, comment.id))) {
            out.push({ status: 'duplicate' });
        } else {
            seen.push(comment.id);
            out.push({ status: 'ok', comment });
        }
    }
    progress({ phase: 'comments', done: comments.length, total: comments.length, memory: 0, passes: 0 });
    return out;
}

export async function openComment(subtle: SubtleCrypto, pasteText: string, comment: string, keys: PasteKeys): Promise<OpenedComment> {
    return openCommentWith(subtle, comment, await commentKeysFor(subtle, keys, pasteText, ['decrypt']));
}

export async function sealComment(subtle: SubtleCrypto, pasteText: string, text: string, keys: PasteKeys, random: Random): Promise<{ readonly armored: string; readonly text: string }> {
    const view = parseArmoredPaste(pasteText);
    try {
        await authenticate(subtle, view, keys);
        const ckeys = await commentKeys(subtle, keys, (label) => view.info(label), ['encrypt', 'decrypt']);
        const nonce = checkedRandom(random, NONCE_LEN);
        const plan = wasm(() => comment_plan(view, text, nonce), 'comment');
        try {
            const record = owned(plan.record());
            const expected = wasm(() => parse_comment_text(record), 'comment');
            const commitment = new Uint8Array(await subtle.sign('HMAC', ckeys.commit, owned(plan.commit_message())));
            const ciphertext = await aeadSeal(subtle, ckeys.text, plan.nonce(), plan.aad(), record);
            wipe(record);
            const armored = armor(plan.assemble(commitment, ciphertext));
            const reopened = await openCommentWith(subtle, armored, ckeys);
            if (reopened.text !== expected || !equalBytes(reopened.revisionId, owned(view.id))) {
                fail('decrypt');
            }
            return { armored, text: expected };
        } finally {
            release(plan);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        release(view);
    }
}

async function bits(subtle: SubtleCrypto, keys: PasteKeys, info: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    return new Uint8Array(await subtle.deriveBits(hkdf(keys.salt, info), keys.base, KEY_LEN * 8));
}

export async function pasteReviewToken(subtle: SubtleCrypto, text: string, keys: PasteKeys): Promise<string> {
    const view = parseArmoredPaste(text);
    const material: Uint8Array<ArrayBuffer>[] = [];
    try {
        await authenticate(subtle, view, keys);
        await readRecords(subtle, view, await readKeys(subtle, view, keys), null, NO_PROGRESS);
        for (const label of ['title', 'meta', 'content']) {
            material.push(await bits(subtle, keys, view.info(label)));
        }
        const joined = concat(material);
        try {
            return wasm(() => review_token(view, joined), 'link');
        } finally {
            wipe(joined);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        wipe(...material);
        release(view);
    }
}

export async function commentReviewToken(subtle: SubtleCrypto, pasteText: string, comment: string, keys: PasteKeys): Promise<string> {
    const anchor = parseArmoredPaste(pasteText);
    let material: Uint8Array<ArrayBuffer> | null = null;
    try {
        await authenticate(subtle, anchor, keys);
        await openCommentWith(subtle, comment, await commentKeys(subtle, keys, (label) => anchor.info(label), ['decrypt']));
        material = await bits(subtle, keys, anchor.info('comment'));
        const view = commentView(comment);
        try {
            const keyBytes = material;
            return wasm(() => review_token(view, keyBytes), 'link');
        } finally {
            release(view);
        }
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        wipe(material);
        release(anchor);
    }
}

async function importReadKey(subtle: SubtleCrypto, raw: Uint8Array): Promise<CryptoKey> {
    const bytes = owned(raw);
    try {
        return await subtle.importKey('raw', bytes, { name: 'AES-GCM', length: 256 }, false, ['decrypt']);
    } finally {
        wipe(bytes);
    }
}

export async function reviewPaste(subtle: SubtleCrypto, token: string, text: string): Promise<OpenedPaste> {
    const review = wasm(() => parse_review_token(token), 'link');
    try {
        if (review.kind !== KIND_PASTE) {
            fail('link');
        }
        const view = parseArmoredPaste(text);
        try {
            if (!equalBytes(owned(view.id), owned(review.target()))) {
                fail('decrypt');
            }
            const keys: ReadKeys = {
                title: await importReadKey(subtle, review.key(0)),
                meta: await importReadKey(subtle, review.key(1)),
                content: await importReadKey(subtle, review.key(2)),
            };
            return openedFrom(view, await readRecords(subtle, view, keys, null, NO_PROGRESS));
        } finally {
            release(view);
        }
    } finally {
        release(review);
    }
}

export async function reviewComment(subtle: SubtleCrypto, token: string, comment: string): Promise<OpenedComment> {
    const review = wasm(() => parse_review_token(token), 'link');
    try {
        if (review.kind !== KIND_COMMENT) {
            fail('link');
        }
        const view = commentView(comment);
        try {
            if (!equalBytes(owned(view.id), owned(review.target()))) {
                fail('decrypt');
            }
            const key = await importReadKey(subtle, review.key(0));
            const record = await aeadOpen(subtle, key, view.nonce(), view.text_aad(), view.text());
            try {
                return { id: owned(view.id), revisionId: owned(view.paste_envelope_id()), text: parse_comment_text(record) };
            } finally {
                wipe(record);
            }
        } catch (error) {
            throw failureOf(error, 'decrypt');
        } finally {
            release(view);
        }
    } finally {
        release(review);
    }
}

