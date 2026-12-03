import { isInputCode, isInternalCode, isPublicClass, type InputCode, type PublicClass } from './e2e-codes';

export const MAX_ARMOR_CHARS = 2_797_931;
export const MAX_FRAGMENT_CHARS = 8192;
export const MAX_PASSPHRASE_CHARS = 4096;
export const MAX_CONTENT_CHARS = 2_097_152;
export const MAX_TITLE_CHARS = 4096;
export const MAX_COMMENT_INPUT_CHARS = 16_384;
export const MAX_COMMENTS = 500;
export const MAX_HISTORY = 100;
export const MAX_EXTRA_ENVELOPES = 1;
export const MAX_REVIEW_TOKEN_CHARS = 178;
export const MAX_COMMENT_ARMOR_CHARS = 11_072;
export const MAX_ACCOUNT_PASSWORD_CHARS = 4096;
export const MAX_USERNAME_CHARS = 64;
export const MAX_VAULT_ENTRIES = 100;
const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const MARKER_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const WRAP_PATTERN = /^[A-Za-z0-9_-]{87}$/;
const ENTRY_PATTERN = /^[A-Za-z0-9_-]{842}$/;
const PROOF_PATTERN = /^[A-Za-z0-9_-]{43}$/;

const ID_PATTERN = /^[A-Za-z0-9_-]{43}$/;
const SYNTAX_PATTERN = /^[a-z0-9]{1,32}$/;
const PHASES = ['kdf', 'verify', 'decrypt', 'encrypt', 'check', 'comments', 'history'] as const;
const COST_LIMITS = { mMin: 32_768, mMax: 1_048_576, tMin: 2, tMax: 10 } as const;

export type TaskPhase = (typeof PHASES)[number];

export interface WireKeys {
    readonly base: CryptoKey;
    readonly salt: Uint8Array<ArrayBuffer>;
    readonly context: Uint8Array<ArrayBuffer>;
}

export interface WireInput {
    readonly content: string;
    readonly title: string;
    readonly syntax: string;
    readonly expiresAt: number;
    readonly burnAfterRead: boolean;
}

export interface WireCost {
    readonly m: number;
    readonly t: number;
}

export interface WireVault {
    readonly user: string;
    readonly marker: string;
    readonly now: number;
}

export interface WireVaultEntry extends WireVault {
    readonly root: string;
    readonly entry: string;
}

export interface WireEntryRef {
    readonly root: string;
    readonly entry: string;
}

export type TaskRequest =
    | {
          readonly type: 'open';
          readonly envelopes: readonly string[];
          readonly revisions: readonly (number | null)[];
          readonly fragment: string;
          readonly passphrase: string | null;
          readonly now: number;
          readonly comments: readonly string[];
          readonly history: readonly (string | null)[] | null;
          readonly keep: boolean;
          readonly vault: WireVaultEntry | null;
      }
    | { readonly type: 'seal_first'; readonly input: WireInput; readonly mode: 1 | 2 | 3; readonly passphrase: string | null; readonly cost: WireCost | null; readonly vault: WireVault | null }
    | { readonly type: 'seal_next'; readonly input: WireInput; readonly previous: string; readonly keys: WireKeys }
    | { readonly type: 'seal_comment'; readonly paste: string; readonly text: string; readonly keys: WireKeys }
    | { readonly type: 'review_token'; readonly envelope: string; readonly comment: string | null; readonly fragment: string; readonly passphrase: string | null }
    | { readonly type: 'review_open'; readonly token: string; readonly envelope: string | null; readonly comment: string | null }
    | { readonly type: 'account'; readonly username: string; readonly password: string; readonly keep: boolean }
    | { readonly type: 'account_wrap'; readonly username: string; readonly password: string; readonly user: string }
    | { readonly type: 'account_rekey'; readonly username: string; readonly current: string; readonly next: string; readonly user: string; readonly wrap: string }
    | { readonly type: 'keyring_open'; readonly vault: WireVault; readonly wrap: string; readonly username: string | null; readonly password: string | null }
    | { readonly type: 'keyring_titles'; readonly vault: WireVault; readonly entries: readonly WireEntryRef[] }
    | { readonly type: 'keep_entry'; readonly envelope: string; readonly fragment: string; readonly vault: WireVault; readonly root: string };

