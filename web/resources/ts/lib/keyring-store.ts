export type StoreName = 'pending' | 'session';

export interface StoredKey {
    readonly key: CryptoKey;
    readonly expires: number;
    readonly marker: string | null;
    readonly user: string | null;
}

export interface KeyStore {
    get(name: StoreName): Promise<StoredKey | null>;
    put(name: StoreName, record: StoredKey): Promise<void>;
    remove(name: StoreName): Promise<void>;
}

export async function currentSession(store: KeyStore, marker: string, user: string, now: number): Promise<CryptoKey | null> {
    const pending = await store.get('pending');
    if (pending !== null && pending.expires <= now) {
        await store.remove('pending');
    }
    const session = await store.get('session');
    if (session === null) {
        return null;
    }
    if (session.expires <= now || session.marker !== marker || session.user !== user) {
        await store.remove('session');
        return null;
    }
    return session.key;
}

const DB_NAME = 'doxland-keys';
const DB_VERSION = 1;
const RECORD = 'current';

function request<T>(run: IDBRequest<T>): Promise<T> {
    return new Promise((resolve, reject) => {
        run.addEventListener('success', () => {
            resolve(run.result);
        });
        run.addEventListener('error', () => {
            reject(new Error('storage'));
        });
    });
}

function storedKey(value: unknown): StoredKey | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const key: unknown = Reflect.get(value, 'key');
    const expires: unknown = Reflect.get(value, 'expires');
    const marker: unknown = Reflect.get(value, 'marker');
    const user: unknown = Reflect.get(value, 'user');
    if (!(key instanceof CryptoKey) || key.extractable || typeof expires !== 'number' || !Number.isFinite(expires) || (marker !== null && typeof marker !== 'string') || (user !== null && typeof user !== 'string')) {
        return null;
    }
    return { key, expires, marker, user };
}

export function indexedStore(factory: IDBFactory): KeyStore {
    let opened: Promise<IDBDatabase> | null = null;
    const db = (): Promise<IDBDatabase> => {
        opened ??= new Promise((resolve, reject) => {
            const open = factory.open(DB_NAME, DB_VERSION);
            open.addEventListener('upgradeneeded', () => {
                for (const name of ['pending', 'session']) {
                    if (!open.result.objectStoreNames.contains(name)) {
                        open.result.createObjectStore(name);
                    }
                }
            });
            open.addEventListener('success', () => {
                resolve(open.result);
            });
            open.addEventListener('error', () => {
                reject(new Error('storage'));
            });
        });
        return opened;
    };
    const store = async (name: StoreName, mode: IDBTransactionMode): Promise<IDBObjectStore> => (await db()).transaction(name, mode).objectStore(name);
    return {
        get: async (name) => storedKey(await request((await store(name, 'readonly')).get(RECORD))),
        put: async (name, record) => {
            await request((await store(name, 'readwrite')).put(record, RECORD));
        },
        remove: async (name) => {
            await request((await store(name, 'readwrite')).delete(RECORD));
        },
    };
}
