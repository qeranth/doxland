import type * as Glue from 'virtual:doxland-messages-glue';

import { decodeBase64Url, encodeBase64Url } from './base64url';
import { DeviceStore, type Labels, type RecordBackend } from './dm-store';
import type { DmMessage, DmResult, DmTask, DmVault, NetMethod, ReportItem } from './dm-protocol';
import { GroupRunner, type GroupHost } from './group-tasks';
import { bytesField, DAY_MS, day, DmFailure, errorCode, hex, intField, own, release, same, stringField, unhex, uuidBytes, uuidText, wasm, ZERO_DEVICE } from './dm-util';

export { DmFailure, hex, unhex, uuidBytes, uuidText } from './dm-util';

export type DmGlue = typeof Glue;

export interface NetReply {
    readonly status: number;
    readonly body: unknown;
}

export interface DmContext {
    readonly glue: DmGlue;
    readonly subtle: SubtleCrypto;
    readonly random: (length: number) => Uint8Array<ArrayBuffer>;
    readonly net: (method: NetMethod, path: string, body?: unknown) => Promise<NetReply>;
    readonly backend: RecordBackend;
    readonly vaultKey: (vault: DmVault) => Promise<CryptoKey | null>;
    readonly lock: <T>(name: string, run: () => Promise<T>) => Promise<T>;
    readonly now: () => number;
}

export const ONE_TIME_TARGET = 50;

function emptyLog(log: Glue.CrewLog): boolean {
    try {
        log.seq();
        return false;
    } catch {
        return true;
    }
}
export const ONE_TIME_FLOOR = 20;
export const FALLBACK_DAYS = 7;
export const STALE_DEVICE_DAYS = 60;
export const SEEN_DAYS = 60;
export const MAX_SESSIONS = 5;
export const MAX_DEVICES = 5;
export const EPOCH_ATTEMPTS = 3;
const DXOK_LEN = 102;
const ROSTER_ENTRY = 84;
export const DEFERRED_DAYS = 30;
export const MAX_DEFERRED = 20;
const REGISTER_ATTEMPTS = 3;

interface PendingRegistration {
    readonly ik: string;
    readonly sk: string;
    readonly roster: string;
    readonly version: number;
    readonly oneTime: readonly string[];
    readonly fallback: string;
}

interface DeviceRecord {
    readonly id: Uint8Array<ArrayBuffer>;
    readonly pickle: Uint8Array<ArrayBuffer>;
    readonly fallbackDay: number;
    readonly pending?: PendingRegistration | null;
}

interface Deferred {
    readonly to: string;
    readonly peer: string;
    readonly messageId: string;
    readonly writtenAt: number;
}

interface Pin {
    readonly username: string;
    readonly aik: Uint8Array<ArrayBuffer>;
    readonly version: number;
    readonly floor: bigint;
    readonly verified: boolean;
    readonly changed: boolean;
    readonly pending: Uint8Array<ArrayBuffer> | null;
    readonly pendingVersion: number;
}

interface SessionEntry {
    readonly id: string;
    readonly pickle: Uint8Array<ArrayBuffer>;
    readonly used: number;
}

interface StoredMessage {
    readonly id: string;
    readonly mine: boolean;
    readonly seq: number | null;
    readonly sentAt: number;
    readonly minute: number | null;
    readonly text: string | null;
    readonly photoSet: Uint8Array<ArrayBuffer> | null;
    readonly state: DmMessage['state'];
    readonly clientId: string | null;
    readonly record: Uint8Array<ArrayBuffer> | null;
    readonly fk: Uint8Array<ArrayBuffer> | null;
    readonly cf: Uint8Array<ArrayBuffer> | null;
    readonly rt: Uint8Array<ArrayBuffer> | null;
    readonly fromDevice: string | null;
    readonly toDevice: string | null;
}

interface Outbox {
    readonly to: string;
    readonly peer: string;
    readonly messageId: string;
    readonly cf: Uint8Array<ArrayBuffer>;
    readonly envelopes: readonly { readonly device: string; readonly dxdm: Uint8Array<ArrayBuffer> }[];
    readonly photos: readonly unknown[];
}

interface RosterDevice {
    readonly id: Uint8Array<ArrayBuffer>;
    readonly ik: Uint8Array<ArrayBuffer>;
    readonly sk: Uint8Array<ArrayBuffer>;
    readonly addedDay: number;
}

function shaped<T extends Record<string, unknown>>(value: unknown, keys: readonly (keyof T & string)[]): T | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    return keys.every((key) => Object.hasOwn(value, key)) ? (value as T) : null;
}

const readPending = (value: unknown): boolean => {
    if (value === undefined || value === null) {
        return true;
    }
    const data = shaped<Record<string, unknown>>(value, ['ik', 'sk', 'roster', 'version', 'oneTime', 'fallback']);
    return data !== null && typeof data['ik'] === 'string' && typeof data['sk'] === 'string' && typeof data['roster'] === 'string' && typeof data['version'] === 'number' && Array.isArray(data['oneTime']) && data['oneTime'].every((key) => typeof key === 'string') && typeof data['fallback'] === 'string';
};

const readDevice = (value: unknown): DeviceRecord | null => {
    const data = shaped<{ id: unknown; pickle: unknown; fallbackDay: unknown }>(value, ['id', 'pickle', 'fallbackDay']);
    return data !== null && data.id instanceof Uint8Array && data.id.length === 16 && data.pickle instanceof Uint8Array && typeof data.fallbackDay === 'number' && readPending(Reflect.get(data, 'pending')) ? (data as unknown as DeviceRecord) : null;
};

const readDeferred = (value: unknown): Deferred | null => {
    const data = shaped<Record<string, unknown>>(value, ['to', 'peer', 'messageId', 'writtenAt']);
    return data !== null && typeof data['to'] === 'string' && typeof data['peer'] === 'string' && typeof data['messageId'] === 'string' && typeof data['writtenAt'] === 'number' ? (data as unknown as Deferred) : null;
};

const readPin = (value: unknown): Pin | null => {
    const data = shaped<{ username: unknown; aik: unknown; version: unknown; floor: unknown; verified: unknown; changed: unknown; pending: unknown; pendingVersion: unknown }>(value, ['username', 'aik', 'version', 'floor', 'verified', 'changed', 'pending', 'pendingVersion']);
    return data !== null &&
        typeof data.username === 'string' &&
        data.aik instanceof Uint8Array &&
        typeof data.version === 'number' &&
        typeof data.floor === 'bigint' &&
        typeof data.verified === 'boolean' &&
        typeof data.changed === 'boolean' &&
        (data.pending === null || data.pending instanceof Uint8Array) &&
        typeof data.pendingVersion === 'number'
        ? (data as unknown as Pin)
        : null;
};

const readSessions = (value: unknown): SessionEntry[] | null => (Array.isArray(value) && value.every((item) => shaped<{ id: unknown; pickle: unknown; used: unknown }>(item, ['id', 'pickle', 'used']) !== null) ? (value as SessionEntry[]) : null);

const readSeen = (value: unknown): Record<string, number> | null => (typeof value === 'object' && value !== null && !Array.isArray(value) && Object.values(value).every((item) => typeof item === 'number') ? (value as Record<string, number>) : null);

const readMessage = (value: unknown): StoredMessage | null => {
    const data = shaped<Record<string, unknown>>(value, ['id', 'mine', 'seq', 'sentAt', 'minute', 'text', 'photoSet', 'state', 'clientId', 'record', 'fk', 'cf', 'rt', 'fromDevice', 'toDevice']);
    return data !== null && typeof data['id'] === 'string' && typeof data['mine'] === 'boolean' && typeof data['state'] === 'string' ? (data as unknown as StoredMessage) : null;
};

const readOutbox = (value: unknown): Outbox | null => {
    const data = shaped<Record<string, unknown>>(value, ['to', 'peer', 'messageId', 'cf', 'envelopes', 'photos']);
    return data !== null && typeof data['to'] === 'string' && Array.isArray(data['envelopes']) ? (data as unknown as Outbox) : null;
};

export function labelsOf(glue: DmGlue): Labels {
    return {
        info: (user, store, id) => glue.store_info(user, store, id),
        aad: (user, device, store, id, version) => glue.store_aad(user, device, store, id, BigInt(version)),
    };
}

class DmRunner implements GroupHost {
    readonly user: Uint8Array<ArrayBuffer>;
    private deviceRecord: { readonly v: number; readonly value: DeviceRecord } | null = null;
    private device: Glue.Device | null = null;
    private readonly rosters = new Map<string, RosterDevice[]>();
    private readonly peers = new Map<string, { readonly user: string; readonly username: string }>();
    private ownName = '';

    constructor(
        private readonly context: DmContext,
        readonly store: DeviceStore,
        readonly vault: DmVault,
        private readonly vk: CryptoKey,
    ) {
        this.user = uuidBytes(vault.user);
    }

    get glue(): DmGlue {
        return this.context.glue;
    }

    now(): number {
        return this.context.now();
    }

    async ownDevices(): Promise<readonly RosterDevice[]> {
        return (await this.ownAccount()).devices;
    }

    async accountDevices(user: string, username: string, dxid: Uint8Array, roster: Uint8Array): Promise<readonly RosterDevice[]> {
        return (await this.verifyAccount(user, username, dxid, roster)).devices;
    }

    async call(method: NetMethod, path: string, body?: unknown): Promise<NetReply> {
        const reply = await this.context.net(method, path, body);
        if (reply.status === 0 || reply.status === 429 || reply.status >= 500) {
            throw new DmFailure(reply.status === 429 ? errorCode(reply.body) : 'network');
        }
        return reply;
    }

    async ok(method: NetMethod, path: string, body?: unknown): Promise<unknown> {
        const reply = await this.call(method, path, body);
        if (reply.status < 200 || reply.status > 299) {
            throw new DmFailure(errorCode(reply.body));
        }
        return reply.body;
    }

