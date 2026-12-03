import { parse_fragment } from '../../wasm/e2e/doxland_e2e.js';
import { encodeBase64Url } from './base64url';
import { E2eFailure, failureOf, isInputCode, type InternalCode } from './e2e-codes';
import type { TaskFailure, TaskProgress, TaskRequest, TaskResult, WireComment, WireDocument, WireKeys, WireVault } from './e2e-protocol';
import { currentSession, deriveAccount, importVault, openEntry, rootBytes, sealEntry, unwrapVault, wrapVault, type KeyStore } from './keyring-crypto';
import {
    ARGON_KEY_PASSPHRASE,
    ARGON_PASSPHRASE_ONLY,
    commentReviewToken,
    MODE_KEY,
    MODE_PASSPHRASE,
    openPaste,
    openWithEntry,
    openWithKeys,
    openComments,
    pasteReviewToken,
    reviewComment,
    reviewPaste,
    sealComment,
    sealFirst,
    sealNext,
    verifyHistory,
    type CreatedSecret,
    type OpenedPaste,
    type OpenResult,
    type PasteKeys,
    type ProgressInfo,
    type Random,
} from './e2e-v2';

export interface TaskContext {
    readonly subtle: SubtleCrypto;
    readonly random: Random;
    readonly progress: (message: TaskProgress) => void;
    readonly keys: KeyStore;
}

export const PENDING_MS = 600_000;
export const SESSION_MS = 43_200_000;
const VAULT_KEY_BYTES = 32;
const FRAGMENT_KEY = 2;

class PinMismatch extends Error {}

function wasm<T>(run: () => T, fallback: InternalCode): T {
    try {
        return run();
    } catch (error) {
        throw failureOf(error, fallback);
    }
}

function wireDocument(paste: OpenedPaste): WireDocument {
    return {
        content: paste.content,
        title: paste.title,
        syntax: paste.syntax,
        expiresAt: paste.expiresAt,
        burnAfterRead: paste.burnAfterRead,
        revision: paste.revision,
        id: encodeBase64Url(paste.id),
    };
}

function wireKeys(keys: PasteKeys): WireKeys {
    return { base: keys.base, salt: keys.salt, context: keys.context };
}

function reporter(context: TaskContext): (info: ProgressInfo) => void {
    return (info) => {
        context.progress({ type: 'progress', ...info });
    };
}

function allowedCost(mode: 1 | 2 | 3, m: number, t: number): boolean {
    const presets = mode === MODE_PASSPHRASE ? ARGON_PASSPHRASE_ONLY : ARGON_KEY_PASSPHRASE;
    return presets.some((cost) => cost.m === m && cost.t === t);
}

async function openFromVault(context: TaskContext, envelope: string, vault: NonNullable<Extract<TaskRequest, { type: 'open' }>['vault']>, now: number): Promise<{ readonly opened: OpenResult; readonly refreshed: string | null }> {
    const session = await currentSession(context.keys, vault.marker, vault.user, vault.now);
    if (session === null) {
        throw new E2eFailure('key_missing');
    }
    const entry = await openEntry(context.subtle, session, vault.user, rootBytes(vault.root), vault.entry);
    try {
        const opened = await openWithEntry(context.subtle, envelope, { mode: entry.mode, anchor: entry.anchor(), ikm: () => entry.ikm() }, now, reporter(context));
        if (opened.version !== 2 || entry.revision >= opened.paste.revision) {
            return { opened, refreshed: null };
        }
        const mode = entry.mode;
        const refreshed = await sealEntry(
            context.subtle,
            session,
            vault.user,
            rootBytes(vault.root),
            { mode, key: mode === MODE_PASSPHRASE ? null : entry.key(), argon: mode === MODE_KEY ? null : entry.argon(), anchor: mode === MODE_PASSPHRASE ? entry.anchor() : null, revision: opened.paste.revision, titleRecord: opened.paste.titleRecord },
            context.random,
        );
        return { opened, refreshed };
    } finally {
        entry.free();
    }
}

async function keepEntry(context: TaskContext, request: Extract<TaskRequest, { type: 'keep_entry' }>): Promise<TaskResult> {
    const session = await currentSession(context.keys, request.vault.marker, request.vault.user, request.vault.now);
    if (session === null) {
        throw new E2eFailure('key_missing');
    }
    const fragment = wasm(() => parse_fragment(request.fragment), 'link');
    try {
        if (fragment.kind !== FRAGMENT_KEY) {
            throw new E2eFailure('link');
        }
        const opened = await openPaste(context.subtle, request.envelope, request.fragment, null, 0, reporter(context));
        if (opened.version !== 2 || opened.paste.mode !== MODE_KEY) {
            throw new E2eFailure('passphrase_required');
        }
        const key = Uint8Array.from(fragment.key());
        try {
            const entry = await sealEntry(context.subtle, session, request.vault.user, rootBytes(request.root), { mode: MODE_KEY, key, argon: null, anchor: null, revision: opened.paste.revision, titleRecord: opened.paste.titleRecord }, context.random);
            return { type: 'kept', entry };
        } finally {
            key.fill(0);
        }
    } finally {
        fragment.free();
    }
}

