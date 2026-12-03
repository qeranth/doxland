import {
    account_label,
    account_master_key,
    account_proof,
    account_salt,
    account_username,
    entry_aad,
    entry_assemble,
    entry_info,
    entry_parts,
    entry_record,
    parse_entry_record,
    vault_wrap_aad,
    vault_wrap_assemble,
    vault_wrap_parts,
    type EntryView,
} from '../../wasm/e2e/doxland_e2e.js';
import { decodeBase64Url, encodeBase64Url } from './base64url';
import { fail, failureOf, type InternalCode } from './e2e-codes';
import type { Random } from './e2e-v2';

export const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
export const WRAP_CHARS = 87;
export const ENTRY_CHARS = 842;
export const ROOT_CHARS = 43;
export const MAX_PASSWORD_CHARS = 4096;
const KEY_BYTES = 32;
const NONCE_BYTES = 12;
const ROOT_BYTES = 32;

export interface EntrySecret {
    readonly mode: number;
    readonly key: Uint8Array | null;
    readonly argon: Uint8Array | null;
    readonly anchor: Uint8Array | null;
    readonly revision: number;
    readonly titleRecord: Uint8Array;
}

export interface AccountMaterial {
    readonly proof: string;
    kek(usages: KeyUsage[]): Promise<CryptoKey>;
}

function owned(view: Uint8Array): Uint8Array<ArrayBuffer> {
    return view.buffer instanceof ArrayBuffer ? new Uint8Array(view.buffer, view.byteOffset, view.byteLength) : Uint8Array.from(view);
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

function hkdf(salt: Uint8Array<ArrayBuffer>, info: Uint8Array): HkdfParams {
    return { name: 'HKDF', hash: 'SHA-256', salt, info: owned(info) };
}

function nonceFrom(random: Random): Uint8Array<ArrayBuffer> {
    const nonce = random(NONCE_BYTES);
    if (nonce.length !== NONCE_BYTES || nonce.every((byte) => byte === 0)) {
        fail('entropy');
    }
    return nonce;
}

export function userBytes(user: string): Uint8Array<ArrayBuffer> {
    if (!UUID.test(user)) {
        fail('field');
    }
    const hex = user.replaceAll('-', '');
    const out = new Uint8Array(16);
    for (let i = 0; i < 16; i += 1) {
        out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
    }
    return out;
}

export function rootBytes(root: string): Uint8Array<ArrayBuffer> {
    if (root.length !== ROOT_CHARS) {
        fail('field');
    }
    const bytes = decodeBase64Url(root);
    if (bytes === null || bytes.length !== ROOT_BYTES) {
        fail('field');
    }
    return owned(bytes);
}

export async function deriveAccount(subtle: SubtleCrypto, username: string, password: string): Promise<AccountMaterial> {
    if (password.length === 0 || password.length > MAX_PASSWORD_CHARS) {
        fail('password');
    }
    const folded = wasm(() => account_username(username), 'username');
    const salt = owned(wasm(() => account_salt(folded), 'username'));
    const mk = owned(wasm(() => account_master_key(folded, password), 'memory'));
    let base: CryptoKey;
    try {
        base = await subtle.importKey('raw', mk, 'HKDF', false, ['deriveBits', 'deriveKey']);
    } finally {
        wipe(mk);
    }
    const auth = new Uint8Array(await subtle.deriveBits(hkdf(salt, account_label('auth')), base, KEY_BYTES * 8));
    let proof: string;
    try {
        proof = wasm(() => account_proof(auth), 'decrypt');
    } finally {
        wipe(auth);
    }
    const vault = owned(account_label('vault'));
    return {
        proof,
        kek: (usages) => subtle.deriveKey(hkdf(salt, vault), base, { name: 'AES-GCM', length: 256 }, false, usages),
    };
}

export async function wrapVault(subtle: SubtleCrypto, kek: CryptoKey, vk: Uint8Array<ArrayBuffer>, user: string, random: Random): Promise<string> {
    const nonce = nonceFrom(random);
    const aad = owned(wasm(() => vault_wrap_aad(user), 'field'));
    const sealed = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: aad, tagLength: 128 }, kek, vk));
    return encodeBase64Url(owned(wasm(() => vault_wrap_assemble(nonce, sealed), 'field')));
}

export async function unwrapVault(subtle: SubtleCrypto, kek: CryptoKey, wrap: string, user: string): Promise<Uint8Array<ArrayBuffer>> {
    const bytes = wrap.length === WRAP_CHARS ? decodeBase64Url(wrap) : null;
    if (bytes === null) {
        fail('decrypt');
    }
    const parts = wasm(() => vault_wrap_parts(bytes), 'decrypt');
    try {
        const aad = owned(wasm(() => vault_wrap_aad(user), 'field'));
        const vk = new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: owned(parts.nonce()), additionalData: aad, tagLength: 128 }, kek, owned(parts.ciphertext())));
        if (vk.length !== KEY_BYTES) {
            wipe(vk);
            fail('decrypt');
        }
        return vk;
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        parts.free();
    }
}

export async function importVault(subtle: SubtleCrypto, vk: Uint8Array<ArrayBuffer>): Promise<CryptoKey> {
    try {
        return await subtle.importKey('raw', vk, 'HKDF', false, ['deriveKey']);
    } finally {
        wipe(vk);
    }
}

async function entryKey(subtle: SubtleCrypto, vault: CryptoKey, user: string, root: Uint8Array<ArrayBuffer>, usages: KeyUsage[]): Promise<CryptoKey> {
    const info = wasm(() => entry_info(root), 'field');
    return subtle.deriveKey(hkdf(userBytes(user), info), vault, { name: 'AES-GCM', length: 256 }, false, usages);
}

export async function sealEntry(subtle: SubtleCrypto, vault: CryptoKey, user: string, root: Uint8Array<ArrayBuffer>, secret: EntrySecret, random: Random): Promise<string> {
    const record = owned(
        wasm(() => entry_record(secret.mode, secret.key ?? new Uint8Array(0), secret.argon ?? new Uint8Array(0), secret.anchor ?? new Uint8Array(0), secret.revision, secret.titleRecord), 'field'),
    );
    try {
        const key = await entryKey(subtle, vault, user, root, ['encrypt']);
        const nonce = nonceFrom(random);
        const aad = owned(wasm(() => entry_aad(user, root), 'field'));
        const sealed = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: aad, tagLength: 128 }, key, record));
        return wasm(() => entry_assemble(nonce, sealed), 'field');
    } finally {
        wipe(record);
    }
}

export async function openEntry(subtle: SubtleCrypto, vault: CryptoKey, user: string, root: Uint8Array<ArrayBuffer>, armored: string): Promise<EntryView> {
    if (armored.length !== ENTRY_CHARS) {
        fail('decrypt');
    }
    const parts = wasm(() => entry_parts(armored), 'decrypt');
    let record: Uint8Array<ArrayBuffer> | null = null;
    try {
        const key = await entryKey(subtle, vault, user, root, ['decrypt']);
        const aad = owned(wasm(() => entry_aad(user, root), 'field'));
        record = new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: owned(parts.nonce()), additionalData: aad, tagLength: 128 }, key, owned(parts.ciphertext())));
        const view = record;
        return wasm(() => parse_entry_record(Uint8Array.from(view)), 'decrypt');
    } catch (error) {
        throw failureOf(error, 'decrypt');
    } finally {
        wipe(record);
        parts.free();
    }
}

export { currentSession, indexedStore, type KeyStore, type StoredKey, type StoreName } from './keyring-store';
