import { describe, expect, it } from 'vitest';

import { memoryRecords } from '../test/dm-records';
import { parseFromWorker, parseResult, parseTask, parseToWorker } from './dm-protocol';
import { decodeValue, DeviceStore, encodeValue, StoreConflict, StoreUnreadable, type Labels, type SealedRecord } from './dm-store';

const USER = '0b0e7b3c-5d1f-4a7e-9c2d-3f4e5a6b7c8d';
const DEVICE = Uint8Array.from({ length: 16 }, (_, index) => index + 1);
const text = new TextEncoder();
const labels: Labels = {
    info: (_user, store, id) => text.encode(`info|${store}|${id}`),
    aad: (_user, device, store, id, version) => text.encode(`aad|${Array.from(device).join('.')}|${store}|${id}|${String(version)}`),
};

async function store(): Promise<{ readonly store: DeviceStore; readonly backend: ReturnType<typeof memoryRecords> }> {
    const vk = await crypto.subtle.importKey('raw', crypto.getRandomValues(new Uint8Array(32)), 'HKDF', false, ['deriveKey']);
    const backend = memoryRecords();
    return { store: new DeviceStore(backend, crypto.subtle, vk, Uint8Array.from({ length: 16 }), USER, labels, (length) => crypto.getRandomValues(new Uint8Array(length))), backend };
}

const asObject = (value: unknown): Record<string, unknown> | null => (typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : null);

describe('the sealed device store (BROWSER §12.1)', () => {
    it('round-trips values with bytes and big integers and keeps nothing readable at rest', async () => {
        const { store: devices, backend } = await store();
        const marker = 'secret-marker-7f3a';
        const v = await devices.put('messages', 'peer/1', DEVICE, { text: marker, pickle: Uint8Array.of(1, 2, 3), floor: 12n }, 0);
        expect(v).toBe(1);
        const read = await devices.get('messages', 'peer/1', asObject);
        expect(read?.v).toBe(1);
        expect(read?.value['text']).toBe(marker);
        expect(read?.value['pickle']).toEqual(Uint8Array.of(1, 2, 3));
        expect(read?.value['floor']).toBe(12n);
        const raw = JSON.stringify(backend.raw().map((row) => Array.from(row.ct)));
        expect(raw.includes(marker)).toBe(false);
        expect(new TextDecoder().decode(backend.raw()[0]?.ct ?? new Uint8Array(0)).includes(marker)).toBe(false);
    });

    it('refuses a write that lost a compare-and-set and a record moved to another id or version', async () => {
        const { store: devices, backend } = await store();
        await devices.put('sessions', 'a', DEVICE, { n: 1 }, 0);
        await expect(devices.put('sessions', 'a', DEVICE, { n: 2 }, 0)).rejects.toBeInstanceOf(StoreConflict);
        await devices.put('sessions', 'a', DEVICE, { n: 2 }, 1);
        const row = backend.raw()[0];
        if (row === undefined) {
            throw new Error('no row');
        }
        const moved: SealedRecord = { ...row, id: 'b' };
        await backend.swap(moved, 0);
        await expect(devices.get('sessions', 'b', asObject)).rejects.toBeInstanceOf(StoreUnreadable);
        const replayed: SealedRecord = { ...row, v: 1 };
        await backend.remove(USER, 'sessions', 'a');
        await backend.swap(replayed, 0);
        await expect(devices.get('sessions', 'a', asObject)).rejects.toBeInstanceOf(StoreUnreadable);
        await expect(devices.get('sessions', 'a', () => null)).rejects.toBeInstanceOf(StoreUnreadable);
    });

    it('lists a prefix in order, skipping records that do not open, and clears an account', async () => {
        const { store: devices, backend } = await store();
        await devices.put('messages', 'p/2', DEVICE, { n: 2 }, 0);
        await devices.put('messages', 'p/1', DEVICE, { n: 1 }, 0);
        await devices.put('messages', 'q/1', DEVICE, { n: 3 }, 0);
        const row = backend.raw().find((item) => item.id === 'p/2');
        if (row !== undefined) {
            row.ct[0] = (row.ct[0] ?? 0) ^ 1;
        }
        const listed = await devices.list('messages', 'p/', asObject);
        expect(listed.map((item) => item.id)).toEqual(['p/1']);
        await devices.clear();
        expect(backend.size()).toBe(0);
    });

    it('encodes values canonically', () => {
        expect(decodeValue(encodeValue({ a: Uint8Array.of(255), b: 3n, c: 'x' }))).toEqual({ a: Uint8Array.of(255), b: 3n, c: 'x' });
        expect(() => decodeValue(text.encode('{"$b":"***"}'))).toThrow();
    });
});