async function open(context: TaskContext, request: Extract<TaskRequest, { type: 'open' }>): Promise<TaskResult> {
    const progress = reporter(context);
    const [primary = '', ...others] = request.envelopes;
    let opened;
    let refreshed: string | null = null;
    try {
        if (request.vault !== null && request.fragment === '') {
            const fromVault = await openFromVault(context, primary, request.vault, request.now);
            opened = fromVault.opened;
            refreshed = fromVault.refreshed;
        } else {
            opened = await openPaste(context.subtle, primary, request.fragment, request.passphrase, request.now, progress);
        }
    } catch (error) {
        const failure = failureOf(error, 'decrypt');
        throw failure.code === 'history' ? new PinMismatch() : failure;
    }
    if (opened.version === 1) {
        if (others.length > 0 || request.comments.length > 0 || request.history !== null) {
            throw new E2eFailure('decrypt');
        }
        return {
            type: 'opened',
            version: 1,
            mode: 0,
            documents: [{ content: opened.content, title: '', syntax: 'text', expiresAt: 0, burnAfterRead: false, revision: 0, id: '' }],
            keys: null,
            comments: [],
            history: null,
            entry: null,
        };
    }
    const documents: OpenedPaste[] = [opened.paste];
    for (const text of others) {
        documents.push(await openWithKeys(context.subtle, text, opened.keys, request.now, progress));
    }
    for (const [index, expected] of request.revisions.entries()) {
        const document = documents[index];
        if (expected !== null && document !== undefined && document.revision !== expected) {
            throw new E2eFailure('history');
        }
    }
    let accepted: (Uint8Array<ArrayBuffer> | null)[] = documents.flatMap((document) => (document.revision > 0 ? [document.id, document.parent] : [document.id]));
    let history: (string | null)[] | null = null;
    if (request.history !== null) {
        const ids = await verifyHistory(context.subtle, request.history, opened.keys, progress);
        for (const document of documents) {
            const position = ids[document.revision];
            if (position === undefined || position === null || encodeBase64Url(position) !== encodeBase64Url(document.id)) {
                throw new E2eFailure('history');
            }
        }
        accepted = [...ids];
        history = ids.map((id) => (id === null ? null : encodeBase64Url(id)));
    }
    const outcomes = await openComments(context.subtle, primary, request.comments, opened.keys, accepted, progress);
    const comments: WireComment[] = outcomes.map((outcome) => (outcome.status === 'ok' ? { status: 'ok', text: outcome.comment.text } : { status: outcome.status }));
    return {
        type: 'opened',
        version: 2,
        mode: opened.paste.mode,
        documents: documents.map(wireDocument),
        keys: request.keep ? wireKeys(opened.keys) : null,
        comments,
        history,
        entry: refreshed,
    };
}

async function reviewToken(context: TaskContext, request: Extract<TaskRequest, { type: 'review_token' }>): Promise<TaskResult> {
    const opened = await openPaste(context.subtle, request.envelope, request.fragment, request.passphrase, 0, reporter(context), true);
    if (opened.version !== 2) {
        throw new E2eFailure('decrypt');
    }
    const token = request.comment === null ? await pasteReviewToken(context.subtle, request.envelope, opened.keys) : await commentReviewToken(context.subtle, request.envelope, request.comment, opened.keys);
    return { type: 'token', token };
}

async function reviewOpen(context: TaskContext, request: Extract<TaskRequest, { type: 'review_open' }>): Promise<TaskResult> {
    if (request.envelope !== null) {
        return { type: 'reviewed', document: wireDocument(await reviewPaste(context.subtle, request.token, request.envelope)), comment: null };
    }
    const opened = await reviewComment(context.subtle, request.token, request.comment ?? '');
    return { type: 'reviewed', document: null, comment: opened.text };
}

function entryMaker(context: TaskContext, vault: WireVault | null): ((secret: CreatedSecret) => Promise<string | null>) | null {
    if (vault === null) {
        return null;
    }
    return async (secret) => {
        const session = await currentSession(context.keys, vault.marker, vault.user, vault.now);
        return session === null ? null : sealEntry(context.subtle, session, vault.user, secret.root, secret, context.random);
    };
}

function freshVaultKey(context: TaskContext): Uint8Array<ArrayBuffer> {
    const vk = context.random(VAULT_KEY_BYTES);
    if (vk.length !== VAULT_KEY_BYTES || vk.every((byte) => byte === 0)) {
        vk.fill(0);
        throw new E2eFailure('entropy');
    }
    return vk;
}

async function keepPending(context: TaskContext, kek: CryptoKey): Promise<void> {
    await context.keys.put('pending', { key: kek, expires: Date.now() + PENDING_MS, marker: null, user: null });
}

async function accountWrap(context: TaskContext, request: Extract<TaskRequest, { type: 'account_wrap' }>): Promise<TaskResult> {
    const account = await deriveAccount(context.subtle, request.username, request.password);
    const vk = freshVaultKey(context);
    try {
        const wrap = await wrapVault(context.subtle, await account.kek(['encrypt']), vk, request.user, context.random);
        await keepPending(context, await account.kek(['decrypt']));
        return { type: 'wrapped', proof: account.proof, wrap };
    } finally {
        vk.fill(0);
    }
}