export interface WireDocument {
    readonly content: string;
    readonly title: string;
    readonly syntax: string;
    readonly expiresAt: number;
    readonly burnAfterRead: boolean;
    readonly revision: number;
    readonly id: string;
}

export type WireComment = { readonly status: 'ok'; readonly text: string } | { readonly status: 'failed' } | { readonly status: 'unbound' } | { readonly status: 'duplicate' };

export type TaskResult =
    | { readonly type: 'opened'; readonly version: 1 | 2; readonly mode: 0 | 1 | 2 | 3; readonly documents: readonly WireDocument[]; readonly keys: WireKeys | null; readonly comments: readonly WireComment[]; readonly history: readonly (string | null)[] | null; readonly entry: string | null }
    | { readonly type: 'sealed'; readonly armored: string; readonly id: string; readonly revision: number; readonly fragment: string; readonly keys: WireKeys; readonly entry: string | null; readonly titleRecord: string }
    | { readonly type: 'comment_sealed'; readonly armored: string; readonly text: string }
    | { readonly type: 'token'; readonly token: string }
    | { readonly type: 'reviewed'; readonly document: WireDocument | null; readonly comment: string | null }
    | { readonly type: 'proof'; readonly proof: string }
    | { readonly type: 'wrapped'; readonly proof: string; readonly wrap: string }
    | { readonly type: 'rekeyed'; readonly current: string; readonly next: string; readonly wrap: string }
    | { readonly type: 'keyring'; readonly unlocked: boolean }
    | { readonly type: 'titles'; readonly titles: readonly (string | null)[] }
    | { readonly type: 'kept'; readonly entry: string };

export type TaskFailure = { readonly type: 'failed'; readonly error: PublicClass; readonly field: InputCode | null; readonly pin: boolean };

export interface TaskProgress {
    readonly type: 'progress';
    readonly phase: TaskPhase;
    readonly done: number;
    readonly total: number;
    readonly memory: number;
    readonly passes: number;
}

export type WorkerMessage = TaskResult | TaskFailure | TaskProgress;

type Fields = Readonly<Record<string, unknown>>;

function isPhase(value: unknown): value is TaskPhase {
    return typeof value === 'string' && (PHASES as readonly string[]).includes(value);
}

function record(value: unknown): Fields | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Fields) : null;
}

function exactKeys(value: Fields, keys: readonly string[]): boolean {
    const own = Object.keys(value);
    return own.length === keys.length && keys.every((key) => Object.hasOwn(value, key));
}

function text(value: unknown, max: number): value is string {
    return typeof value === 'string' && value.length <= max;
}

function nullableText(value: unknown, max: number): value is string | null {
    return value === null || text(value, max);
}

function count(value: unknown, max: number): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 && value <= max;
}

function textList(value: unknown, maxItems: number, maxChars: number, min = 0): value is string[] {
    return Array.isArray(value) && value.length >= min && value.length <= maxItems && value.every((item) => text(item, maxChars));
}

function bytes(value: unknown, length: number): value is Uint8Array<ArrayBuffer> {
    return value instanceof Uint8Array && value.buffer instanceof ArrayBuffer && value.length === length;
}

export function isWireKeys(value: unknown): value is WireKeys {
    const fields = record(value);
    if (fields === null || !exactKeys(fields, ['base', 'salt', 'context'])) {
        return false;
    }
    const base = fields['base'];
    return (
        typeof CryptoKey === 'function' &&
        base instanceof CryptoKey &&
        base.algorithm.name === 'HKDF' &&
        !base.extractable &&
        base.type === 'secret' &&
        base.usages.length === 1 &&
        base.usages[0] === 'deriveKey' &&
        bytes(fields['salt'], 32) &&
        bytes(fields['context'], 45)
    );
}

function isInput(value: unknown): value is WireInput {
    const fields = record(value);
    return (
        fields !== null &&
        exactKeys(fields, ['content', 'title', 'syntax', 'expiresAt', 'burnAfterRead']) &&
        text(fields['content'], MAX_CONTENT_CHARS) &&
        text(fields['title'], MAX_TITLE_CHARS) &&
        typeof fields['syntax'] === 'string' &&
        SYNTAX_PATTERN.test(fields['syntax']) &&
        count(fields['expiresAt'], 253_402_300_799) &&
        typeof fields['burnAfterRead'] === 'boolean'
    );
}