describe('dm worker messages', () => {
    const vault = { user: USER, marker: 'M'.repeat(43), now: 1 };

    it('accepts only well-formed tasks', () => {
        expect(parseToWorker({ type: 'task', vault, me: 'ayla_dev', task: { kind: 'setup' } })).not.toBeNull();
        expect(parseToWorker({ type: 'task', vault, me: 'ayla dev', task: { kind: 'setup' } })).toBeNull();
        expect(parseTask({ kind: 'send', to: 'zoe_writes', text: 'hi', photoSet: null, photos: [], clientId: USER })).not.toBeNull();
        expect(parseTask({ kind: 'send', to: '../x', text: 'hi', photoSet: null, photos: [], clientId: USER })).toBeNull();
        expect(parseTask({ kind: 'report', peer: USER, ids: Array.from({ length: 11 }, () => 'a'.repeat(32)) })).toBeNull();
        expect(parseTask({ kind: 'crew_sync', tag: 'ink', crew: USER, rotationDue: false })).not.toBeNull();
        expect(parseTask({ kind: 'crew_sync', tag: 'INK', crew: USER, rotationDue: false })).toBeNull();
        expect(parseTask({ kind: 'unknown' })).toBeNull();
    });

    it('keeps network requests from the worker inside the message routes', () => {
        expect(parseFromWorker({ type: 'net', id: 1, method: 'GET', path: '/j/dm/identity', body: null })).not.toBeNull();
        expect(parseFromWorker({ type: 'net', id: 1, method: 'GET', path: '/account/delete', body: null })).toBeNull();
        expect(parseFromWorker({ type: 'net', id: 1, method: 'PATCH', path: '/j/dm/identity', body: null })).toBeNull();
        expect(parseFromWorker({ type: 'net', id: 1, method: 'GET', path: '/j/dm//x', body: null })).toBeNull();
        expect(parseFromWorker({ type: 'failed', code: 'dm_locked' })).toEqual({ type: 'failed', code: 'dm_locked' });
    });

    it('accepts only results of the documented shapes', () => {
        expect(parseResult({ kind: 'safety', number: '1'.repeat(60), verified: false, changed: true })).not.toBeNull();
        expect(parseResult({ kind: 'safety', number: '1'.repeat(59), verified: false, changed: true })).toBeNull();
        expect(parseResult({ kind: 'crew_key', fragment: `k2=${'A'.repeat(43)}` })).not.toBeNull();
        expect(parseResult({ kind: 'crew_key', fragment: 'p2=abc' })).toBeNull();
        expect(parseResult({ kind: 'history', messages: [{ id: 'a'.repeat(32), mine: true, seq: null, sentAt: 1, minute: null, text: 'x', photoSet: null, state: 'sending', clientId: USER }], changed: false, paused: false })).not.toBeNull();
        expect(parseResult({ kind: 'history', messages: [{ id: 'a'.repeat(32), mine: true, seq: null, sentAt: 1, minute: null, text: 'x', photoSet: null, state: 'odd', clientId: USER }], changed: false, paused: false })).toBeNull();
    });
});