async function accountRekey(context: TaskContext, request: Extract<TaskRequest, { type: 'account_rekey' }>): Promise<TaskResult> {
    const current = await deriveAccount(context.subtle, request.username, request.current);
    const vk = await unwrapVault(context.subtle, await current.kek(['decrypt']), request.wrap, request.user);
    try {
        const next = await deriveAccount(context.subtle, request.username, request.next);
        const wrap = await wrapVault(context.subtle, await next.kek(['encrypt']), vk, request.user, context.random);
        return { type: 'rekeyed', current: current.proof, next: next.proof, wrap };
    } finally {
        vk.fill(0);
    }
}

async function keyringOpen(context: TaskContext, request: Extract<TaskRequest, { type: 'keyring_open' }>): Promise<TaskResult> {
    let kek: CryptoKey;
    if (request.username !== null && request.password !== null) {
        kek = await (await deriveAccount(context.subtle, request.username, request.password)).kek(['decrypt']);
    } else {
        if ((await currentSession(context.keys, request.vault.marker, request.vault.user, request.vault.now)) !== null) {
            return { type: 'keyring', unlocked: true };
        }
        const pending = await context.keys.get('pending');
        await context.keys.remove('pending');
        if (pending === null || pending.expires <= request.vault.now) {
            return { type: 'keyring', unlocked: false };
        }
        kek = pending.key;
    }
    const vk = await unwrapVault(context.subtle, kek, request.wrap, request.vault.user);
    const key = await importVault(context.subtle, vk);
    await context.keys.put('session', { key, expires: request.vault.now + SESSION_MS, marker: request.vault.marker, user: request.vault.user });
    return { type: 'keyring', unlocked: true };
}

async function keyringTitles(context: TaskContext, request: Extract<TaskRequest, { type: 'keyring_titles' }>): Promise<TaskResult> {
    const session = await currentSession(context.keys, request.vault.marker, request.vault.user, request.vault.now);
    if (session === null) {
        return { type: 'titles', titles: request.entries.map(() => null) };
    }
    const titles: (string | null)[] = [];
    for (const item of request.entries) {
        try {
            const entry = await openEntry(context.subtle, session, request.vault.user, rootBytes(item.root), item.entry);
            try {
                titles.push(entry.title());
            } finally {
                entry.free();
            }
        } catch {
            titles.push(null);
        }
    }
    return { type: 'titles', titles };
}

export async function runTask(context: TaskContext, request: TaskRequest): Promise<TaskResult> {
    switch (request.type) {
        case 'open':
            return open(context, request);
        case 'seal_first': {
            if (request.cost !== null && !allowedCost(request.mode, request.cost.m, request.cost.t)) {
                throw new E2eFailure('params');
            }
            const sealed = await sealFirst(
                context.subtle,
                request.input,
                { mode: request.mode, passphrase: request.mode === MODE_KEY ? null : request.passphrase, cost: request.cost },
                context.random,
                reporter(context),
                entryMaker(context, request.vault),
            );
            return { type: 'sealed', armored: sealed.armored, id: encodeBase64Url(sealed.id), revision: sealed.revision, fragment: sealed.fragment, keys: wireKeys(sealed.keys), entry: sealed.entry, titleRecord: sealed.titleRecord };
        }
        case 'seal_next': {
            const sealed = await sealNext(context.subtle, request.input, request.previous, request.keys, context.random, reporter(context));
            return { type: 'sealed', armored: sealed.armored, id: encodeBase64Url(sealed.id), revision: sealed.revision, fragment: '', keys: wireKeys(sealed.keys), entry: null, titleRecord: sealed.titleRecord };
        }
        case 'seal_comment': {
            const sealed = await sealComment(context.subtle, request.paste, request.text, request.keys, context.random);
            return { type: 'comment_sealed', armored: sealed.armored, text: sealed.text };
        }
        case 'review_token':
            return reviewToken(context, request);
        case 'review_open':
            return reviewOpen(context, request);
        case 'account': {
            const account = await deriveAccount(context.subtle, request.username, request.password);
            if (request.keep) {
                await keepPending(context, await account.kek(['decrypt']));
            }
            return { type: 'proof', proof: account.proof };
        }
        case 'account_wrap':
            return accountWrap(context, request);
        case 'account_rekey':
            return accountRekey(context, request);
        case 'keyring_open':
            return keyringOpen(context, request);
        case 'keyring_titles':
            return keyringTitles(context, request);
        case 'keep_entry':
            return keepEntry(context, request);
    }
}

export function failureMessage(error: unknown, fallback: InternalCode = 'decrypt'): TaskFailure {
    if (error instanceof PinMismatch) {
        return { type: 'failed', error: 'failed', field: null, pin: true };
    }
    const failure = failureOf(error, fallback);
    return { type: 'failed', error: failure.publicClass, field: isInputCode(failure.code) ? failure.code : null, pin: false };
}