function isCost(value: unknown): value is WireCost {
    const fields = record(value);
    if (fields === null || !exactKeys(fields, ['m', 't'])) {
        return false;
    }
    const m = fields['m'];
    const t = fields['t'];
    return count(m, COST_LIMITS.mMax) && m >= COST_LIMITS.mMin && m % 1024 === 0 && count(t, COST_LIMITS.tMax) && t >= COST_LIMITS.tMin && m * t <= 4_194_304;
}

function isRevisionList(value: unknown, length: number): value is (number | null)[] {
    return Array.isArray(value) && value.length === length && value.every((item) => item === null || count(item, 99));
}

function isVault(value: unknown): value is WireVault {
    const fields = record(value);
    return fields !== null && exactKeys(fields, ['user', 'marker', 'now']) && typeof fields['user'] === 'string' && UUID_PATTERN.test(fields['user']) && typeof fields['marker'] === 'string' && MARKER_PATTERN.test(fields['marker']) && count(fields['now'], 253_402_300_799_000);
}

function isRoot(value: unknown): value is string {
    return typeof value === 'string' && ID_PATTERN.test(value);
}

function isEntryRef(value: unknown): value is WireEntryRef {
    const fields = record(value);
    return fields !== null && exactKeys(fields, ['root', 'entry']) && isRoot(fields['root']) && typeof fields['entry'] === 'string' && ENTRY_PATTERN.test(fields['entry']);
}

function isVaultEntry(value: unknown): value is WireVaultEntry {
    const fields = record(value);
    if (fields === null || !exactKeys(fields, ['user', 'marker', 'now', 'root', 'entry'])) {
        return false;
    }
    const { root, entry, ...vault } = fields;
    return isVault(vault) && isEntryRef({ root, entry });
}

function isUsername(value: unknown): value is string {
    return typeof value === 'string' && value.length >= 1 && value.length <= MAX_USERNAME_CHARS;
}

function isPassword(value: unknown): value is string {
    return typeof value === 'string' && value.length >= 1 && value.length <= MAX_ACCOUNT_PASSWORD_CHARS;
}

function isUser(value: unknown): value is string {
    return typeof value === 'string' && UUID_PATTERN.test(value);
}

function isWrap(value: unknown): value is string {
    return typeof value === 'string' && WRAP_PATTERN.test(value);
}

function isHistory(value: unknown): value is (string | null)[] | null {
    return value === null || (Array.isArray(value) && value.length >= 1 && value.length <= MAX_HISTORY && value.every((item) => nullableText(item, MAX_ARMOR_CHARS)));
}

