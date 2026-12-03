import { decodeBase64Url, encodeBase64Url } from './base64url';

export const DM_DB = 'doxland-dm';
export const DM_DB_VERSION = 1;
const RECORDS = 'records';
const SALT_LEN = 32;
const NONCE_LEN = 12;
const MAX_RECORD_BYTES = 4_194_304;
export const STORES = ['device', 'identity', 'sessions', 'seen', 'crews', 'outbox', 'messages', 'photos', 'deferred', 'groups', 'group_sessions', 'group_outbound', 'group_pending', 'group_messages'] as const;

export type StoreName = (typeof STORES)[number];

export interface SealedRecord {
    readonly user: string;
    readonly store: StoreName;
    readonly id: string;
    readonly v: number;
    readonly device: string;
    readonly salt: Uint8Array<ArrayBuffer>;
    readonly nonce: Uint8Array<ArrayBuffer>;
    readonly ct: Uint8Array<ArrayBuffer>;
}

export interface Labels {
    info(user: Uint8Array, store: StoreName, id: string): Uint8Array;
    aad(user: Uint8Array, device: Uint8Array, store: StoreName, id: string, version: number): Uint8Array;
}

export interface RecordBackend {
    get(user: string, store: StoreName, id: string): Promise<SealedRecord | null>;
    list(user: string, store: StoreName, prefix: string): Promise<SealedRecord[]>;
    swap(record: SealedRecord, expected: number): Promise<boolean>;
    remove(user: string, store: StoreName, id: string): Promise<void>;
    clear(user: string): Promise<void>;
}

export class StoreConflict extends Error {
    constructor() {
        super('conflict');
        this.name = 'StoreConflict';
    }
}

export class StoreUnreadable extends Error {
    constructor() {
        super('unreadable');
        this.name = 'StoreUnreadable';
    }
}

export interface Stored<T> {
    readonly v: number;
    readonly value: T;
}

export function encodeValue(value: unknown): Uint8Array<ArrayBuffer> {
    return new TextEncoder().encode(
        JSON.stringify(value, (_key, item: unknown) => (item instanceof Uint8Array ? { $b: encodeBase64Url(item) } : typeof item === 'bigint' ? { $n: item.toString() } : item)),
    );
}

export function decodeValue(bytes: Uint8Array): unknown {
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes), (_key, item: unknown) => {
        if (typeof item === 'object' && item !== null && !Array.isArray(item)) {
            const keys = Object.keys(item);
            const b: unknown = Reflect.get(item, '$b');
            const n: unknown = Reflect.get(item, '$n');
            if (keys.length === 1 && typeof b === 'string') {
                const decoded = decodeBase64Url(b);
                if (decoded === null) {
                    throw new StoreUnreadable();
                }
                return decoded;
            }
            if (keys.length === 1 && typeof n === 'string' && /^[0-9]{1,20}$/.test(n)) {
                return BigInt(n);
            }
        }
        return item;
    });
}

function hkdf(salt: Uint8Array, info: Uint8Array): HkdfParams {
    return { name: 'HKDF', hash: 'SHA-256', salt: Uint8Array.from(salt), info: Uint8Array.from(info) };
}

export class DeviceStore {
    constructor(
        private readonly backend: RecordBackend,
        private readonly subtle: SubtleCrypto,
        private readonly vault: CryptoKey,
        private readonly user: Uint8Array<ArrayBuffer>,
        private readonly userText: string,
        private readonly labels: Labels,
        private readonly random: (length: number) => Uint8Array<ArrayBuffer>,
    ) {}

    private async key(store: StoreName, id: string, salt: Uint8Array, usage: 'encrypt' | 'decrypt'): Promise<CryptoKey> {
        return this.subtle.deriveKey(hkdf(salt, this.labels.info(this.user, store, id)), this.vault, { name: 'AES-GCM', length: 256 }, false, [usage]);
    }

    private async open<T>(record: SealedRecord, read: (value: unknown) => T | null): Promise<Stored<T>> {
        const device = decodeBase64Url(record.device);
        if (device === null || device.length !== 16 || record.salt.length !== SALT_LEN || record.nonce.length !== NONCE_LEN || record.ct.length > MAX_RECORD_BYTES) {
            throw new StoreUnreadable();
        }
        let plain: Uint8Array<ArrayBuffer>;
        try {
            const key = await this.key(record.store, record.id, record.salt, 'decrypt');
            plain = new Uint8Array(await this.subtle.decrypt({ name: 'AES-GCM', iv: record.nonce, additionalData: Uint8Array.from(this.labels.aad(this.user, device, record.store, record.id, record.v)), tagLength: 128 }, key, record.ct));
        } catch {
            throw new StoreUnreadable();
        }
        try {
            const value = read(decodeValue(plain));
            if (value === null) {
                throw new StoreUnreadable();
            }
            return { v: record.v, value };
        } catch {
            throw new StoreUnreadable();
        } finally {
            plain.fill(0);
        }
    }

    async get<T>(store: StoreName, id: string, read: (value: unknown) => T | null): Promise<Stored<T> | null> {
        const record = await this.backend.get(this.userText, store, id);
        return record === null ? null : this.open(record, read);
    }