    random(length: number): Uint8Array<ArrayBuffer> {
        const out = this.context.random(length);
        if (out.length !== length || out.every((byte) => byte === 0)) {
            throw new DmFailure('entropy');
        }
        return out;
    }

    private async aikKey(info: Uint8Array, usage: 'encrypt' | 'decrypt'): Promise<CryptoKey> {
        return this.context.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: this.user, info: own(info) }, this.vk, { name: 'AES-GCM', length: 256 }, false, [usage]);
    }

    private async openIdentity(dxid: Uint8Array, aki1: Uint8Array): Promise<{ readonly identity: Glue.Identity; readonly view: Glue.DxidView }> {
        const view = wasm(() => this.glue.dxid_parse(dxid, this.user), 'dm_identity');
        const sealed = wasm(() => this.glue.aki1_parse(aki1), 'dm_identity');
        let secrets: Uint8Array<ArrayBuffer> | null = null;
        try {
            if (sealed.aik_version() !== view.aik_version()) {
                throw new DmFailure('dm_identity');
            }
            const key = await this.aikKey(view.aki1_info(), 'decrypt');
            try {
                secrets = new Uint8Array(await this.context.subtle.decrypt({ name: 'AES-GCM', iv: own(sealed.nonce()), additionalData: own(view.aki1_aad()), tagLength: 128 }, key, own(sealed.ciphertext())));
            } catch {
                throw new DmFailure('dm_identity');
            }
            const opened = secrets;
            return { identity: wasm(() => this.glue.Identity.open(view, opened), 'dm_identity'), view };
        } catch (error) {
            release(view);
            throw error;
        } finally {
            secrets?.fill(0);
            release(sealed);
        }
    }

    private async draftIdentity(version: number): Promise<{ readonly dxid: Uint8Array<ArrayBuffer>; readonly aki1: Uint8Array<ArrayBuffer> }> {
        const seed = this.random(32);
        const secret = this.random(32);
        const draft = wasm(() => new this.glue.IdentityDraft(this.user, version, seed, secret), 'dm_identity');
        seed.fill(0);
        secret.fill(0);
        let plain: Uint8Array<ArrayBuffer> | null = null;
        try {
            plain = own(draft.aki1_plaintext());
            const key = await this.aikKey(draft.aki1_info(), 'encrypt');
            const nonce = this.random(12);
            const ct = new Uint8Array(await this.context.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: own(draft.aki1_aad()), tagLength: 128 }, key, plain));
            return { dxid: own(draft.dxid()), aki1: own(wasm(() => draft.aki1_assemble(nonce, ct), 'dm_identity')) };
        } finally {
            plain?.fill(0);
            release(draft);
        }
    }

    async loadDevice(): Promise<Glue.Device | null> {
        if (this.device !== null) {
            return this.device;
        }
        const stored = await this.store.get('device', 'self', readDevice);
        if (stored === null) {
            return null;
        }
        this.deviceRecord = stored;
        this.device = wasm(() => this.glue.Device.restore(this.user, stored.value.id, stored.value.pickle), 'dm_identity');
        return this.device;
    }

    deviceId(): Uint8Array<ArrayBuffer> {
        const record = this.deviceRecord;
        if (record === null) {
            throw new DmFailure('dm_no_device');
        }
        return record.value.id;
    }

    async saveDevice(fallbackDay?: number): Promise<void> {
        const device = this.device;
        if (device === null) {
            return;
        }
        const id = this.deviceRecord?.value.id ?? this.random(16);
        const value: DeviceRecord = { id, pickle: own(device.pickle()), fallbackDay: fallbackDay ?? this.deviceRecord?.value.fallbackDay ?? day(this.context.now()), pending: this.deviceRecord?.value.pending ?? null };
        const v = await this.store.put('device', 'self', ZERO_DEVICE, value, this.deviceRecord?.v ?? 0);
        this.deviceRecord = { v, value };
    }

    private rosterDevices(view: Glue.RosterView): RosterDevice[] {
        const out: RosterDevice[] = [];
        const count = view.count();
        for (let index = 0; index < count; index += 1) {
            out.push({ id: own(view.device_id(index)), ik: own(view.ik(index)), sk: own(view.sk(index)), addedDay: view.added_day(index) });
        }
        return out;
    }

    private async pinned(user: string): Promise<{ readonly v: number; readonly value: Pin } | null> {
        return this.store.get('identity', user, readPin);
    }

    private async verifyAccount(user: string, username: string, dxid: Uint8Array, roster: Uint8Array): Promise<{ readonly pin: Pin; readonly devices: RosterDevice[] }> {
        const userBytes = uuidBytes(user);
        const view = wasm(() => this.glue.dxid_parse(dxid, userBytes), 'dm_identity');
        try {
            const aik = own(view.aik_pub());
            const version = view.aik_version();
            const stored = await this.pinned(user);
            const previous = stored?.value ?? null;
            const keyChanged = previous !== null && (!same(previous.aik, aik) || previous.version !== version);
            if (keyChanged && previous.verified) {
                const held = previous.pending !== null && same(previous.pending, aik) && previous.pendingVersion === version;
                if (!held) {
                    await this.store.put('identity', user, ZERO_DEVICE, { ...previous, changed: true, pending: aik, pendingVersion: version }, stored?.v ?? 0);
                }
                return { pin: { ...previous, changed: true, pending: aik, pendingVersion: version }, devices: [] };
            }
            const floor = keyChanged ? 0n : (previous?.floor ?? 0n);
            const rosterView = wasm(() => this.glue.roster_verify(roster, userBytes, aik, version, floor), 'dm_roster');
            try {
                const pin: Pin = { username, aik, version, floor: rosterView.version(), verified: keyChanged ? false : (previous?.verified ?? false), changed: keyChanged || (previous?.changed ?? false), pending: null, pendingVersion: 0 };
                if (previous === null || keyChanged || rosterView.version() > previous.floor || previous.username !== username) {
                    await this.store.put('identity', user, ZERO_DEVICE, pin, stored?.v ?? 0);
                }
                const devices = this.rosterDevices(rosterView);
                this.rosters.set(user, devices);
                return { pin, devices };
            } finally {
                release(rosterView);
            }
        } finally {
            release(view);
        }
    }

    private async ownAccount(): Promise<{ readonly body: unknown; readonly devices: RosterDevice[] }> {
        const body = await this.ok('GET', '/j/dm/identity');
        const identity: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
        if (identity === null) {
            throw new DmFailure('dm_identity');
        }
        const { devices } = await this.verifyAccount(this.vault.user, '', bytesField(identity, 'dxid'), bytesField(identity, 'roster'));
        return { body: identity, devices };
    }

    private async peerAccount(username: string): Promise<{ readonly user: string; readonly pin: Pin; readonly devices: RosterDevice[] }> {
        const body = await this.ok('GET', `/j/dm/users/${username}/identity`);
        const user = stringField(body, 'user_id', /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
        const verified = await this.verifyAccount(user, username, bytesField(body, 'dxid'), bytesField(body, 'roster'));
        this.peers.set(user, { user, username });
        return { user, ...verified };
    }

    private rosterBytes(devices: readonly RosterDevice[]): Uint8Array<ArrayBuffer> {
        const out = new Uint8Array(devices.length * ROSTER_ENTRY);
        devices.forEach((device, index) => {
            const offset = index * ROSTER_ENTRY;
            out.set(device.id, offset);
            out.set(device.ik, offset + 16);
            out.set(device.sk, offset + 48);
            new DataView(out.buffer).setUint32(offset + 80, device.addedDay);
        });
        return out;
    }

    private prekeys(bytes: Uint8Array): string[] {
        const out: string[] = [];
        for (let offset = 0; offset + DXOK_LEN <= bytes.length; offset += DXOK_LEN) {
            out.push(encodeBase64Url(bytes.subarray(offset, offset + DXOK_LEN)));
        }
        return out;
    }

    async setup(): Promise<DmResult> {
        const body = await this.ok('GET', '/j/dm/identity');
        let identityBody: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
        let opened: { readonly identity: Glue.Identity; readonly view: Glue.DxidView } | null = null;
        try {
            if (identityBody === null || identityBody === undefined) {
                const draft = await this.draftIdentity(1);
                await this.ok('POST', '/j/dm/identity', { dxid: encodeBase64Url(draft.dxid), aki1: encodeBase64Url(draft.aki1) });
                identityBody = { aik_version: 1, roster_version: 0, dxid: encodeBase64Url(draft.dxid), aki1: encodeBase64Url(draft.aki1), roster: null, devices: [] };
            }
            const current = await this.openIdentity(bytesField(identityBody, 'dxid'), bytesField(identityBody, 'aki1'));
            opened = current;
            const aikVersion = current.view.aik_version();
            const aik = own(current.view.aik_pub());
            const devicesListed: unknown = Reflect.get(identityBody as object, 'devices');
            const listed = Array.isArray(devicesListed) ? devicesListed : [];
            const rosterVersion = intField(identityBody, 'roster_version');
            const rosterValue: unknown = Reflect.get(identityBody as object, 'roster');
            const roster = rosterValue === null || rosterVersion === 0 ? [] : this.rosterDevices(wasm(() => this.glue.roster_verify(bytesField(identityBody, 'roster'), this.user, aik, aikVersion, 0n), 'dm_roster'));
            const device = await this.loadDevice();
            const today = day(this.context.now());
            if (device !== null && this.deviceRecord?.value.pending) {
                return await this.finishRegistration(current.identity, aikVersion, today);
            }
            if (device !== null) {
                const id = uuidText(this.deviceId());
                const entry = listed.find((item: unknown) => typeof item === 'object' && item !== null && Reflect.get(item, 'device') === id);
                if (entry === undefined || !roster.some((item) => same(item.id, this.deviceId()))) {
                    await this.store.clear();
                    this.device = null;
                    this.deviceRecord = null;
                    return { kind: 'ready', device: null, notice: 'removed' };
                }
                await this.maintain(entry, today, current.identity, aikVersion, roster, listed, rosterVersion);
                return { kind: 'ready', device: id, notice: 'none' };
            }
            if (roster.length >= MAX_DEVICES) {
                return { kind: 'ready', device: null, notice: 'full' };
            }
            const id = this.random(16);
            const created = wasm(() => this.glue.Device.create(this.user, id), 'dm_identity');
            this.device = created;
            const devices = [...roster, { id, ik: own(created.ik()), sk: own(created.sk()), addedDay: today }];
            const signed = wasm(() => current.identity.sign_roster(this.glue.roster_build(this.user, aikVersion, BigInt(rosterVersion + 1), this.rosterBytes(devices))), 'dm_roster');
            const pending: PendingRegistration = {
                ik: encodeBase64Url(created.ik()),
                sk: encodeBase64Url(created.sk()),
                roster: encodeBase64Url(signed),
                version: rosterVersion + 1,
                oneTime: this.prekeys(created.one_time_keys(ONE_TIME_TARGET)),
                fallback: encodeBase64Url(created.fallback_key()),
            };
            const value: DeviceRecord = { id, pickle: own(created.pickle()), fallbackDay: today, pending };
            const v = await this.store.put('device', 'self', ZERO_DEVICE, value, 0);
            this.deviceRecord = { v, value };
            const result = await this.finishRegistration(current.identity, aikVersion, today);
            return result.kind === 'ready' && result.device !== null && roster.length > 0 ? { ...result, notice: 'device_added' } : result;
        } finally {
            release(opened?.identity, opened?.view);
        }
    }

    private async finishRegistration(identity: Glue.Identity, aikVersion: number, today: number): Promise<DmResult> {
        const record = this.deviceRecord;
        const device = this.device;
        if (record === null || device === null || record.value.pending === undefined || record.value.pending === null) {
            throw new DmFailure('dm_no_device');
        }
        const id = record.value.id;
        let pending = record.value.pending;
        for (let attempt = 0; attempt < REGISTER_ATTEMPTS; attempt += 1) {
            const listed = await this.ownRoster(aikVersion);
            if (listed.devices.some((item) => same(item.id, id) && same(item.ik, device.ik()) && same(item.sk, device.sk()))) {
                return await this.activate(today);
            }
            const reply = await this.call('POST', '/j/dm/devices', { device: uuidText(id), ik: pending.ik, sk: pending.sk, roster: pending.roster, one_time_keys: pending.oneTime, fallback: pending.fallback });
            if (reply.status >= 200 && reply.status <= 299) {
                return await this.activate(today);
            }
            const code = errorCode(reply.body);
            if (code === 'dm_device_conflict') {
                await this.store.clear();
                this.device = null;
                this.deviceRecord = null;
                throw new DmFailure(code);
            }
            if (code !== 'version_conflict') {
                throw new DmFailure(code);
            }
            const fresh = await this.ownRoster(aikVersion);
            const others = fresh.devices.filter((item) => !same(item.id, id));
            if (others.length >= MAX_DEVICES) {
                await this.store.clear();
                this.device = null;
                this.deviceRecord = null;
                return { kind: 'ready', device: null, notice: 'full' };
            }
            const devices = [...others, { id, ik: own(device.ik()), sk: own(device.sk()), addedDay: today }];
            const signed = wasm(() => identity.sign_roster(this.glue.roster_build(this.user, aikVersion, BigInt(fresh.version + 1), this.rosterBytes(devices))), 'dm_roster');
            pending = { ...pending, roster: encodeBase64Url(signed), version: fresh.version + 1 };
            const value: DeviceRecord = { ...record.value, pending };
            const v = await this.store.put('device', 'self', ZERO_DEVICE, value, this.deviceRecord?.v ?? 0);
            this.deviceRecord = { v, value };
        }
        throw new DmFailure('version_conflict');
    }

    private async ownRoster(aikVersion: number): Promise<{ readonly version: number; readonly devices: RosterDevice[] }> {
        const body = await this.ok('GET', '/j/dm/identity');
        const identity: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
        if (identity === null || identity === undefined) {
            throw new DmFailure('dm_identity');
        }
        const version = intField(identity, 'roster_version');
        if (version === 0 || Reflect.get(identity as object, 'roster') === null) {
            return { version, devices: [] };
        }
        const view = wasm(() => this.glue.dxid_parse(bytesField(identity, 'dxid'), this.user), 'dm_identity');
        let aik: Uint8Array<ArrayBuffer>;
        try {
            aik = own(view.aik_pub());
        } finally {
            release(view);
        }
        const roster = wasm(() => this.glue.roster_verify(bytesField(identity, 'roster'), this.user, aik, aikVersion, 0n), 'dm_roster');
        try {
            return { version, devices: this.rosterDevices(roster) };
        } finally {
            release(roster);
        }
    }

    private async activate(today: number): Promise<DmResult> {
        const record = this.deviceRecord;
        const device = this.device;
        if (record === null || device === null) {
            throw new DmFailure('dm_no_device');
        }
        device.mark_published();
        const value: DeviceRecord = { id: record.value.id, pickle: own(device.pickle()), fallbackDay: record.value.fallbackDay || today, pending: null };
        const v = await this.store.put('device', 'self', ZERO_DEVICE, value, record.v);
        this.deviceRecord = { v, value };
        return { kind: 'ready', device: uuidText(value.id), notice: 'none' };
    }

    private async maintain(entry: unknown, today: number, identity: Glue.Identity, aikVersion: number, current: readonly RosterDevice[], listed: readonly unknown[], rosterVersion: number): Promise<void> {
        const device = this.device;
        if (device === null) {
            return;
        }
        const id = uuidText(this.deviceId());
        const remaining = intField(entry, 'one_time_keys', 10_000);
        if (remaining < ONE_TIME_FLOOR) {
            const keys = this.prekeys(device.one_time_keys(ONE_TIME_TARGET - remaining));
            await this.saveDevice();
            await this.ok('POST', `/j/dm/devices/${id}/keys`, { one_time_keys: keys });
            device.mark_published();
            await this.saveDevice();
        }
        if (today - (this.deviceRecord?.value.fallbackDay ?? today) >= FALLBACK_DAYS) {
            const fallback = encodeBase64Url(device.fallback_key());
            await this.saveDevice();
            await this.ok('POST', `/j/dm/devices/${id}/fallback`, { fallback });
            device.mark_published();
            await this.saveDevice(today);
        }
        const stale = listed.flatMap((item: unknown) => {
            const other = typeof item === 'object' && item !== null ? Reflect.get(item, 'device') : null;
            const seen = typeof item === 'object' && item !== null ? Reflect.get(item, 'last_fetch_day') : null;
            return typeof other === 'string' && other !== id && typeof seen === 'number' && today - seen > STALE_DEVICE_DAYS ? [other] : [];
        });
        if (stale.length === 0) {
            return;
        }
        const kept = current.filter((item) => !stale.includes(uuidText(item.id)));
        const roster = wasm(() => identity.sign_roster(this.glue.roster_build(this.user, aikVersion, BigInt(rosterVersion + 1), this.rosterBytes(kept))), 'dm_roster');
        await this.ok('PUT', '/j/dm/roster', { roster: encodeBase64Url(roster), version: rosterVersion });
        for (const other of stale) {
            await this.ok('DELETE', `/j/dm/devices/${other}`);
        }
    }

    private async sessionsFor(device: string): Promise<{ readonly v: number; readonly list: SessionEntry[] }> {
        const stored = await this.store.get('sessions', device, readSessions);
        return { v: stored?.v ?? 0, list: stored?.value ?? [] };
    }

    private async saveSessions(device: string, previous: number, list: SessionEntry[]): Promise<number> {
        const kept = [...list].sort((a, b) => b.used - a.used).slice(0, MAX_SESSIONS);
        return this.store.put('sessions', device, this.deviceId(), kept, previous);
    }

    private async bundle(username: string, target: RosterDevice): Promise<Glue.Session> {
        const device = this.device;
        if (device === null) {
            throw new DmFailure('dm_no_device');
        }
        const body = await this.ok('GET', `/j/dm/users/${username}/devices/${uuidText(target.id)}/bundle`);
        const owner = this.peerOf(username);
        const prekey = wasm(() => this.glue.prekey_verify(bytesField(body, 'prekey', 102, 102), uuidBytes(owner), target.id, target.sk), 'dm_prekey');
        try {
            const key = own(prekey.key());
            return wasm(() => device.outbound(target.ik, key), 'dm_prekey');
        } finally {
            release(prekey);
        }
    }

    private peerOf(username: string): string {
        if (username === this.ownName) {
            return this.vault.user;
        }
        const found = [...this.peers.values()].find((item) => item.username === username);
        if (found === undefined) {
            throw new DmFailure('dm_header');
        }
        return found.user;
    }

    private async encryptFor(username: string, target: RosterDevice, plaintext: Uint8Array, fresh: boolean): Promise<Uint8Array<ArrayBuffer>> {
        const key = uuidText(target.id);
        const stored = await this.sessionsFor(key);
        const list = fresh ? [] : [...stored.list];
        let session: Glue.Session;
        let entry = list[0];
        if (entry === undefined) {
            session = await this.bundle(username, target);
        } else {
            const pickle = entry.pickle;
            session = wasm(() => this.glue.Session.restore(pickle), 'dm_session');
        }
        try {
            const body = own(wasm(() => session.encrypt(plaintext), 'decrypt'));
            const now = this.context.now();
            entry = { id: session.session_id(), pickle: own(session.pickle()), used: now };
            const next = [entry, ...list.filter((item) => item.id !== entry?.id)];
            await this.saveSessions(key, stored.v, next);
            const type = body[0] ?? 255;
            return own(wasm(() => this.glue.dxdm_build(type, this.deviceId(), body.subarray(1)), 'dm_header'));
        } finally {
            release(session);
        }
    }

    private async messageKey(peer: string, id: string): Promise<{ readonly v: number; readonly value: StoredMessage } | null> {
        return this.store.get('messages', `${peer}/${id}`, readMessage);
    }

    private async saveMessage(peer: string, message: StoredMessage): Promise<void> {
        const previous = await this.messageKey(peer, message.id);
        await this.store.put('messages', `${peer}/${message.id}`, this.deviceId(), message, previous?.v ?? 0);
    }

    async send(task: Extract<DmTask, { kind: 'send' | 'resend' }>, username: string): Promise<DmResult> {
        if ((await this.loadDevice()) === null) {
            throw new DmFailure('dm_no_device');
        }
        this.ownName = username;
        const peer = await this.peerAccount(task.to);
        if (peer.pin.changed && peer.pin.verified) {
            throw new DmFailure('dm_paused');
        }
        const mine = await this.ownAccount();
        const myId = this.deviceId();
        const outboxStored = await this.store.get('outbox', task.clientId, readOutbox);
        let outbox: Outbox;
        let message: StoredMessage;
        if (outboxStored !== null) {
            outbox = outboxStored.value;
            const found = await this.messageKey(outbox.peer, outbox.messageId);
            if (found === null) {
                throw new DmFailure('dm_header');
            }
            message = found.value;
        } else {
            if (task.kind !== 'send') {
                throw new DmFailure('dm_header');
            }
            const deferred = await this.store.get('deferred', task.clientId, readDeferred);
            const messageId = deferred === null ? this.random(16) : unhex(deferred.value.messageId);
            const sentAt = deferred?.value.writtenAt ?? this.context.now();
            const record = own(
                wasm(
                    () => (task.photoSet === null ? this.glue.record_text(messageId, this.user, uuidBytes(peer.user), BigInt(sentAt), task.text) : this.glue.record_photos(messageId, this.user, uuidBytes(peer.user), BigInt(sentAt), task.text, task.photoSet)),
                    'dm_too_long',
                ),
            );
            const fk = this.random(32);
            const cf = own(this.glue.frank(fk, record));
            message = { id: hex(messageId), mine: true, seq: null, sentAt, minute: null, text: task.text, photoSet: task.photoSet, state: 'sending', clientId: task.clientId, record, fk, cf, rt: null, fromDevice: uuidText(myId), toDevice: null };
            outbox = { to: task.to, peer: peer.user, messageId: message.id, cf, envelopes: [], photos: task.photos };
        }
        for (let attempt = 0; attempt < 4; attempt += 1) {
            const targets = [...peer.devices.map((device) => ({ username: task.to, device })), ...mine.devices.filter((device) => !same(device.id, myId)).map((device) => ({ username, device }))];
            const record = message.record;
            const fk = message.fk;
            if (record === null || fk === null) {
                throw new DmFailure('dm_header');
            }
            const plaintext = own(wasm(() => this.glue.plaintext_seal(fk, record), 'dm_header'));
            const envelopes = [];
            for (const target of targets) {
                const id = uuidText(target.device.id);
                const existing = outbox.envelopes.find((item) => item.device === id);
                envelopes.push(existing ?? { device: id, dxdm: await this.encryptFor(target.username, target.device, plaintext, false) });
            }
            plaintext.fill(0);
            outbox = { ...outbox, envelopes };
            const previous = await this.store.get('outbox', task.clientId, readOutbox);
            await this.store.put('outbox', task.clientId, myId, outbox, previous?.v ?? 0);
            await this.saveMessage(outbox.peer, message);
            const reply = await this.context.net('POST', '/j/dm/send', {
                to: outbox.to,
                client_id: task.clientId,
                c_f: encodeBase64Url(outbox.cf),
                envelopes: envelopes.map((item) => ({ device: item.device, dxdm: encodeBase64Url(item.dxdm) })),
                photos: outbox.photos,
            });
            if (reply.status >= 200 && reply.status <= 299) {
                message = { ...message, state: 'sent', seq: intField(reply.body, 'seq'), minute: intField(reply.body, 'minute') };
                await this.saveMessage(outbox.peer, message);
                await this.store.remove('outbox', task.clientId);
                await this.store.remove('deferred', task.clientId);
                return { kind: 'sent', id: message.id, state: 'sent', code: null };
            }
            const code = reply.status === 0 || reply.status >= 500 ? 'network' : errorCode(reply.body);
            if (code === 'dm_devices_changed') {
                const refreshedPeer = await this.peerAccount(task.to);
                const refreshedMine = await this.ownAccount();
                peer.devices.splice(0, peer.devices.length, ...refreshedPeer.devices);
                mine.devices.splice(0, mine.devices.length, ...refreshedMine.devices);
                const live = new Set([...peer.devices, ...mine.devices].map((device) => uuidText(device.id)));
                outbox = { ...outbox, envelopes: outbox.envelopes.filter((item) => live.has(item.device)) };
                continue;
            }
            if (code === 'dm_state_reused') {
                const device = stringField(reply.body, 'device', /^[0-9a-f-]{36}$/);
                const stored = await this.sessionsFor(device);
                await this.store.put('sessions', device, myId, [], stored.v);
                outbox = { ...outbox, envelopes: outbox.envelopes.filter((item) => item.device !== device) };
                continue;
            }
            message = { ...message, state: 'failed' };
            await this.saveMessage(outbox.peer, message);
            if (code !== 'network' && code !== 'rate_limited') {
                await this.store.remove('outbox', task.clientId);
            }
            return { kind: 'sent', id: message.id, state: 'failed', code };
        }
        return { kind: 'sent', id: message.id, state: 'failed', code: 'dm_devices_changed' };
    }

    private async seen(): Promise<{ readonly v: number; readonly ids: Record<string, number> }> {
        const stored = await this.store.get('seen', 'all', readSeen);
        return { v: stored?.v ?? 0, ids: stored?.value ?? {} };
    }

    private async openCopy(item: unknown, ownDevices: readonly RosterDevice[], seen: Record<string, number>): Promise<{ readonly peer: string; readonly message: StoredMessage }> {
        const device = this.device;
        if (device === null) {
            throw new DmFailure('dm_no_device');
        }
        const fromUser = stringField(item, 'from_user', /^[0-9a-f-]{36}$/);
        const fromDevice = stringField(item, 'from_device', /^[0-9a-f-]{36}$/);
        const withName = stringField(item, 'with', /^[A-Za-z0-9_]{3,24}$/);
        const self = fromUser === this.vault.user;
        const roster = self ? ownDevices : this.rosters.get(fromUser) ?? (await this.peerAccount(withName)).devices;
        const sender = roster.find((entry) => uuidText(entry.id) === fromDevice);
        if (sender === undefined) {
            throw new DmFailure('dm_header');
        }
        const view = wasm(() => this.glue.dxdm_parse(bytesField(item, 'dxdm', 27, 22_042)), 'dm_header');
        let plaintext: Uint8Array<ArrayBuffer> | null = null;
        try {
            if (uuidText(view.sender_device()) !== fromDevice) {
                throw new DmFailure('dm_header');
            }
            const sessions = await this.sessionsFor(fromDevice);
            const list = [...sessions.list].sort((a, b) => b.used - a.used);
            const olm = own(view.olm());
            const type = view.olm_type();
            let used: Glue.Session | null = null;
            if (type === 0) {
                if (!same(view.prekey_identity(), sender.ik)) {
                    throw new DmFailure('dm_header');
                }
                const id = view.prekey_session_id();
                const known = list.find((entry) => entry.id === id);
                if (known !== undefined) {
                    used = this.glue.Session.restore(known.pickle);
                    plaintext = own(wasm(() => used?.decrypt(type, olm) ?? new Uint8Array(0), 'decrypt'));
                } else if (seen[id] !== undefined) {
                    throw new DmFailure('dm_session');
                } else {
                    const inbound = wasm(() => device.inbound(sender.ik, olm), 'dm_session');
                    try {
                        used = inbound.session();
                        plaintext = own(inbound.plaintext());
                        seen[id] = day(this.context.now());
                    } finally {
                        release(inbound);
                    }
                }
            } else {
                for (const entry of list) {
                    const candidate = this.glue.Session.restore(entry.pickle);
                    try {
                        plaintext = own(candidate.decrypt(type, olm));
                        used = candidate;
                        break;
                    } catch {
                        release(candidate);
                    }
                }
                if (used === null || plaintext === null) {
                    throw new DmFailure('decrypt');
                }
            }
            const session = used;
            if (session === null || plaintext === null) {
                throw new DmFailure('decrypt');
            }
            const entry: SessionEntry = { id: session.session_id(), pickle: own(session.pickle()), used: this.context.now() };
            release(session);
            await this.saveSessions(fromDevice, sessions.v, [entry, ...list.filter((item) => item.id !== entry.id)]);
            const opened = wasm(() => this.glue.plaintext_open(plaintext ?? new Uint8Array(0)), 'decrypt');
            try {
                const fk = own(opened.fk());
                const record = own(opened.record());
                const cf = bytesField(item, 'c_f', 32, 32);
                if (!this.glue.frank_check(fk, record, cf)) {
                    throw new DmFailure('dm_frank');
                }
                const parsed = wasm(() => this.glue.record_parse(record), 'dm_header');
                try {
                    const from = uuidText(parsed.from_user());
                    const to = uuidText(parsed.to_user());
                    if (from !== fromUser || (!self && to !== this.vault.user) || (self && to === this.vault.user)) {
                        throw new DmFailure('dm_header');
                    }
                    const peer = self ? to : from;
                    const set = own(parsed.photo_set());
                    return {
                        peer,
                        message: {
                            id: hex(parsed.message_id()),
                            mine: self,
                            seq: intField(item, 'seq'),
                            sentAt: Number(parsed.sent_at()),
                            minute: intField(item, 'minute'),
                            text: parsed.text(),
                            photoSet: set.length === 0 ? null : set,
                            state: self ? 'sent' : 'received',
                            clientId: null,
                            record,
                            fk,
                            cf,
                            rt: bytesField(item, 'rt', 32, 32),
                            fromDevice,
                            toDevice: uuidText(this.deviceId()),
                        },
                    };
                } finally {
                    release(parsed);
                }
            } finally {
                release(opened);
            }
        } finally {
            plaintext?.fill(0);
            release(view);
        }
    }

    async defer(task: Extract<DmTask, { kind: 'defer' }>): Promise<DmResult> {
        if ((await this.loadDevice()) === null) {
            throw new DmFailure('dm_no_device');
        }
        const waiting = (await this.store.list('deferred', '', readDeferred)).filter((item) => item.value.to === task.to);
        if (waiting.length >= Math.min(task.limit, MAX_DEFERRED)) {
            throw new DmFailure('dm_deferred_full');
        }
        if (waiting.some((item) => item.id === task.clientId)) {
            throw new DmFailure('dm_header');
        }
        const writtenAt = this.context.now();
        const messageId = hex(this.random(16));
        await this.saveMessage(task.peer, { id: messageId, mine: true, seq: null, sentAt: writtenAt, minute: null, text: task.text, photoSet: null, state: 'waiting', clientId: task.clientId, record: null, fk: null, cf: null, rt: null, fromDevice: uuidText(this.deviceId()), toDevice: null });
        await this.store.put('deferred', task.clientId, this.deviceId(), { to: task.to, peer: task.peer, messageId, writtenAt } satisfies Deferred, 0);
        return { kind: 'sent', id: messageId, state: 'waiting', code: null };
    }

    async drop(peer: string, id: string): Promise<DmResult> {
        const stored = await this.messageKey(peer, id);
        if (stored === null || !stored.value.mine || (stored.value.state !== 'failed' && stored.value.state !== 'waiting')) {
            throw new DmFailure('dm_header');
        }
        if (stored.value.clientId !== null) {
            await this.store.remove('deferred', stored.value.clientId);
            await this.store.remove('outbox', stored.value.clientId);
        }
        await this.store.remove('messages', `${peer}/${id}`);
        return { kind: 'done' };
    }

    async keep(username: string): Promise<DmResult> {
        const ready = await this.setup();
        if (ready.kind !== 'ready' || ready.device === null) {
            return ready;
        }
        this.ownName = username;
        for (const entry of await this.store.list('outbox', '', readOutbox)) {
            await this.send({ kind: 'resend', to: entry.value.to, clientId: entry.id }, username).catch(() => null);
        }
        const deferred = await this.store.list('deferred', '', readDeferred);
        const peers = new Map<string, (typeof deferred)[number][]>();
        for (const item of deferred) {
            peers.set(item.value.to, [...(peers.get(item.value.to) ?? []), item]);
        }
        const cutoff = this.context.now() - DEFERRED_DAYS * DAY_MS;
        for (const [to, items] of peers) {
            const live: typeof items = [];
            for (const item of items) {
                if (item.value.writtenAt >= cutoff) {
                    live.push(item);
                    continue;
                }
                const stored = await this.messageKey(item.value.peer, item.value.messageId);
                if (stored !== null) {
                    await this.saveMessage(item.value.peer, { ...stored.value, state: 'failed' });
                }
                await this.store.remove('deferred', item.id);
            }
            if (live.length === 0) {
                continue;
            }
            const reply = await this.call('GET', `/j/dm/with/${to}`);
            const state: unknown = reply.status === 200 && typeof reply.body === 'object' && reply.body !== null ? Reflect.get(reply.body, 'state') : null;
            if (state !== 'ready') {
                continue;
            }
            for (const item of live.sort((a, b) => a.value.writtenAt - b.value.writtenAt)) {
                const stored = await this.messageKey(item.value.peer, item.value.messageId);
                if (stored === null || stored.value.text === null) {
                    await this.store.remove('deferred', item.id);
                    continue;
                }
                await this.send({ kind: 'send', to, text: stored.value.text, photoSet: null, photos: [], clientId: item.id }, username).catch(() => null);
            }
        }
        return ready;
    }

    async receive(username: string): Promise<DmResult> {
        if ((await this.loadDevice()) === null) {
            return { kind: 'received', peers: [], count: 0 };
        }
        this.ownName = username;
        const id = uuidText(this.deviceId());
        const reply = await this.call('GET', `/j/dm/pending/${id}`);
        if (reply.status === 410) {
            await this.store.clear();
            throw new DmFailure('dm_device_removed');
        }
        if (reply.status !== 200) {
            throw new DmFailure(errorCode(reply.body));
        }
        const items: unknown = Reflect.get(reply.body as object, 'items');
        if (!Array.isArray(items) || items.length > 100) {
            throw new DmFailure('dm_header');
        }
        if (items.length === 0) {
            return { kind: 'received', peers: [], count: 0 };
        }
        const mine = await this.ownAccount();
        const seen = await this.seen();
        const ids: string[] = [];
        const peers = new Set<string>();
        for (const item of items) {
            const copyId = stringField(item, 'id', /^[0-9a-f-]{36}$/);
            ids.push(copyId);
            try {
                const opened = await this.openCopy(item, mine.devices, seen.ids);
                peers.add(opened.peer);
                await this.saveMessage(opened.peer, opened.message);
            } catch {
                const peerUser = typeof item === 'object' && item !== null ? Reflect.get(item, 'from_user') : null;
                if (typeof peerUser === 'string' && /^[0-9a-f-]{36}$/.test(peerUser) && peerUser !== this.vault.user) {
                    peers.add(peerUser);
                    const seq = typeof Reflect.get(item as object, 'seq') === 'number' ? (Reflect.get(item as object, 'seq') as number) : null;
                    await this.saveMessage(peerUser, { id: hex(this.random(16)), mine: false, seq, sentAt: this.context.now(), minute: null, text: null, photoSet: null, state: 'unreadable', clientId: null, record: null, fk: null, cf: null, rt: null, fromDevice: null, toDevice: null });
                }
            }
        }
        const cutoff = day(this.context.now()) - SEEN_DAYS;
        const pruned = Object.fromEntries(Object.entries(seen.ids).filter(([, seenDay]) => seenDay >= cutoff));
        await this.store.put('seen', 'all', this.deviceId(), pruned, seen.v);
        await this.saveDevice();
        await this.ok('POST', `/j/dm/pending/${id}/ack`, { ids });
        return { kind: 'received', peers: [...peers], count: items.length };
    }

    async history(peer: string): Promise<DmResult> {
        const messages = await this.store.list('messages', `${peer}/`, readMessage);
        const pin = (await this.pinned(peer))?.value ?? null;
        const sorted = messages
            .map((item) => item.value)
            .sort((a, b) => (a.seq ?? Number.MAX_SAFE_INTEGER) - (b.seq ?? Number.MAX_SAFE_INTEGER) || a.sentAt - b.sentAt)
            .slice(-500)
            .map((item): DmMessage => ({ id: item.id, mine: item.mine, seq: item.seq, sentAt: item.sentAt, minute: item.minute, text: item.text, photoSet: item.photoSet, state: item.state, clientId: item.clientId }));
        return { kind: 'history', messages: sorted, changed: pin?.changed ?? false, paused: pin !== null && pin.changed && pin.verified };
    }

    async previews(peers: readonly string[]): Promise<DmResult> {
        const texts: (string | null)[] = [];
        for (const peer of peers) {
            const messages = await this.store.list('messages', `${peer}/`, readMessage);
            const last = messages.map((item) => item.value).sort((a, b) => (b.seq ?? Number.MAX_SAFE_INTEGER) - (a.seq ?? Number.MAX_SAFE_INTEGER) || b.sentAt - a.sentAt)[0];
            texts.push(last?.text?.split('\n')[0]?.slice(0, 200) ?? null);
        }
        return { kind: 'previews', texts };
    }

    async safety(username: string, mark: 'show' | 'verify' | 'confirm'): Promise<DmResult> {
        const peer = await this.peerAccount(username);
        if ((await this.pinned(this.vault.user)) === null) {
            await this.ownAccount();
        }
        const ownPin = (await this.pinned(this.vault.user))?.value ?? null;
        const stored = await this.pinned(peer.user);
        if (stored === null || ownPin === null) {
            throw new DmFailure('dm_identity');
        }
        let pin = stored.value;
        if (mark === 'verify') {
            pin = { ...pin, verified: true };
        } else if (mark === 'confirm') {
            pin = pin.pending === null ? { ...pin, changed: false } : { ...pin, aik: pin.pending, version: pin.pendingVersion, floor: 0n, verified: true, changed: false, pending: null, pendingVersion: 0 };
        }
        if (pin !== stored.value) {
            await this.store.put('identity', peer.user, ZERO_DEVICE, pin, stored.v);
        }
        const number = this.glue.safety_number(this.user, ownPin.aik, uuidBytes(peer.user), pin.pending ?? pin.aik);
        return { kind: 'safety', number, verified: pin.verified, changed: pin.changed };
    }

    async report(peer: string, ids: readonly string[]): Promise<DmResult> {
        const items: ReportItem[] = [];
        for (const id of ids) {
            const found = await this.messageKey(peer, id);
            const message = found?.value;
            if (message === undefined || message.mine || message.record === null || message.fk === null || message.cf === null || message.rt === null || message.seq === null || message.minute === null || message.fromDevice === null || message.toDevice === null) {
                continue;
            }
            items.push({ seq: message.seq, record: encodeBase64Url(message.record), fk: encodeBase64Url(message.fk), c_f: encodeBase64Url(message.cf), rt: encodeBase64Url(message.rt), from_device: message.fromDevice, to_device: message.toDevice, minute: message.minute });
        }
        if (items.length === 0) {
            throw new DmFailure('dm_report_empty');
        }
        return { kind: 'report', items };
    }

    async forget(): Promise<DmResult> {
        if ((await this.loadDevice()) !== null) {
            const id = this.deviceId();
            const body = await this.ok('GET', '/j/dm/identity');
            const identity: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
            if (identity !== null && identity !== undefined) {
                const opened = await this.openIdentity(bytesField(identity, 'dxid'), bytesField(identity, 'aki1'));
                try {
                    const version = intField(identity, 'roster_version');
                    const current = this.rosterDevices(wasm(() => this.glue.roster_verify(bytesField(identity, 'roster'), this.user, own(opened.view.aik_pub()), opened.view.aik_version(), 0n), 'dm_roster'));
                    const kept = current.filter((item) => !same(item.id, id));
                    const roster = wasm(() => opened.identity.sign_roster(this.glue.roster_build(this.user, opened.view.aik_version(), BigInt(version + 1), this.rosterBytes(kept))), 'dm_roster');
                    await this.ok('PUT', '/j/dm/roster', { roster: encodeBase64Url(roster), version });
                    await this.ok('DELETE', `/j/dm/devices/${uuidText(id)}`);
                } finally {
                    release(opened.identity, opened.view);
                }
            }
        }
        await this.store.clear();
        return { kind: 'done' };
    }

    async reset(): Promise<DmResult> {
        const body = await this.ok('GET', '/j/dm/identity');
        const identity: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
        const version = identity === null || identity === undefined ? 0 : intField(identity, 'aik_version', 0xffff_ffff);
        const draft = await this.draftIdentity(version + 1);
        await this.ok('POST', version === 0 ? '/j/dm/identity' : '/j/dm/identity/reset', { dxid: encodeBase64Url(draft.dxid), aki1: encodeBase64Url(draft.aki1) });
        await this.store.clear();
        this.device = null;
        this.deviceRecord = null;
        return this.setup();
    }


    async ownIdentity(): Promise<{ readonly identity: Glue.Identity; readonly view: Glue.DxidView }> {
        const body = await this.ok('GET', '/j/dm/identity');
        const identity: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'identity') : null;
        if (identity === null || identity === undefined) {
            throw new DmFailure('dm_identity');
        }
        return this.openIdentity(bytesField(identity, 'dxid'), bytesField(identity, 'aki1'));
    }

    private async crewKey(crew: Uint8Array, epoch: number, usage: 'encrypt' | 'decrypt'): Promise<CryptoKey> {
        return this.context.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: this.user, info: own(this.glue.akc1_info(crew, epoch)) }, this.vk, { name: 'AES-GCM', length: 256 }, false, [usage]);
    }

    private async sealCck(crew: Uint8Array, epoch: number, kid: Uint8Array, cck: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
        const key = await this.crewKey(crew, epoch, 'encrypt');
        const nonce = this.random(12);
        const ct = new Uint8Array(await this.context.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: own(this.glue.akc1_aad(this.user, crew, epoch, kid)), tagLength: 128 }, key, Uint8Array.from(cck)));
        return own(wasm(() => this.glue.akc1_assemble(epoch, nonce, ct), 'crew_key'));
    }

    private async openCck(crew: Uint8Array, akc1: Uint8Array, kid: Uint8Array): Promise<{ readonly epoch: number; readonly cck: Uint8Array<ArrayBuffer> }> {
        const view = wasm(() => this.glue.akc1_parse(akc1), 'crew_key');
        try {
            const epoch = view.epoch();
            const key = await this.crewKey(crew, epoch, 'decrypt');
            let cck: Uint8Array<ArrayBuffer>;
            try {
                cck = new Uint8Array(await this.context.subtle.decrypt({ name: 'AES-GCM', iv: own(view.nonce()), additionalData: own(this.glue.akc1_aad(this.user, crew, epoch, kid)), tagLength: 128 }, key, own(view.ciphertext())));
            } catch {
                throw new DmFailure('crew_key');
            }
            if (cck.length !== 32 || !same(this.glue.epoch_kid(cck, crew, epoch), kid)) {
                cck.fill(0);
                throw new DmFailure('crew_key');
            }
            return { epoch, cck };
        } finally {
            release(view);
        }
    }

    private async crewLog(tag: string, crew: Uint8Array): Promise<{ readonly log: Glue.CrewLog; readonly identities: Map<string, Uint8Array<ArrayBuffer>>; readonly admitted: Set<string> }> {
        const crewText = uuidText(crew);
        const stored = await this.store.get('crews', crewText, (value) => (value instanceof Uint8Array ? value : null));
        let log: Glue.CrewLog;
        let after = -1;
        if (stored === null) {
            log = new this.glue.CrewLog(crew);
        } else {
            log = wasm(() => this.glue.CrewLog.resume(stored.value), 'crew_log');
            after = Number(log.seq());
        }
        try {
            const body = await this.ok('GET', after < 0 ? `/j/dm/crews/${tag}/log` : `/j/dm/crews/${tag}/log/after/${String(after)}`);
            const entries: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'entries') : null;
            const listed = await this.ok('GET', `/j/dm/crews/${tag}/identities`);
            const rows: unknown = typeof listed === 'object' && listed !== null ? Reflect.get(listed, 'identities') : null;
            const identities = new Map<string, Uint8Array<ArrayBuffer>>();
            const admitted = new Set<string>();
            for (const row of Array.isArray(rows) ? rows : []) {
                const user = stringField(row, 'user', /^[0-9a-f-]{36}$/);
                identities.set(user, bytesField(row, 'dxid', 153, 153));
                if (stringField(row, 'state', /^(?:member|invitee|requester)$/) !== 'requester') {
                    admitted.add(user);
                }
            }
            if (!Array.isArray(entries) || entries.length > 20_000) {
                throw new DmFailure('crew_log');
            }
            for (const item of entries) {
                const entry = typeof item === 'string' ? decodeBase64Url(item) : null;
                if (entry === null || entry.length !== 231) {
                    throw new DmFailure('crew_log');
                }
                const action = entry[81] ?? 0;
                const subject = uuidText(entry.subarray(82, 98));
                const dxid = action === 1 || action === 2 || action === 6 ? identities.get(subject) : undefined;
                wasm(() => {
                    log.push(entry, dxid);
                }, 'crew_log');
            }
            if (entries.length > 0 || stored !== null) {
                await this.store.put('crews', crewText, ZERO_DEVICE, own(log.checkpoint()), stored?.v ?? 0);
            }
            return { log, identities, admitted };
        } catch (error) {
            release(log);
            throw error;
        }
    }

    private async crewKeys(tag: string, crew: Uint8Array, log: Glue.CrewLog): Promise<{ readonly current: number; readonly membership: number; readonly missing: readonly string[]; readonly kids: Map<number, Uint8Array<ArrayBuffer>>; readonly links: Map<number, Uint8Array<ArrayBuffer>>; readonly keys: Map<number, Uint8Array<ArrayBuffer>> }> {
        const body = await this.ok('GET', `/j/dm/crews/${tag}/epochs`);
        const rows: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'epochs') : null;
        const membership = intField(body, 'membership_v');
        const listed: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'missing') : null;
        const missing = (Array.isArray(listed) ? listed : []).filter((item): item is string => typeof item === 'string' && /^[0-9a-f-]{36}$/.test(item)).slice(0, 100);
        const kids = new Map<number, Uint8Array<ArrayBuffer>>();
        const links = new Map<number, Uint8Array<ArrayBuffer>>();
        let current = 0;
        for (const row of Array.isArray(rows) ? rows : []) {
            const view = wasm(() => this.glue.epoch_verify(bytesField(row, 'record', 130, 130), log), 'crew_epoch');
            try {
                const epoch = view.epoch();
                if (epoch !== current + 1) {
                    throw new DmFailure('crew_epoch');
                }
                current = epoch;
                kids.set(epoch, own(view.kid()));
                const link: unknown = Reflect.get(row as object, 'link');
                if (view.linked() && typeof link === 'string') {
                    links.set(epoch, bytesField(row, 'link', 60, 60));
                }
            } finally {
                release(view);
            }
        }
        const keys = new Map<number, Uint8Array<ArrayBuffer>>();
        const mine = await this.ok('GET', `/j/dm/crews/${tag}/keys/mine`);
        const rowsMine: unknown = typeof mine === 'object' && mine !== null ? Reflect.get(mine, 'keys') : null;
        for (const item of Array.isArray(rowsMine) ? rowsMine : []) {
            const akc1 = typeof item === 'string' ? decodeBase64Url(item) : null;
            if (akc1 === null || akc1.length !== 69) {
                continue;
            }
            const epoch = new DataView(akc1.buffer, akc1.byteOffset).getUint32(5);
            const kid = kids.get(epoch);
            if (kid === undefined) {
                continue;
            }
            const opened = await this.openCck(crew, akc1, kid).catch(() => null);
            if (opened !== null) {
                keys.set(opened.epoch, opened.cck);
            }
        }
        const grants = await this.ok('GET', `/j/dm/crews/${tag}/grants/mine`);
        const rowsGrant: unknown = typeof grants === 'object' && grants !== null ? Reflect.get(grants, 'grants') : null;
        const pending = (Array.isArray(rowsGrant) ? rowsGrant : []).flatMap((item) => {
            const grant = typeof item === 'string' ? decodeBase64Url(item) : null;
            return grant === null || grant.length !== 89 ? [] : [grant];
        });
        if (pending.length > 0) {
            const opened = await this.ownIdentity();
            try {
                for (const grant of pending) {
                    const epoch = new DataView(grant.buffer, grant.byteOffset).getUint32(5);
                    const kid = kids.get(epoch);
                    if (kid === undefined || keys.has(epoch)) {
                        continue;
                    }
                    try {
                        const cck = own(opened.identity.open_grant(grant, crew, epoch, kid));
                        if (!same(this.glue.epoch_kid(cck, crew, epoch), kid)) {
                            cck.fill(0);
                            continue;
                        }
                        const akc1 = await this.sealCck(crew, epoch, kid, cck);
                        await this.ok('PUT', `/j/dm/crews/${tag}/keys/mine`, { epoch, key: encodeBase64Url(akc1) });
                        keys.set(epoch, cck);
                    } catch {
                        continue;
                    }
                }
            } finally {
                release(opened.identity, opened.view);
            }
        }
        return { current, membership, missing, kids, links, keys };
    }

    private keyFor(crew: Uint8Array, epoch: number, state: { readonly kids: Map<number, Uint8Array<ArrayBuffer>>; readonly links: Map<number, Uint8Array<ArrayBuffer>>; readonly keys: Map<number, Uint8Array<ArrayBuffer>> }): Uint8Array<ArrayBuffer> | null {
        const direct = state.keys.get(epoch);
        if (direct !== undefined) {
            return direct;
        }
        const newer = [...state.keys.keys()].filter((held) => held > epoch).sort((a, b) => a - b)[0];
        if (newer === undefined) {
            return null;
        }
        let key = state.keys.get(newer) ?? null;
        for (let at = newer; at > epoch && key !== null; at -= 1) {
            const link = state.links.get(at);
            const previousKid = state.kids.get(at - 1);
            if (link === undefined || previousKid === undefined) {
                return null;
            }
            const holder = key;
            key = own(wasm(() => this.glue.link_open(link, crew, at, holder, previousKid), 'crew_epoch'));
            state.keys.set(at - 1, key);
        }
        return key;
    }

    private async pasteKey(crew: Uint8Array, cck: Uint8Array, root: Uint8Array, epoch: number, usage: 'encrypt' | 'decrypt'): Promise<CryptoKey> {
        const base = await this.context.subtle.importKey('raw', Uint8Array.from(cck), 'HKDF', false, ['deriveKey']);
        return this.context.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: Uint8Array.from(crew), info: own(this.glue.cpe1_info(root, epoch)) }, base, { name: 'AES-GCM', length: 256 }, false, [usage]);
    }

    private async openEntryRecord(crew: Uint8Array, item: { readonly root: string; readonly entry: string; readonly epoch: number }, state: Parameters<DmRunner['keyFor']>[2]): Promise<Glue.Cpe1Record> {
        const root = decodeBase64Url(item.root);
        const entry = decodeBase64Url(item.entry);
        const cck = this.keyFor(crew, item.epoch, state);
        if (root === null || entry === null || cck === null) {
            throw new DmFailure('crew_key');
        }
        const view = wasm(() => this.glue.cpe1_parse(entry), 'crew_key');
        try {
            if (view.epoch() !== item.epoch) {
                throw new DmFailure('crew_key');
            }
            const key = await this.pasteKey(crew, cck, root, item.epoch, 'decrypt');
            let record: Uint8Array<ArrayBuffer>;
            try {
                record = new Uint8Array(await this.context.subtle.decrypt({ name: 'AES-GCM', iv: own(view.nonce()), additionalData: own(this.glue.cpe1_aad(crew, root, item.epoch)), tagLength: 128 }, key, own(view.ciphertext())));
            } catch {
                throw new DmFailure('decrypt');
            }
            try {
                return wasm(() => this.glue.cpe1_open_record(record), 'decrypt');
            } finally {
                record.fill(0);
            }
        } finally {
            release(view);
        }
    }

    private async rotate(tag: string, crew: Uint8Array, log: Glue.CrewLog, identities: Map<string, Uint8Array<ArrayBuffer>>, state: Awaited<ReturnType<DmRunner['crewKeys']>>): Promise<boolean> {
        const previous = state.current === 0 ? null : this.keyFor(crew, state.current, state);
        if (state.current > 0 && previous === null) {
            return false;
        }
        const epoch = state.current + 1;
        const cck = this.random(32);
        const opened = await this.ownIdentity();
        try {
            const kid = own(this.glue.epoch_kid(cck, crew, epoch));
            const link = previous === null ? null : own(wasm(() => this.glue.link_seal(crew, epoch, cck, previous, this.random(12)), 'crew_epoch'));
            const record = own(wasm(() => opened.identity.epoch_record(crew, epoch, kid, log.seq(), link !== null), 'crew_epoch'));
            const members = own(log.members());
            const grants: { readonly user: string; readonly grant: string }[] = [];
            for (let offset = 0; offset + 16 <= members.length; offset += 16) {
                const user = members.subarray(offset, offset + 16);
                const userText = uuidText(user);
                const dxid = identities.get(userText);
                const version = log.member_version(user);
                if (dxid === undefined || userText === this.vault.user) {
                    continue;
                }
                const view = wasm(() => this.glue.dxid_parse(dxid, user), 'dm_identity');
                try {
                    if (view.aik_version() !== version) {
                        continue;
                    }
                } finally {
                    release(view);
                }
                grants.push({ user: userText, grant: encodeBase64Url(wasm(() => this.glue.grant_seal(log.member_aek(user), crew, epoch, user, version, kid, cck), 'crew_key')) });
            }
            const ownKey = await this.sealCck(crew, epoch, kid, cck);
            const reply = await this.call('POST', `/j/dm/crews/${tag}/epochs`, { record: encodeBase64Url(record), link: link === null ? null : encodeBase64Url(link), grants, own: encodeBase64Url(ownKey), membership_v: state.membership });
            if (reply.status === 409) {
                return false;
            }
            if (reply.status < 200 || reply.status > 299) {
                throw new DmFailure(errorCode(reply.body));
            }
            state.keys.set(epoch, cck);
            state.kids.set(epoch, kid);
            return true;
        } finally {
            release(opened.identity, opened.view);
        }
    }

    async crewSync(tag: string, crewText: string, rotationDue: boolean): Promise<DmResult> {
        const crew = uuidBytes(crewText);
        let synced: Awaited<ReturnType<DmRunner['crewLog']>>;
        try {
            synced = await this.crewLog(tag, crew);
        } catch (error) {
            if (error instanceof DmFailure && (error.code === 'network' || error.code === 'rate_limited')) {
                throw error;
            }
            return { kind: 'crew', state: 'failed', epoch: 0 };
        }
        let { log, identities, admitted } = synced;
        try {
            const mine = identities.get(this.vault.user);
            if (mine !== undefined && emptyLog(log)) {
                await this.bootstrap(tag, crew, log, mine);
            }
            const role = log.role(this.user);
            if (role === 0 || mine === undefined) {
                return { kind: 'crew', state: 'waiting_admin', epoch: 0 };
            }
            const ownView = wasm(() => this.glue.dxid_parse(mine, this.user), 'dm_identity');
            try {
                if (!same(ownView.aik_pub(), log.member_aik(this.user)) || ownView.aik_version() !== log.member_version(this.user)) {
                    return { kind: 'crew', state: 'waiting_admin', epoch: 0 };
                }
            } finally {
                release(ownView);
            }
            let state = await this.crewKeys(tag, crew, log);
            const startEpoch = state.current;
            for (let attempt = 0; attempt < EPOCH_ATTEMPTS && (rotationDue || state.current === 0); attempt += 1) {
                if (await this.rotate(tag, crew, log, identities, state)) {
                    state = { ...state, current: state.current + 1 };
                    break;
                }
                const fresh = await this.crewLog(tag, crew);
                release(log);
                ({ log, identities, admitted } = fresh);
                state = await this.crewKeys(tag, crew, log);
                if (state.current > startEpoch) {
                    break;
                }
            }
            if (role >= 2) {
                await this.admit(tag, crew, log, identities, admitted, state);
            }
            await this.share(tag, crew, log, identities, admitted, state);
            return { kind: 'crew', state: this.keyFor(crew, state.current, state) === null ? 'waiting_key' : 'ok', epoch: state.current };
        } catch (error) {
            if (error instanceof DmFailure && (error.code === 'crew_log' || error.code === 'crew_epoch')) {
                return { kind: 'crew', state: 'failed', epoch: 0 };
            }
            throw error;
        } finally {
            release(log);
        }
    }

    private async share(tag: string, crew: Uint8Array, log: Glue.CrewLog, identities: Map<string, Uint8Array<ArrayBuffer>>, admitted: Set<string>, state: Awaited<ReturnType<DmRunner['crewKeys']>>): Promise<void> {
        const cck = this.keyFor(crew, state.current, state);
        const kid = state.kids.get(state.current);
        if (cck === null || kid === undefined) {
            return;
        }
        for (const user of state.missing) {
            const subject = uuidBytes(user);
            const dxid = identities.get(user);
            if (user === this.vault.user || !admitted.has(user) || dxid === undefined || log.role(subject) === 0) {
                continue;
            }
            const view = wasm(() => this.glue.dxid_parse(dxid, subject), 'dm_identity');
            try {
                const version = log.member_version(subject);
                const aek = own(log.member_aek(subject));
                if (view.aik_version() !== version || !same(view.aek_pub(), aek)) {
                    continue;
                }
                const grant = wasm(() => this.glue.grant_seal(aek, crew, state.current, subject, version, kid, cck), 'crew_key');
                const reply = await this.call('POST', `/j/dm/crews/${tag}/grants`, { user, epoch: state.current, grant: encodeBase64Url(grant) });
                if (reply.status !== 409 && (reply.status < 200 || reply.status > 299)) {
                    throw new DmFailure(errorCode(reply.body));
                }
            } finally {
                release(view);
            }
        }
    }

    private async bootstrap(tag: string, crew: Uint8Array, log: Glue.CrewLog, mine: Uint8Array<ArrayBuffer>): Promise<void> {
        const opened = await this.ownIdentity();
        try {
            const entry = own(wasm(() => opened.identity.log_entry(crew, 0n, new Uint8Array(32), Math.floor(this.context.now() / 60_000), 1, this.user, mine, 3), 'crew_log'));
            const reply = await this.call('POST', `/j/dm/crews/${tag}/log`, { entry: encodeBase64Url(entry) });
            if (reply.status < 200 || reply.status > 299) {
                return;
            }
            wasm(() => {
                log.push(entry, mine);
            }, 'crew_log');
            await this.store.put('crews', uuidText(crew), ZERO_DEVICE, own(log.checkpoint()), (await this.store.get('crews', uuidText(crew), (value) => (value instanceof Uint8Array ? value : null)))?.v ?? 0);
        } finally {
            release(opened.identity, opened.view);
        }
    }

    private async admit(tag: string, crew: Uint8Array, log: Glue.CrewLog, identities: Map<string, Uint8Array<ArrayBuffer>>, admitted: Set<string>, state: Awaited<ReturnType<DmRunner['crewKeys']>>): Promise<void> {
        const waiting = [...admitted].filter((user) => user !== this.vault.user && log.role(uuidBytes(user)) === 0 && identities.has(user));
        if (waiting.length === 0) {
            return;
        }
        const opened = await this.ownIdentity();
        try {
            for (const user of waiting) {
                const subject = uuidBytes(user);
                const dxid = identities.get(user);
                if (dxid === undefined) {
                    continue;
                }
                const entry = own(wasm(() => opened.identity.log_entry(crew, log.seq() + 1n, log.head(), Math.floor(this.context.now() / 60_000), 2, subject, dxid, 1), 'crew_log'));
                const reply = await this.call('POST', `/j/dm/crews/${tag}/log`, { entry: encodeBase64Url(entry) });
                if (reply.status === 409) {
                    return;
                }
                if (reply.status < 200 || reply.status > 299) {
                    throw new DmFailure(errorCode(reply.body));
                }
                wasm(() => {
                    log.push(entry, dxid);
                }, 'crew_log');
                const cck = this.keyFor(crew, state.current, state);
                const kid = state.kids.get(state.current);
                if (cck !== null && kid !== undefined) {
                    const view = wasm(() => this.glue.dxid_parse(dxid, subject), 'dm_identity');
                    try {
                        const grant = wasm(() => this.glue.grant_seal(view.aek_pub(), crew, state.current, subject, view.aik_version(), kid, cck), 'crew_key');
                        await this.ok('POST', `/j/dm/crews/${tag}/grants`, { user, epoch: state.current, grant: encodeBase64Url(grant) });
                    } finally {
                        release(view);
                    }
                }
            }
            await this.store.put('crews', uuidText(crew), ZERO_DEVICE, own(log.checkpoint()), (await this.store.get('crews', uuidText(crew), (value) => (value instanceof Uint8Array ? value : null)))?.v ?? 0);
        } finally {
            release(opened.identity, opened.view);
        }
    }

    async crewTitles(tag: string, crewText: string, items: readonly { readonly root: string; readonly entry: string; readonly epoch: number }[]): Promise<DmResult> {
        const crew = uuidBytes(crewText);
        const { log } = await this.crewLog(tag, crew);
        try {
            const state = await this.crewKeys(tag, crew, log);
            const titles: (string | null)[] = [];
            for (const item of items) {
                try {
                    const record = await this.openEntryRecord(crew, item, state);
                    titles.push(record.title());
                    release(record);
                } catch {
                    titles.push(null);
                }
            }
            return { kind: 'crew_titles', titles };
        } finally {
            release(log);
        }
    }

    async crewOpen(tag: string, crewText: string, item: { readonly root: string; readonly entry: string; readonly epoch: number }): Promise<DmResult> {
        const crew = uuidBytes(crewText);
        const { log } = await this.crewLog(tag, crew);
        try {
            const state = await this.crewKeys(tag, crew, log);
            const record = await this.openEntryRecord(crew, item, state);
            try {
                const key = own(record.key());
                const fragment = `k2=${encodeBase64Url(key)}`;
                key.fill(0);
                return { kind: 'crew_key', fragment };
            } finally {
                release(record);
            }
        } finally {
            release(log);
        }
    }

    async crewEntry(task: Extract<DmTask, { kind: 'crew_entry' }>): Promise<DmResult> {
        const crew = uuidBytes(task.crew);
        const root = decodeBase64Url(task.root);
        const key = decodeBase64Url(task.key);
        const title = decodeBase64Url(task.titleRecord);
        if (root === null || key === null || title === null) {
            throw new DmFailure('crew_key');
        }
        const { log } = await this.crewLog(task.tag, crew);
        try {
            const state = await this.crewKeys(task.tag, crew, log);
            const cck = this.keyFor(crew, state.current, state);
            if (cck === null) {
                throw new DmFailure('crew_key');
            }
            const record = own(wasm(() => this.glue.cpe1_record(key, task.revision, title), 'crew_key'));
            key.fill(0);
            try {
                const aes = await this.pasteKey(crew, cck, root, state.current, 'encrypt');
                const nonce = this.random(12);
                const ct = new Uint8Array(await this.context.subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: own(this.glue.cpe1_aad(crew, root, state.current)), tagLength: 128 }, aes, record));
                return { kind: 'crew_entry', entry: encodeBase64Url(wasm(() => this.glue.cpe1_assemble(state.current, nonce, ct), 'crew_key')) };
            } finally {
                record.fill(0);
            }
        } finally {
            release(log);
        }
    }

    async crewAdd(tag: string, crewText: string, subjectText: string): Promise<DmResult> {
        const crew = uuidBytes(crewText);
        const subject = uuidBytes(subjectText);
        const { log, identities } = await this.crewLog(tag, crew);
        try {
            if (log.role(this.user) < 2) {
                throw new DmFailure('crew_forbidden');
            }
            const dxid = identities.get(subjectText);
            const state = await this.crewKeys(tag, crew, log);
            const opened = await this.ownIdentity();
            try {
                if (dxid === undefined) {
                    return { kind: 'crew_add', entry: null, grant: null };
                }
                const view = wasm(() => this.glue.dxid_parse(dxid, subject), 'dm_identity');
                try {
                    const seq = log.seq() + 1n;
                    const minute = Math.floor(this.context.now() / 60_000);
                    const entry = own(wasm(() => opened.identity.log_entry(crew, seq, log.head(), minute, 2, subject, dxid, 1), 'crew_log'));
                    const cck = this.keyFor(crew, state.current, state);
                    const kid = state.kids.get(state.current);
                    const grant = cck === null || kid === undefined ? null : encodeBase64Url(wasm(() => this.glue.grant_seal(view.aek_pub(), crew, state.current, subject, view.aik_version(), kid, cck), 'crew_key'));
                    return { kind: 'crew_add', entry: encodeBase64Url(entry), grant };
                } finally {
                    release(view);
                }
            } finally {
                release(opened.identity, opened.view);
            }
        } finally {
            release(log);
        }
    }

    close(): void {
        release(this.device);
        this.device = null;
    }
}