export function parseRequest(data: unknown): TaskRequest | null {
    const fields = record(data);
    if (fields === null) {
        return null;
    }
    switch (fields['type']) {
        case 'open': {
            const envelopes = fields['envelopes'];
            if (
                !exactKeys(fields, ['type', 'envelopes', 'revisions', 'fragment', 'passphrase', 'now', 'comments', 'history', 'keep', 'vault']) ||
                !(fields['vault'] === null || isVaultEntry(fields['vault'])) ||
                !textList(envelopes, 1 + MAX_EXTRA_ENVELOPES, MAX_ARMOR_CHARS, 1) ||
                !isRevisionList(fields['revisions'], envelopes.length) ||
                !text(fields['fragment'], MAX_FRAGMENT_CHARS) ||
                !nullableText(fields['passphrase'], MAX_PASSPHRASE_CHARS) ||
                !count(fields['now'], 253_402_300_799) ||
                !textList(fields['comments'], MAX_COMMENTS, MAX_COMMENT_ARMOR_CHARS) ||
                !isHistory(fields['history']) ||
                typeof fields['keep'] !== 'boolean'
            ) {
                return null;
            }
            return {
                type: 'open',
                keep: fields['keep'],
                envelopes,
                revisions: fields['revisions'],
                fragment: fields['fragment'],
                passphrase: fields['passphrase'],
                now: fields['now'],
                comments: fields['comments'],
                history: fields['history'],
                vault: fields['vault'],
            };
        }
        case 'seal_first': {
            const mode = fields['mode'];
            if (
                !exactKeys(fields, ['type', 'input', 'mode', 'passphrase', 'cost', 'vault']) ||
                !isInput(fields['input']) ||
                (mode !== 1 && mode !== 2 && mode !== 3) ||
                !nullableText(fields['passphrase'], MAX_PASSPHRASE_CHARS) ||
                !(fields['cost'] === null || isCost(fields['cost'])) ||
                !(fields['vault'] === null || isVault(fields['vault']))
            ) {
                return null;
            }
            return { type: 'seal_first', input: fields['input'], mode, passphrase: fields['passphrase'], cost: fields['cost'], vault: fields['vault'] };
        }
        case 'seal_next':
            if (!exactKeys(fields, ['type', 'input', 'previous', 'keys']) || !isInput(fields['input']) || !text(fields['previous'], MAX_ARMOR_CHARS) || !isWireKeys(fields['keys'])) {
                return null;
            }
            return { type: 'seal_next', input: fields['input'], previous: fields['previous'], keys: fields['keys'] };
        case 'seal_comment':
            if (!exactKeys(fields, ['type', 'paste', 'text', 'keys']) || !text(fields['paste'], MAX_ARMOR_CHARS) || !text(fields['text'], MAX_COMMENT_INPUT_CHARS) || !isWireKeys(fields['keys'])) {
                return null;
            }
            return { type: 'seal_comment', paste: fields['paste'], text: fields['text'], keys: fields['keys'] };
        case 'review_token':
            if (
                !exactKeys(fields, ['type', 'envelope', 'comment', 'fragment', 'passphrase']) ||
                !text(fields['envelope'], MAX_ARMOR_CHARS) ||
                !nullableText(fields['comment'], MAX_COMMENT_ARMOR_CHARS) ||
                !text(fields['fragment'], MAX_FRAGMENT_CHARS) ||
                !nullableText(fields['passphrase'], MAX_PASSPHRASE_CHARS)
            ) {
                return null;
            }
            return { type: 'review_token', envelope: fields['envelope'], comment: fields['comment'], fragment: fields['fragment'], passphrase: fields['passphrase'] };
        case 'review_open': {
            const envelope = fields['envelope'];
            const comment = fields['comment'];
            if (
                !exactKeys(fields, ['type', 'token', 'envelope', 'comment']) ||
                !text(fields['token'], MAX_REVIEW_TOKEN_CHARS) ||
                !nullableText(envelope, MAX_ARMOR_CHARS) ||
                !nullableText(comment, MAX_COMMENT_ARMOR_CHARS) ||
                (envelope === null) === (comment === null)
            ) {
                return null;
            }
            return { type: 'review_open', token: fields['token'], envelope, comment };
        }
        case 'account':
            if (!exactKeys(fields, ['type', 'username', 'password', 'keep']) || !isUsername(fields['username']) || !isPassword(fields['password']) || typeof fields['keep'] !== 'boolean') {
                return null;
            }
            return { type: 'account', username: fields['username'], password: fields['password'], keep: fields['keep'] };
        case 'account_wrap':
            if (!exactKeys(fields, ['type', 'username', 'password', 'user']) || !isUsername(fields['username']) || !isPassword(fields['password']) || !isUser(fields['user'])) {
                return null;
            }
            return { type: 'account_wrap', username: fields['username'], password: fields['password'], user: fields['user'] };
        case 'account_rekey':
            if (
                !exactKeys(fields, ['type', 'username', 'current', 'next', 'user', 'wrap']) ||
                !isUsername(fields['username']) ||
                !isPassword(fields['current']) ||
                !isPassword(fields['next']) ||
                !isUser(fields['user']) ||
                !isWrap(fields['wrap'])
            ) {
                return null;
            }
            return { type: 'account_rekey', username: fields['username'], current: fields['current'], next: fields['next'], user: fields['user'], wrap: fields['wrap'] };
        case 'keyring_open': {
            const username = fields['username'];
            const password = fields['password'];
            if (!exactKeys(fields, ['type', 'vault', 'wrap', 'username', 'password']) || !isVault(fields['vault']) || !isWrap(fields['wrap']) || (username === null) !== (password === null) || !(username === null || isUsername(username)) || !(password === null || isPassword(password))) {
                return null;
            }
            return { type: 'keyring_open', vault: fields['vault'], wrap: fields['wrap'], username, password };
        }
        case 'keep_entry':
            if (!exactKeys(fields, ['type', 'envelope', 'fragment', 'vault', 'root']) || !text(fields['envelope'], MAX_ARMOR_CHARS) || !text(fields['fragment'], MAX_FRAGMENT_CHARS) || !isVault(fields['vault']) || !isRoot(fields['root'])) {
                return null;
            }
            return { type: 'keep_entry', envelope: fields['envelope'], fragment: fields['fragment'], vault: fields['vault'], root: fields['root'] };
        case 'keyring_titles': {
            const entries = fields['entries'];
            if (!exactKeys(fields, ['type', 'vault', 'entries']) || !isVault(fields['vault']) || !Array.isArray(entries) || entries.length > MAX_VAULT_ENTRIES || !entries.every(isEntryRef)) {
                return null;
            }
            return { type: 'keyring_titles', vault: fields['vault'], entries };
        }
        default:
            return null;
    }
}

