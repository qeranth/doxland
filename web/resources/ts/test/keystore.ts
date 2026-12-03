import type { KeyStore, StoredKey, StoreName } from '../lib/keyring-crypto';

export interface MemoryKeyStore extends KeyStore {
    readonly records: Map<StoreName, StoredKey>;
}

export function memoryKeyStore(): MemoryKeyStore {
    const records = new Map<StoreName, StoredKey>();
    return {
        records,
        get: (name) => Promise.resolve(records.get(name) ?? null),
        put: (name, record) => {
            records.set(name, record);
            return Promise.resolve();
        },
        remove: (name) => {
            records.delete(name);
            return Promise.resolve();
        },
    };
}