    async list<T>(store: StoreName, prefix: string, read: (value: unknown) => T | null): Promise<(Stored<T> & { readonly id: string })[]> {
        const records = await this.backend.list(this.userText, store, prefix);
        const out: (Stored<T> & { readonly id: string })[] = [];
        for (const record of records) {
            try {
                out.push({ id: record.id, ...(await this.open(record, read)) });
            } catch {
                continue;
            }
        }
        return out;
    }

    async put(store: StoreName, id: string, device: Uint8Array, value: unknown, expected: number): Promise<number> {
        const v = expected + 1;
        const salt = this.random(SALT_LEN);
        const nonce = this.random(NONCE_LEN);
        const plain = encodeValue(value);
        try {
            const key = await this.key(store, id, salt, 'encrypt');
            const ct = new Uint8Array(await this.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: Uint8Array.from(this.labels.aad(this.user, device, store, id, v)), tagLength: 128 }, key, plain));
            const swapped = await this.backend.swap({ user: this.userText, store, id, v, device: encodeBase64Url(device), salt, nonce, ct }, expected);
            if (!swapped) {
                throw new StoreConflict();
            }
            return v;
        } finally {
            plain.fill(0);
        }
    }

    remove(store: StoreName, id: string): Promise<void> {
        return this.backend.remove(this.userText, store, id);
    }

    clear(): Promise<void> {
        return this.backend.clear(this.userText);
    }
}

function request<T>(run: IDBRequest<T>): Promise<T> {
    return new Promise((resolve, reject) => {
        run.addEventListener('success', () => {
            resolve(run.result);
        });
        run.addEventListener('error', () => {
            reject(new StoreUnreadable());
        });
    });
}

function done(transaction: IDBTransaction): Promise<void> {
    return new Promise((resolve, reject) => {
        transaction.addEventListener('complete', () => {
            resolve();
        });
        transaction.addEventListener('abort', () => {
            reject(new StoreConflict());
        });
        transaction.addEventListener('error', () => {
            reject(new StoreUnreadable());
        });
    });
}

function bytesOf(value: unknown, length: number | null): Uint8Array<ArrayBuffer> | null {
    if (!(value instanceof Uint8Array) || !(value.buffer instanceof ArrayBuffer)) {
        return null;
    }
    return length === null || value.length === length ? new Uint8Array(value) : null;
}

export function readSealed(value: unknown): SealedRecord | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const user: unknown = Reflect.get(value, 'user');
    const store: unknown = Reflect.get(value, 'store');
    const id: unknown = Reflect.get(value, 'id');
    const v: unknown = Reflect.get(value, 'v');
    const device: unknown = Reflect.get(value, 'device');
    const salt = bytesOf(Reflect.get(value, 'salt'), SALT_LEN);
    const nonce = bytesOf(Reflect.get(value, 'nonce'), NONCE_LEN);
    const ct = bytesOf(Reflect.get(value, 'ct'), null);
    if (typeof user !== 'string' || typeof store !== 'string' || !(STORES as readonly string[]).includes(store) || typeof id !== 'string' || typeof v !== 'number' || !Number.isSafeInteger(v) || v < 1 || typeof device !== 'string' || salt === null || nonce === null || ct === null) {
        return null;
    }
    return { user, store: store as StoreName, id, v, device, salt, nonce, ct };
}

export function indexedRecords(factory: IDBFactory): RecordBackend {
    let opened: Promise<IDBDatabase> | null = null;
    const db = (): Promise<IDBDatabase> => {
        opened ??= new Promise((resolve, reject) => {
            const open = factory.open(DM_DB, DM_DB_VERSION);
            open.addEventListener('upgradeneeded', () => {
                if (!open.result.objectStoreNames.contains(RECORDS)) {
                    open.result.createObjectStore(RECORDS, { keyPath: ['user', 'store', 'id'] });
                }
            });
            open.addEventListener('success', () => {
                resolve(open.result);
            });
            open.addEventListener('error', () => {
                reject(new StoreUnreadable());
            });
        });
        return opened;
    };
    return {
        get: async (user, store, id) => readSealed(await request((await db()).transaction(RECORDS, 'readonly').objectStore(RECORDS).get([user, store, id]))),
        list: async (user, store, prefix) => {
            const range = IDBKeyRange.bound([user, store, prefix], [user, store, `${prefix}\uffff`]);
            const values = await request((await db()).transaction(RECORDS, 'readonly').objectStore(RECORDS).getAll(range));
            return values.map(readSealed).filter((item): item is SealedRecord => item !== null);
        },
        swap: async (record, expected) => {
            const transaction = (await db()).transaction(RECORDS, 'readwrite');
            const objects = transaction.objectStore(RECORDS);
            const finished = done(transaction);
            const current = readSealed(await request(objects.get([record.user, record.store, record.id])));
            if ((current?.v ?? 0) !== expected) {
                transaction.abort();
                await finished.catch(() => undefined);
                return false;
            }
            objects.put(record);
            await finished;
            return true;
        },
        remove: async (user, store, id) => {
            const transaction = (await db()).transaction(RECORDS, 'readwrite');
            transaction.objectStore(RECORDS).delete([user, store, id]);
            await done(transaction);
        },
        clear: async (user) => {
            const transaction = (await db()).transaction(RECORDS, 'readwrite');
            transaction.objectStore(RECORDS).delete(IDBKeyRange.bound([user, '', ''], [user, '\uffff', '\uffff']));
            await done(transaction);
        },
    };
}