function isDocument(value: unknown): value is WireDocument {
    const fields = record(value);
    return (
        fields !== null &&
        exactKeys(fields, ['content', 'title', 'syntax', 'expiresAt', 'burnAfterRead', 'revision', 'id']) &&
        text(fields['content'], MAX_CONTENT_CHARS) &&
        text(fields['title'], 480) &&
        typeof fields['syntax'] === 'string' &&
        SYNTAX_PATTERN.test(fields['syntax']) &&
        count(fields['expiresAt'], 253_402_300_799) &&
        typeof fields['burnAfterRead'] === 'boolean' &&
        count(fields['revision'], 99) &&
        typeof fields['id'] === 'string' &&
        (fields['id'] === '' || ID_PATTERN.test(fields['id']))
    );
}

function isComment(value: unknown): value is WireComment {
    const fields = record(value);
    if (fields === null) {
        return false;
    }
    if (fields['status'] === 'ok') {
        return exactKeys(fields, ['status', 'text']) && text(fields['text'], 8000);
    }
    return exactKeys(fields, ['status']) && (fields['status'] === 'failed' || fields['status'] === 'unbound' || fields['status'] === 'duplicate');
}

function isIdList(value: unknown): value is (string | null)[] | null {
    return value === null || (Array.isArray(value) && value.length <= MAX_HISTORY && value.every((item) => item === null || (typeof item === 'string' && ID_PATTERN.test(item))));
}

function isNullableWireKeys(value: unknown): value is WireKeys | null {
    return value === null || isWireKeys(value);
}

