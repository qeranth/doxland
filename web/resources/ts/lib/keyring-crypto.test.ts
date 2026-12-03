import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { beforeAll, describe, expect, it } from 'vitest';

import { parse_entry_record } from '../../wasm/e2e/doxland_e2e.js';
import { memoryKeyStore } from '../test/keystore';
import { fromHex, loadE2eWasm, queue, toHex } from '../test/vectors';
import { decodeBase64Url, encodeBase64Url } from './base64url';
import { currentSession, deriveAccount, importVault, openEntry, rootBytes, sealEntry, unwrapVault, userBytes, wrapVault } from './keyring-crypto';

interface Derivation {
    readonly name: string;
    readonly username: string;
    readonly username_typed: string;
    readonly password: string;
    readonly proof: string;
    readonly vault_kek: string;
}

interface Wrap {
    readonly name: string;
    readonly user: string;
    readonly vault_kek: string;
    readonly vk: string;
    readonly nonce: string;
    readonly wrap: string;
}

interface Entry {
    readonly name: string;
    readonly user: string;
    readonly vault_key: string;
    readonly root_id: string;
    readonly nonce: string;
    readonly record: string;
    readonly armored: string;
    readonly ikm: string;
}

interface Negative {
    readonly case: string;
    readonly format: 'entry' | 'vault_wrap';
    readonly user: string;
    readonly root_id?: string;
    readonly vault_key?: string;
    readonly entry?: string;
    readonly vault_kek?: string;
    readonly wrap?: string;
}

const VECTORS = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../../../docs/vectors/account-v1.json'), 'utf8')) as {
    readonly derivations: readonly Derivation[];
    readonly vault_wraps: readonly Wrap[];
    readonly entries: readonly Entry[];
    readonly negative: readonly Negative[];
};

const subtle = crypto.subtle;

async function rawAes(hex: string, usages: KeyUsage[]): Promise<CryptoKey> {
    return subtle.importKey('raw', fromHex(hex), 'AES-GCM', false, usages);
}

async function sameKey(a: CryptoKey, b: CryptoKey): Promise<boolean> {
    const iv = new Uint8Array(12).fill(7);
    const data = new TextEncoder().encode('doxland keyring check');
    const left = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv }, a, data));
    const right = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv }, b, data));
    return toHex(left) === toHex(right);
}

beforeAll(() => {
    loadE2eWasm();
});

describe('account keys', () => {
    it('derives the proof and the vault key of every vector', async () => {
        for (const item of VECTORS.derivations) {
            const account = await deriveAccount(subtle, item.username_typed, item.password);
            expect(account.proof, item.name).toBe(item.proof);
            expect(await sameKey(await account.kek(['encrypt']), await rawAes(item.vault_kek, ['encrypt'])), item.name).toBe(true);
            const kek = await account.kek(['decrypt']);
            expect(kek.extractable).toBe(false);
            expect(kek.usages).toEqual(['decrypt']);
        }
    }, 120_000);

    it('refuses bad usernames and passwords before any work', async () => {
        await expect(deriveAccount(subtle, 'no spaces allowed', 'long enough password')).rejects.toMatchObject({ code: 'username' });
        await expect(deriveAccount(subtle, 'ab', 'long enough password')).rejects.toMatchObject({ code: 'username' });
        await expect(deriveAccount(subtle, 'ayla_dev', '')).rejects.toMatchObject({ code: 'password' });
        await expect(deriveAccount(subtle, 'ayla_dev', 'x'.repeat(4097))).rejects.toMatchObject({ code: 'password' });
    });
});

