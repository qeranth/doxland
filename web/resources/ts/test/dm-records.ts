import type { RecordBackend, SealedRecord } from '../lib/dm-store';

export function memoryRecords(): RecordBackend & { readonly size: () => number; readonly raw: () => SealedRecord[] } {
    const rows = new Map<string, SealedRecord>();
    const key = (user: string, store: string, id: string): string => JSON.stringify([user, store, id]);
    return {
        size: () => rows.size,
        raw: () => [...rows.values()],
        get: (user, store, id) => Promise.resolve(rows.get(key(user, store, id)) ?? null),
        list: (user, store, prefix) =>
            Promise.resolve(
                [...rows.values()]
                    .filter((row) => row.user === user && row.store === store && row.id.startsWith(prefix))
                    .sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)),
            ),
        swap: (record, expected) => {
            const current = rows.get(key(record.user, record.store, record.id));
            if ((current?.v ?? 0) !== expected) {
                return Promise.resolve(false);
            }
            rows.set(key(record.user, record.store, record.id), record);
            return Promise.resolve(true);
        },
        remove: (user, store, id) => {
            rows.delete(key(user, store, id));
            return Promise.resolve();
        },
        clear: (user) => {
            for (const [name, row] of rows) {
                if (row.user === user) {
                    rows.delete(name);
                }
            }
            return Promise.resolve();
        },
    };
}