export function parseWorkerMessage(data: unknown): WorkerMessage | null {
    const fields = record(data);
    if (fields === null) {
        return null;
    }
    switch (fields['type']) {
        case 'progress': {
            const phase = fields['phase'];
            if (
                !exactKeys(fields, ['type', 'phase', 'done', 'total', 'memory', 'passes']) ||
                !isPhase(phase) ||
                !count(fields['done'], 1_000_000) ||
                !count(fields['total'], 1_000_000) ||
                !count(fields['memory'], COST_LIMITS.mMax) ||
                !count(fields['passes'], COST_LIMITS.tMax)
            ) {
                return null;
            }
            return { type: 'progress', phase, done: fields['done'], total: fields['total'], memory: fields['memory'], passes: fields['passes'] };
        }
        case 'failed': {
            const error = fields['error'];
            const field = fields['field'];
            if (!exactKeys(fields, ['type', 'error', 'field', 'pin']) || !isPublicClass(error) || typeof fields['pin'] !== 'boolean') {
                return null;
            }
            if (field !== null && !(isInternalCode(field) && isInputCode(field))) {
                return null;
            }
            return { type: 'failed', error, field, pin: fields['pin'] };
        }
        case 'opened': {
            const version = fields['version'];
            const mode = fields['mode'];
            const documents = fields['documents'];
            if (
                !exactKeys(fields, ['type', 'version', 'mode', 'documents', 'keys', 'comments', 'history', 'entry']) ||
                !(fields['entry'] === null || (typeof fields['entry'] === 'string' && ENTRY_PATTERN.test(fields['entry']))) ||
                (version !== 1 && version !== 2) ||
                (mode !== 0 && mode !== 1 && mode !== 2 && mode !== 3) ||
                (version === 1) !== (mode === 0) ||
                !Array.isArray(documents) ||
                documents.length < 1 ||
                documents.length > 1 + MAX_EXTRA_ENVELOPES ||
                !documents.every(isDocument) ||
                !isNullableWireKeys(fields['keys']) ||
                (version === 1 && fields['keys'] !== null) ||
                !Array.isArray(fields['comments']) ||
                fields['comments'].length > MAX_COMMENTS ||
                !fields['comments'].every(isComment) ||
                !isIdList(fields['history'])
            ) {
                return null;
            }
            return { type: 'opened', version, mode, documents, keys: fields['keys'], comments: fields['comments'], history: fields['history'], entry: fields['entry'] };
        }
        case 'sealed': {
            const armored = fields['armored'];
            const fragment = fields['fragment'];
            if (
                !exactKeys(fields, ['type', 'armored', 'id', 'revision', 'fragment', 'keys', 'entry', 'titleRecord']) ||
                typeof fields['titleRecord'] !== 'string' ||
                !/^[A-Za-z0-9_-]{683}$/.test(fields['titleRecord']) ||
                !(fields['entry'] === null || (typeof fields['entry'] === 'string' && ENTRY_PATTERN.test(fields['entry']))) ||
                !text(armored, MAX_CONTENT_CHARS) ||
                !/^[A-Za-z0-9_-]+$/.test(armored) ||
                typeof fields['id'] !== 'string' ||
                !ID_PATTERN.test(fields['id']) ||
                !count(fields['revision'], 99) ||
                typeof fragment !== 'string' ||
                !/^(|k2=[A-Za-z0-9_-]{43}|p2=[A-Za-z0-9_-]{22})$/.test(fragment) ||
                !isWireKeys(fields['keys'])
            ) {
                return null;
            }
            return { type: 'sealed', armored, id: fields['id'], revision: fields['revision'], fragment, keys: fields['keys'], entry: fields['entry'], titleRecord: fields['titleRecord'] };
        }
        case 'comment_sealed': {
            const armored = fields['armored'];
            if (!exactKeys(fields, ['type', 'armored', 'text']) || !text(armored, MAX_COMMENT_ARMOR_CHARS) || armored.length < 491 || !/^[A-Za-z0-9_-]+$/.test(armored) || !text(fields['text'], 8000)) {
                return null;
            }
            return { type: 'comment_sealed', armored, text: fields['text'] };
        }
        case 'token': {
            const token = fields['token'];
            if (!exactKeys(fields, ['type', 'token']) || typeof token !== 'string' || !/^(?:[A-Za-z0-9_-]{92}|[A-Za-z0-9_-]{178})$/.test(token)) {
                return null;
            }
            return { type: 'token', token };
        }
        case 'reviewed': {
            const document = fields['document'];
            const comment = fields['comment'];
            if (!exactKeys(fields, ['type', 'document', 'comment']) || !(document === null || isDocument(document)) || !nullableText(comment, 8000) || (document === null) === (comment === null)) {
                return null;
            }
            return { type: 'reviewed', document, comment };
        }
        case 'proof':
            if (!exactKeys(fields, ['type', 'proof']) || typeof fields['proof'] !== 'string' || !PROOF_PATTERN.test(fields['proof'])) {
                return null;
            }
            return { type: 'proof', proof: fields['proof'] };
        case 'wrapped':
            if (!exactKeys(fields, ['type', 'proof', 'wrap']) || typeof fields['proof'] !== 'string' || !PROOF_PATTERN.test(fields['proof']) || !isWrap(fields['wrap'])) {
                return null;
            }
            return { type: 'wrapped', proof: fields['proof'], wrap: fields['wrap'] };
        case 'rekeyed': {
            const current = fields['current'];
            const next = fields['next'];
            if (!exactKeys(fields, ['type', 'current', 'next', 'wrap']) || typeof current !== 'string' || !PROOF_PATTERN.test(current) || typeof next !== 'string' || !PROOF_PATTERN.test(next) || !isWrap(fields['wrap'])) {
                return null;
            }
            return { type: 'rekeyed', current, next, wrap: fields['wrap'] };
        }
        case 'keyring':
            if (!exactKeys(fields, ['type', 'unlocked']) || typeof fields['unlocked'] !== 'boolean') {
                return null;
            }
            return { type: 'keyring', unlocked: fields['unlocked'] };
        case 'kept':
            if (!exactKeys(fields, ['type', 'entry']) || typeof fields['entry'] !== 'string' || !ENTRY_PATTERN.test(fields['entry'])) {
                return null;
            }
            return { type: 'kept', entry: fields['entry'] };
        case 'titles': {
            const titles = fields['titles'];
            if (!exactKeys(fields, ['type', 'titles']) || !Array.isArray(titles) || titles.length > MAX_VAULT_ENTRIES || !titles.every((item) => item === null || text(item, 480))) {
                return null;
            }
            return { type: 'titles', titles };
        }
        default:
            return null;
    }
}