describe('vault wraps', () => {
    it('wraps and unwraps exactly like the vectors', async () => {
        for (const item of VECTORS.vault_wraps) {
            const wrap = await wrapVault(subtle, await rawAes(item.vault_kek, ['encrypt']), fromHex(item.vk), item.user, queue([fromHex(item.nonce)]));
            expect(toHex(decodeBase64Url(wrap) ?? new Uint8Array()), item.name).toBe(item.wrap);
            const vk = await unwrapVault(subtle, await rawAes(item.vault_kek, ['decrypt']), wrap, item.user);
            expect(toHex(vk), item.name).toBe(item.vk);
        }
    });

    it('fails every negative wrap the same way', async () => {
        for (const item of VECTORS.negative.filter((negative) => negative.format === 'vault_wrap')) {
            const wrap = encodeBase64Url(fromHex(item.wrap ?? ''));
            await expect(unwrapVault(subtle, await rawAes(item.vault_kek ?? '', ['decrypt']), wrap, item.user), item.case).rejects.toMatchObject({ code: 'decrypt' });
        }
        const good = VECTORS.vault_wraps[0];
        if (good === undefined) {
            throw new Error('no wrap');
        }
        await expect(unwrapVault(subtle, await rawAes(good.vault_kek, ['decrypt']), 'short', good.user)).rejects.toMatchObject({ code: 'decrypt' });
    });
});

describe('keyring entries', () => {
    it('opens and seals every vector entry byte for byte', async () => {
        for (const item of VECTORS.entries) {
            const vault = await importVault(subtle, fromHex(item.vault_key));
            const root = fromHex(item.root_id);
            const view = await openEntry(subtle, vault, item.user, root, item.armored);
            try {
                expect(toHex(view.ikm()), item.name).toBe(item.ikm);
            } finally {
                view.free();
            }
            const record = parse_entry_record(fromHex(item.record));
            try {
                const secret = { mode: record.mode, key: record.key().length === 0 ? null : record.key(), argon: record.argon().length === 0 ? null : record.argon(), anchor: record.anchor().length === 0 ? null : record.anchor(), revision: record.revision, titleRecord: record.title_record() };
                const armored = await sealEntry(subtle, vault, item.user, root, secret, queue([fromHex(item.nonce)]));
                expect(armored, item.name).toBe(item.armored);
            } finally {
                record.free();
            }
        }
    });

    it('fails every negative entry as one generic failure', async () => {
        for (const item of VECTORS.negative.filter((negative) => negative.format === 'entry')) {
            const vault = await importVault(subtle, fromHex(item.vault_key ?? ''));
            const bytes = fromHex(item.entry ?? '');
            const armored = encodeBase64Url(bytes);
            await expect(openEntry(subtle, vault, item.user, fromHex(item.root_id ?? ''), armored), item.case).rejects.toMatchObject({ code: 'decrypt' });
        }
    });

    it('reads users and roots strictly', () => {
        expect(toHex(userBytes('0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b'))).toBe('0192f3c45d6e7f809a1b2c3d4e5f6a7b');
        expect(() => userBytes('0192F3C4-5D6E-7F80-9A1B-2C3D4E5F6A7B')).toThrow();
        expect(() => userBytes('0192f3c45d6e7f809a1b2c3d4e5f6a7b')).toThrow();
        expect(rootBytes(encodeBase64Url(new Uint8Array(32).fill(1)))).toHaveLength(32);
        expect(() => rootBytes(encodeBase64Url(new Uint8Array(31)))).toThrow();
        expect(() => rootBytes('!'.repeat(43))).toThrow();
    });
});

describe('session records', () => {
    it('keeps a session only for its marker, user and lifetime, and drops stale pending keys', async () => {
        const store = memoryKeyStore();
        const key = await importVault(subtle, crypto.getRandomValues(new Uint8Array(32)));
        const marker = 'm'.repeat(43);
        const user = '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7b';
        await store.put('session', { key, expires: 2000, marker, user });
        await store.put('pending', { key, expires: 500, marker: null, user: null });
        expect(await currentSession(store, marker, user, 1000)).toBe(key);
        expect(store.records.has('pending')).toBe(false);
        expect(await currentSession(store, marker, '0192f3c4-5d6e-7f80-9a1b-2c3d4e5f6a7c', 1000)).toBeNull();
        expect(store.records.has('session')).toBe(false);
        await store.put('session', { key, expires: 2000, marker, user });
        expect(await currentSession(store, 'n'.repeat(43), user, 1000)).toBeNull();
        await store.put('session', { key, expires: 2000, marker, user });
        expect(await currentSession(store, marker, user, 2000)).toBeNull();
    });
});