export async function runDmTask(context: DmContext, vault: DmVault, task: DmTask, username: string): Promise<DmResult> {
    const vk = await context.vaultKey(vault);
    if (vk === null) {
        throw new DmFailure('dm_locked');
    }
    const store = new DeviceStore(context.backend, context.subtle, vk, uuidBytes(vault.user), vault.user, labelsOf(context.glue), context.random);
    return context.lock(`doxland-dm:${vault.user}`, async () => {
        const worker = new DmRunner(context, store, vault, vk);
        const groups = new GroupRunner(worker);
        try {
            switch (task.kind) {
                case 'setup':
                    return await worker.setup();
                case 'keep': {
                    const ready = await worker.keep(username);
                    await groups.processCopies().catch(() => 0);
                    await groups.rotateDue().catch(() => 0);
                    return ready;
                }
                case 'group_create':
                    return { kind: 'group_created', gid: await groups.create(task.name, task.topic, task.friends) };
                case 'group_open': {
                    const view = await groups.sync(task.gid, true);
                    if (view.state !== 'failed' && view.state !== 'no_device') {
                        await groups.receive(task.gid);
                    }
                    return { kind: 'group', ...view, messages: await groups.history(task.gid) };
                }
                case 'group_send': {
                    const sent = await groups.send(task.gid, task.text, task.clientId);
                    return { kind: 'sent', id: sent.id, state: sent.state, code: sent.code };
                }
                case 'group_drop':
                    await groups.drop(task.gid, task.id);
                    return { kind: 'done' };
                case 'group_member':
                    return { kind: 'group_member', outcome: await groups.member(task.gid, task.action, task.username) };
                case 'group_edit':
                    await groups.edit(task.gid, task.name, task.topic);
                    return { kind: 'done' };
                case 'group_join':
                    await groups.join(task.gid);
                    return { kind: 'done' };
                case 'group_names':
                    return { kind: 'group_names', names: await groups.names(task.gids) };
                case 'group_report': {
                    const found = await groups.report(task.gid, task.ids, task.state);
                    return { kind: 'group_report', report: found.report, items: found.items };
                }
                case 'defer':
                    return await worker.defer(task);
                case 'drop':
                    return await worker.drop(task.peer, task.id);
                case 'receive':
                    return await worker.receive(username);
                case 'send':
                case 'resend':
                    return await worker.send(task, username);
                case 'history':
                    return await worker.history(task.peer);
                case 'previews':
                    return await worker.previews(task.peers);
                case 'safety':
                    return await worker.safety(task.with, 'show');
                case 'verify':
                    return await worker.safety(task.with, 'verify');
                case 'confirm':
                    return await worker.safety(task.with, 'confirm');
                case 'report':
                    return await worker.report(task.peer, task.ids);
                case 'forget':
                    return await worker.forget();
                case 'reset':
                    return await worker.reset();
                case 'crew_sync':
                    return await worker.crewSync(task.tag, task.crew, task.rotationDue);
                case 'crew_titles':
                    return await worker.crewTitles(task.tag, task.crew, task.items);
                case 'crew_open':
                    return await worker.crewOpen(task.tag, task.crew, task.item);
                case 'crew_entry':
                    return await worker.crewEntry(task);
                case 'crew_add':
                    return await worker.crewAdd(task.tag, task.crew, task.subject);
            }
        } finally {
            groups.close();
            worker.close();
        }
    });
}
