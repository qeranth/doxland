import type * as Glue from 'virtual:doxland-messages-glue';

import { decodeBase64Url, encodeBase64Url } from './base64url';
import type { DeviceStore } from './dm-store';
import type { DmVault, GroupMessage, GroupMemberAction, GroupReportItem, NetMethod } from './dm-protocol';
import { bytesField, day, DmFailure, errorCode, hex, intField, own, release, same, stringField, unhex, UUID_TEXT, uuidBytes, uuidText, wasm, ZERO_DEVICE } from './dm-util';

export interface GroupNet {
    readonly status: number;
    readonly body: unknown;
}

export interface GroupRosterDevice {
    readonly id: Uint8Array<ArrayBuffer>;
    readonly ik: Uint8Array<ArrayBuffer>;
    readonly sk: Uint8Array<ArrayBuffer>;
}

export interface GroupHost {
    readonly glue: typeof Glue;
    readonly store: DeviceStore;
    readonly vault: DmVault;
    readonly user: Uint8Array<ArrayBuffer>;
    now(): number;
    call(method: NetMethod, path: string, body?: unknown): Promise<GroupNet>;
    ok(method: NetMethod, path: string, body?: unknown): Promise<unknown>;
    random(length: number): Uint8Array<ArrayBuffer>;
    loadDevice(): Promise<Glue.Device | null>;
    deviceId(): Uint8Array<ArrayBuffer>;
    saveDevice(): Promise<void>;
    ownIdentity(): Promise<{ readonly identity: Glue.Identity; readonly view: Glue.DxidView }>;
    ownDevices(): Promise<readonly GroupRosterDevice[]>;
    accountDevices(user: string, username: string, dxid: Uint8Array, roster: Uint8Array): Promise<readonly GroupRosterDevice[]>;
}

export const GID = /^[A-Za-z0-9_-]{21}[AQgw]$/;
export const FAMILY_GROUP = 1;
export const FAMILY_CREW = 2;
const EPOCH_LEN = 166;
const SHARE_LEN = 512;
const INVITATION_LEN = 2048;
const MAX_CHANNELS = 5;
const BUNDLE_BATCH = 100;
const COPY_PAGES = 5;
const KEEPER_GROUPS = 10;
const MESSAGE_PAGES = 10;
const PENDING_MS = 86_400_000;
const HISTORY_MAX = 500;
const SEND_ATTEMPTS = 3;
const ACTION_CREATE = 1;
const ACTION_ADD = 2;
const ACTION_REMOVE = 3;
const ACTION_ROLE = 4;
const ACTION_TRANSFER = 5;
const ACTION_REAFFIRM = 6;
const ACTION_DELETE = 7;
const ROLE_NONE = 0;
const ROLE_MEMBER = 1;
const ROLE_ADMIN = 2;
const ROLE_OWNER = 3;
const SEEN_DAYS = 60;

interface StoredEpoch {
    readonly record: Uint8Array<ArrayBuffer>;
    readonly members: Uint8Array<ArrayBuffer>;
}

interface StoredState {
    readonly version: number;
    readonly name: string;
    readonly topic: string;
    readonly content: Uint8Array<ArrayBuffer>;
    readonly signature: Uint8Array<ArrayBuffer>;
}

interface GroupRecord {
    readonly checkpoint: Uint8Array<ArrayBuffer>;
    readonly current: StoredEpoch | null;
    readonly previous: StoredEpoch | null;
    readonly keys: readonly { readonly e: number; readonly gsk: Uint8Array<ArrayBuffer> }[];
    readonly state: StoredState | null;
}

interface ChannelEntry {
    readonly id: string;
    readonly pickle: Uint8Array<ArrayBuffer>;
    readonly ik: Uint8Array<ArrayBuffer>;
    readonly used: number;
}

interface StoredGroupMessage {
    readonly id: string;
    readonly mine: boolean;
    readonly seq: number | null;
    readonly sentAt: number;
    readonly minute: number | null;
    readonly text: string | null;
    readonly state: GroupMessage['state'];
    readonly clientId: string | null;
    readonly from: string | null;
    readonly fromName: string | null;
    readonly e: number;
    readonly record: Uint8Array<ArrayBuffer> | null;
    readonly fk: Uint8Array<ArrayBuffer> | null;
    readonly cf: Uint8Array<ArrayBuffer> | null;
    readonly rt: Uint8Array<ArrayBuffer> | null;
    readonly fromDevice: string | null;
    readonly outgoing: { readonly dxgm: Uint8Array<ArrayBuffer>; readonly devices: readonly string[]; readonly copies: readonly WireCopy[] } | null;
}

interface PendingItem {
    readonly at: number;
    readonly item: unknown;
}

interface WireCopy {
    readonly device: string;
    readonly dxgk: string;
    readonly state: boolean;
}

interface MemberInfo {
    readonly user: string;
    readonly username: string;
    readonly dxid: Uint8Array<ArrayBuffer>;
    readonly roster: Uint8Array<ArrayBuffer> | null;
    readonly state: 'member' | 'invited';
}

interface Summary {
    readonly family: number;
    readonly tag: string | null;
    readonly role: string;
    readonly member: boolean;
    readonly rotationDue: boolean;
    readonly epoch: number;
    readonly stateVersion: number;
}

interface GroupCtx {
    readonly gid: string;
    readonly id: Uint8Array<ArrayBuffer>;
    readonly family: number;
    readonly tag: string | null;
    readonly log: Glue.GroupLog;
    readonly keys: Map<number, Uint8Array<ArrayBuffer>>;
    readonly members: Map<string, MemberInfo>;
    readonly summary: Summary;
    state: StoredState | null;
    stored: number;
}

interface Target {
    readonly user: string;
    readonly device: GroupRosterDevice;
}

export type GroupView = {
    readonly state: 'ok' | 'waiting_key' | 'failed' | 'no_device';
    readonly name: string | null;
    readonly topic: string | null;
    readonly epoch: number;
    readonly role: number;
};

function shapedRecord(value: unknown): GroupRecord | null {
    if (typeof value !== 'object' || value === null) {
        return null;
    }
    const checkpoint: unknown = Reflect.get(value, 'checkpoint');
    const keys: unknown = Reflect.get(value, 'keys');
    return checkpoint instanceof Uint8Array && Array.isArray(keys) ? (value as GroupRecord) : null;
}

function readChannels(value: unknown): ChannelEntry[] | null {
    return Array.isArray(value) && value.every((item: unknown) => typeof item === 'object' && item !== null && typeof Reflect.get(item, 'id') === 'string' && Reflect.get(item, 'pickle') instanceof Uint8Array && Reflect.get(item, 'ik') instanceof Uint8Array) ? (value as ChannelEntry[]) : null;
}

function readBytes(value: unknown): Uint8Array<ArrayBuffer> | null {
    return value instanceof Uint8Array ? (value as Uint8Array<ArrayBuffer>) : null;
}

function readGroupMessage(value: unknown): StoredGroupMessage | null {
    return typeof value === 'object' && value !== null && typeof Reflect.get(value, 'id') === 'string' && typeof Reflect.get(value, 'state') === 'string' ? (value as StoredGroupMessage) : null;
}

function readPending(value: unknown): PendingItem | null {
    return typeof value === 'object' && value !== null && typeof Reflect.get(value, 'at') === 'number' ? (value as PendingItem) : null;
}

function readSeen(value: unknown): Record<string, number> | null {
    return typeof value === 'object' && value !== null && !Array.isArray(value) && Object.values(value).every((item) => typeof item === 'number') ? (value as Record<string, number>) : null;
}

export function gidBytes(gid: string): Uint8Array<ArrayBuffer> {
    const bytes = GID.test(gid) ? decodeBase64Url(gid) : null;
    if (bytes === null || bytes.length !== 16) {
        throw new DmFailure('group_header');
    }
    return bytes;
}

export function gidText(bytes: Uint8Array): string {
    const gid = encodeBase64Url(bytes);
    if (!GID.test(gid)) {
        throw new DmFailure('group_header');
    }
    return gid;
}

function concat(parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(parts.reduce((total, part) => total + part.length, 0));
    let offset = 0;
    for (const part of parts) {
        out.set(part, offset);
        offset += part.length;
    }
    return out;
}

function idsOf(bytes: Uint8Array): string[] {
    const out: string[] = [];
    for (let offset = 0; offset + 16 <= bytes.length; offset += 16) {
        out.push(uuidText(bytes.subarray(offset, offset + 16)));
    }
    return out;
}

function listOf(body: unknown, key: string, max: number): unknown[] {
    const value: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, key) : null;
    if (!Array.isArray(value) || value.length > max) {
        throw new DmFailure('dm_header');
    }
    return value;
}

function minuteOf(now: number): number {
    return Math.floor(now / 60_000);
}

export class GroupRunner {
    private readonly contexts = new Map<string, GroupCtx>();
    private readonly epochs = new Map<string, { current: StoredEpoch | null; previous: StoredEpoch | null }>();
    private seenSet: { v: number; ids: Record<string, number> } | null = null;

    constructor(private readonly host: GroupHost) {}

    private get glue(): typeof Glue {
        return this.host.glue;
    }

    private get me(): string {
        return this.host.vault.user;
    }

    close(): void {
        for (const ctx of this.contexts.values()) {
            release(ctx.log);
            for (const key of ctx.keys.values()) {
                key.fill(0);
            }
        }
        this.contexts.clear();
    }

    private async summary(gid: string): Promise<Summary> {
        const body = await this.host.ok('GET', `/j/dm/groups/${gid}`);
        const family = stringField(body, 'family', /^(?:group|crew)$/);
        const tag: unknown = Reflect.get(body as object, 'crew_tag');
        return {
            family: family === 'group' ? FAMILY_GROUP : FAMILY_CREW,
            tag: typeof tag === 'string' && /^[a-z][a-z0-9]{1,4}$/.test(tag) ? tag : null,
            role: stringField(body, 'role', /^(?:owner|admin|member)$/),
            member: stringField(body, 'state', /^(?:member|invited)$/) === 'member',
            rotationDue: Reflect.get(body as object, 'rotation_due') === true,
            epoch: intField(body, 'epoch', 0xffff_ffff),
            stateVersion: intField(body, 'state_version', 0xffff_ffff),
        };
    }

    private async identities(gid: string): Promise<Map<string, MemberInfo>> {
        const body = await this.host.ok('GET', `/j/dm/groups/${gid}/identities`);
        const out = new Map<string, MemberInfo>();
        for (const item of listOf(body, 'items', 200)) {
            const user = stringField(item, 'user', UUID_TEXT);
            const username: unknown = Reflect.get(item as object, 'username');
            const roster: unknown = Reflect.get(item as object, 'roster');
            out.set(user, {
                user,
                username: typeof username === 'string' && /^[A-Za-z0-9_]{3,24}$/.test(username) ? username : '',
                dxid: bytesField(item, 'dxid', 153, 153),
                roster: typeof roster === 'string' ? bytesField(item, 'roster', 1, 8192) : null,
                state: stringField(item, 'state', /^(?:member|invited)$/) === 'member' ? 'member' : 'invited',
            });
        }
        return out;
    }

    private async logEntries(gid: string, family: number, tag: string | null, after: bigint | null): Promise<Uint8Array<ArrayBuffer>[]> {
        const out: Uint8Array<ArrayBuffer>[] = [];
        let cursor = after;
        for (let page = 0; page < 40; page += 1) {
            if (family === FAMILY_GROUP) {
                const body = await this.host.ok('GET', cursor === null ? `/j/dm/groups/${gid}/log` : `/j/dm/groups/${gid}/log/after/${cursor.toString()}`);
                const entries = listOf(body, 'entries', 500);
                for (const entry of entries) {
                    out.push(bytesField(entry, 'entry', 231, 231));
                    cursor = BigInt(intField(entry, 'seq'));
                }
                if (Reflect.get(body as object, 'more') !== true || entries.length === 0) {
                    return out;
                }
                continue;
            }
            if (tag === null) {
                throw new DmFailure('group_log');
            }
            const body = await this.host.ok('GET', cursor === null ? `/j/dm/crews/${tag}/log` : `/j/dm/crews/${tag}/log/after/${cursor.toString()}`);
            for (const entry of listOf(body, 'entries', 20_000)) {
                const bytes = typeof entry === 'string' ? decodeBase64Url(entry) : null;
                if (bytes === null || bytes.length !== 231) {
                    throw new DmFailure('crew_log');
                }
                out.push(bytes);
            }
            return out;
        }
        return out;
    }

    private async epochRows(gid: string, after: number): Promise<StoredEpoch[]> {
        const body = await this.host.ok('GET', after === 0 ? `/j/dm/groups/${gid}/epochs` : `/j/dm/groups/${gid}/epochs/after/${String(after)}`);
        return listOf(body, 'epochs', 200).map((row) => {
            const bytes = bytesField(row, 'record', EPOCH_LEN + 18, EPOCH_LEN + 2 + 1600);
            return { record: bytes.slice(0, EPOCH_LEN), members: own(wasm(() => this.glue.group_members_parse(bytes.subarray(EPOCH_LEN)), 'group_epoch')) };
        });
    }

    private async context(gid: string): Promise<GroupCtx> {
        const known = this.contexts.get(gid);
        if (known !== undefined) {
            return known;
        }
        const id = gidBytes(gid);
        const summary = await this.summary(gid);
        const members = await this.identities(gid);
        const stored = await this.host.store.get('groups', gid, shapedRecord);
        let log: Glue.GroupLog | null = null;
        try {
            const value = stored?.value ?? null;
            if (value !== null) {
                log = wasm(() => this.glue.GroupLog.resume(value.checkpoint), 'group_log');
                if (log.family() !== summary.family) {
                    throw new DmFailure('group_log');
                }
            }
            let after: bigint | null = null;
            if (log !== null) {
                const resumed = log;
                after = wasm(() => resumed.seq(), 'group_log');
            }
            const entries = await this.logEntries(gid, summary.family, summary.tag, after);
            if (log === null) {
                const first = entries[0];
                if (first === undefined) {
                    throw new DmFailure('group_log');
                }
                const logId = summary.family === FAMILY_GROUP ? id : first.slice(5, 21);
                log = wasm(() => new this.glue.GroupLog(summary.family, id, logId), 'group_log');
            }
            const active = log;
            for (const entry of entries) {
                const action = entry[81] ?? 0;
                const subject = uuidText(entry.subarray(82, 98));
                const dxid = action === ACTION_CREATE || action === ACTION_ADD || action === ACTION_REAFFIRM ? members.get(subject)?.dxid : undefined;
                wasm(() => {
                    active.push(entry, dxid);
                }, 'group_log');
            }
            for (const epoch of [value?.previous ?? null, value?.current ?? null]) {
                if (epoch !== null && active.epoch() > 0) {
                    try {
                        release(active.adopt_epoch(epoch.record, epoch.members));
                    } catch {
                        continue;
                    }
                }
            }
            for (const row of await this.epochRows(gid, active.epoch())) {
                release(wasm(() => active.push_epoch(row.record, row.members), 'group_epoch'));
                await this.rememberEpoch(gid, row);
            }
            const keys = new Map<number, Uint8Array<ArrayBuffer>>();
            for (const item of value?.keys ?? []) {
                keys.set(item.e, item.gsk);
            }
            const ctx: GroupCtx = { gid, id, family: summary.family, tag: summary.tag, log: active, keys, members, summary, state: value?.state ?? null, stored: stored?.v ?? 0 };
            this.contexts.set(gid, ctx);
            await this.save(ctx);
            return ctx;
        } catch (error) {
            release(log);
            throw error;
        }
    }

    private async rememberEpoch(gid: string, row: StoredEpoch): Promise<void> {
        const known = this.epochs.get(gid) ?? (await this.host.store.get('groups', gid, shapedRecord))?.value ?? null;
        this.epochs.set(gid, { previous: known?.current ?? null, current: row });
    }

    private async save(ctx: GroupCtx): Promise<void> {
        const current = ctx.log.epoch();
        const kept = [...ctx.keys.entries()].filter(([e]) => e >= current - 1).map(([e, gsk]) => ({ e, gsk }));
        const stored = await this.host.store.get('groups', ctx.gid, shapedRecord);
        const epochs = this.epochs.get(ctx.gid) ?? { current: stored?.value.current ?? null, previous: stored?.value.previous ?? null };
        const value: GroupRecord = { checkpoint: own(wasm(() => ctx.log.checkpoint(), 'group_log')), current: epochs.current, previous: epochs.previous, keys: kept, state: ctx.state };
        ctx.stored = await this.host.store.put('groups', ctx.gid, ZERO_DEVICE, value, stored?.v ?? 0);
    }

    private listed(ctx: GroupCtx, user: string): boolean {
        const userBytes = uuidBytes(user);
        const info = ctx.members.get(user);
        if (info === undefined || info.state !== 'member') {
            return false;
        }
        try {
            if (ctx.log.role(userBytes) === ROLE_NONE) {
                return false;
            }
            const view = this.glue.dxid_parse(info.dxid, userBytes);
            try {
                return same(view.aik_pub(), ctx.log.member_aik(userBytes)) && same(view.aek_pub(), ctx.log.member_aek(userBytes)) && view.aik_version() === ctx.log.member_version(userBytes);
            } finally {
                release(view);
            }
        } catch {
            return false;
        }
    }

    private recipients(ctx: GroupCtx): string[] {
        return [...ctx.members.keys()].filter((user) => this.listed(ctx, user)).sort();
    }

    private async devicesOf(ctx: GroupCtx, users: readonly string[]): Promise<Target[]> {
        const mine = uuidText(this.host.deviceId());
        const out: Target[] = [];
        for (const user of users) {
            let devices: readonly GroupRosterDevice[];
            if (user === this.me) {
                devices = await this.host.ownDevices();
            } else {
                const info = ctx.members.get(user);
                devices = info === undefined || info.roster === null ? [] : await this.host.accountDevices(user, info.username, info.dxid, info.roster);
            }
            for (const device of devices) {
                if (uuidText(device.id) !== mine) {
                    out.push({ user, device });
                }
            }
        }
        return out;
    }

    private async channelsFor(device: string): Promise<{ readonly v: number; readonly list: ChannelEntry[] }> {
        const stored = await this.host.store.get('group_sessions', `olm/${device}`, readChannels);
        return { v: stored?.v ?? 0, list: stored?.value ?? [] };
    }

    private async keepChannel(device: string, channel: Glue.GroupChannel, ik: Uint8Array<ArrayBuffer>): Promise<void> {
        const stored = await this.channelsFor(device);
        const entry: ChannelEntry = { id: channel.session_id(), pickle: own(channel.pickle()), ik, used: this.host.now() };
        const list = [entry, ...stored.list.filter((item) => item.id !== entry.id)].sort((a, b) => b.used - a.used).slice(0, MAX_CHANNELS);
        await this.host.store.put('group_sessions', `olm/${device}`, this.host.deviceId(), list, stored.v);
    }

    private async seal(ctx: GroupCtx, targets: readonly Target[], plaintextFor: (target: Target) => Uint8Array<ArrayBuffer>, state: boolean): Promise<WireCopy[]> {
        const device = await this.host.loadDevice();
        if (device === null) {
            throw new DmFailure('dm_no_device');
        }
        const channels = new Map<string, Glue.GroupChannel>();
        try {
            const lacking: Target[] = [];
            for (const target of targets) {
                const key = uuidText(target.device.id);
                const latest = (await this.channelsFor(key)).list[0];
                if (latest !== undefined && same(latest.ik, target.device.ik)) {
                    channels.set(key, wasm(() => this.glue.GroupChannel.restore(latest.pickle), 'group_header'));
                } else {
                    lacking.push(target);
                }
            }
            for (let start = 0; start < lacking.length; start += BUNDLE_BATCH) {
                const batch = lacking.slice(start, start + BUNDLE_BATCH);
                const body = await this.host.ok('POST', '/j/dm/bundles', { context: 'group', gid: ctx.gid, device: uuidText(this.host.deviceId()), devices: batch.map((target) => ({ user: target.user, device: uuidText(target.device.id) })) });
                const bundles = listOf(body, 'bundles', BUNDLE_BATCH);
                for (const [index, target] of batch.entries()) {
                    const bundle = bundles[index];
                    if (bundle === null || bundle === undefined) {
                        throw new DmFailure('dm_prekey');
                    }
                    const prekey = wasm(() => this.glue.prekey_verify(bytesField(bundle, 'prekey', 102, 102), uuidBytes(target.user), target.device.id, target.device.sk), 'dm_prekey');
                    try {
                        const key = own(prekey.key());
                        channels.set(uuidText(target.device.id), wasm(() => device.outbound_group(target.device.ik, key), 'dm_prekey'));
                    } finally {
                        release(prekey);
                    }
                }
            }
            const copies: WireCopy[] = [];
            for (const target of targets) {
                const key = uuidText(target.device.id);
                const channel = channels.get(key);
                if (channel === undefined) {
                    throw new DmFailure('dm_prekey');
                }
                const plaintext = plaintextFor(target);
                try {
                    const tagged = own(wasm(() => channel.encrypt(plaintext), 'group_key'));
                    await this.keepChannel(key, channel, target.device.ik);
                    const dxgk = own(wasm(() => this.glue.dxgk_build(tagged[0] ?? 255, this.host.deviceId(), ctx.id, tagged.subarray(1)), 'group_header'));
                    copies.push({ device: key, dxgk: encodeBase64Url(dxgk), state });
                } finally {
                    plaintext.fill(0);
                }
            }
            return copies;
        } finally {
            for (const channel of channels.values()) {
                release(channel);
            }
        }
    }

    private async seen(): Promise<{ v: number; ids: Record<string, number> }> {
        if (this.seenSet === null) {
            const stored = await this.host.store.get('seen', 'all', readSeen);
            this.seenSet = { v: stored?.v ?? 0, ids: { ...stored?.value } };
        }
        return this.seenSet;
    }

    private async saveSeen(): Promise<void> {
        const seen = this.seenSet;
        if (seen === null) {
            return;
        }
        const cutoff = day(this.host.now()) - SEEN_DAYS;
        const pruned = Object.fromEntries(Object.entries(seen.ids).filter(([, at]) => at >= cutoff));
        seen.v = await this.host.store.put('seen', 'all', this.host.deviceId(), pruned, seen.v);
    }

    private async openOlm(view: Glue.CopyView, sender: string): Promise<{ readonly plaintext: Uint8Array<ArrayBuffer>; readonly ik: Uint8Array<ArrayBuffer> }> {
        const device = await this.host.loadDevice();
        if (device === null) {
            throw new DmFailure('dm_no_device');
        }
        const type = view.olm_type();
        const olm = own(view.olm());
        const stored = await this.channelsFor(sender);
        for (const entry of stored.list) {
            const channel = this.glue.GroupChannel.restore(entry.pickle);
            try {
                const plaintext = own(channel.decrypt(type, olm));
                await this.keepChannel(sender, channel, entry.ik);
                return { plaintext, ik: entry.ik };
            } catch {
                continue;
            } finally {
                release(channel);
            }
        }
        if (type !== 0) {
            throw new DmFailure('decrypt');
        }
        const sessionId = wasm(() => view.prekey_session_id(), 'group_header');
        const ik = own(wasm(() => view.prekey_identity(), 'group_header'));
        const seen = await this.seen();
        if (seen.ids[sessionId] !== undefined) {
            throw new DmFailure('dm_session');
        }
        const inbound = wasm(() => device.inbound_group(ik, olm), 'group_header');
        try {
            const channel = inbound.channel();
            try {
                await this.keepChannel(sender, channel, ik);
            } finally {
                release(channel);
            }
            seen.ids[sessionId] = day(this.host.now());
            await this.host.saveDevice();
            return { plaintext: own(inbound.plaintext()), ik };
        } finally {
            release(inbound);
        }
    }

    private async rosterOf(ctx: GroupCtx, user: string): Promise<readonly GroupRosterDevice[]> {
        if (user === this.me) {
            return this.host.ownDevices();
        }
        const info = ctx.members.get(user);
        return info === undefined || info.roster === null ? [] : this.host.accountDevices(user, info.username, info.dxid, info.roster);
    }

    private async acceptCopy(item: unknown): Promise<void> {
        const view = wasm(() => this.glue.dxgk_parse(bytesField(item, 'dxgk', 43, 2602)), 'group_header');
        let opened: { readonly plaintext: Uint8Array<ArrayBuffer>; readonly ik: Uint8Array<ArrayBuffer> } | null = null;
        try {
            const sender = uuidText(view.sender_device());
            const gid = gidText(view.group());
            const ctx = await this.context(gid);
            opened = await this.openOlm(view, sender);
            if (opened.plaintext.length === INVITATION_LEN) {
                return;
            }
            if (opened.plaintext.length !== SHARE_LEN) {
                throw new DmFailure('group_key');
            }
            const share = wasm(() => this.glue.group_key_share_open(opened?.plaintext ?? new Uint8Array(0), uuidBytes(sender)), 'group_key');
            try {
                const from = uuidText(share.from_user());
                const listed = (await this.rosterOf(ctx, from)).some((device) => uuidText(device.id) === sender && same(device.ik, opened?.ik ?? new Uint8Array(0)));
                wasm(() => {
                    ctx.log.accept_share(share, this.host.user, listed, minuteOf(this.host.now()));
                }, 'group_key');
                const gsk = share.state_key();
                if (gsk !== undefined) {
                    ctx.keys.set(share.epoch(), own(gsk));
                }
                if ((share.parts() & 2) !== 0) {
                    const inbound = wasm(() => share.inbound(), 'group_key');
                    const key = `in/${gid}/${encodeBase64Url(inbound.session_id())}`;
                    const stored = await this.host.store.get('group_sessions', key, readBytes);
                    let kept: Glue.GroupInboundSession = inbound;
                    try {
                        if (stored !== null) {
                            kept = wasm(() => this.glue.GroupInboundSession.restore(stored.value), 'group_key');
                            wasm(() => {
                                kept.absorb(inbound);
                            }, 'group_key');
                        }
                        await this.host.store.put('group_sessions', key, this.host.deviceId(), own(kept.pickle()), stored?.v ?? 0);
                    } finally {
                        release(kept);
                    }
                }
                await this.save(ctx);
            } finally {
                release(share);
            }
        } finally {
            opened?.plaintext.fill(0);
            release(view);
        }
    }

    async processCopies(): Promise<number> {
        if ((await this.host.loadDevice()) === null) {
            return 0;
        }
        const device = uuidText(this.host.deviceId());
        let count = 0;
        for (let page = 0; page < COPY_PAGES; page += 1) {
            const body = await this.host.ok('GET', `/j/dm/groups/copies/${device}`);
            const items = listOf(body, 'items', 1000);
            if (items.length === 0) {
                break;
            }
            const ids: string[] = [];
            for (const item of items) {
                ids.push(stringField(item, 'id', UUID_TEXT));
                try {
                    await this.acceptCopy(item);
                    count += 1;
                } catch (error) {
                    if (error instanceof DmFailure && (error.code === 'network' || error.code === 'rate_limited')) {
                        throw error;
                    }
                }
            }
            await this.saveSeen();
            await this.host.ok('POST', `/j/dm/groups/copies/${device}/ack`, { ids: ids.slice(0, 1000) });
            if (Reflect.get(body as object, 'more') !== true) {
                break;
            }
        }
        return count;
    }

    private async loadState(ctx: GroupCtx): Promise<void> {
        if (ctx.family !== FAMILY_GROUP) {
            return;
        }
        const body = await this.host.ok('GET', `/j/dm/groups/${ctx.gid}/state`);
        const state: unknown = Reflect.get(body as object, 'state');
        if (state === null || state === undefined) {
            return;
        }
        const e = intField(state, 'e', 0xffff_ffff);
        const gsk = ctx.keys.get(e);
        if (gsk === undefined) {
            return;
        }
        const sealed = bytesField(state, 'state', 2105, 2105);
        const view = wasm(() => this.glue.group_state_open(Uint8Array.from(gsk), sealed, ctx.id, e), 'group_state');
        try {
            wasm(() => {
                ctx.log.check_state(view, ctx.state?.version ?? 0);
            }, 'group_state');
            ctx.state = { version: view.state_version(), name: view.name(), topic: view.topic(), content: own(view.content()), signature: own(view.signature()) };
        } finally {
            release(view);
        }
    }

    private holdsState(ctx: GroupCtx): boolean {
        const e = ctx.log.epoch();
        return ctx.family === FAMILY_CREW || (ctx.keys.has(e) && ctx.state !== null);
    }

    private async rotate(ctx: GroupCtx): Promise<boolean> {
        if (!ctx.summary.member || !this.holdsState(ctx) || !this.listed(ctx, this.me)) {
            return false;
        }
        const users = this.recipients(ctx);
        const membersBytes = concat(users.map((user) => uuidBytes(user)));
        const epoch = ctx.log.epoch() + 1;
        const current = ctx.log.current();
        const floor = current?.minute() ?? 0;
        release(current);
        const minute = Math.max(minuteOf(this.host.now()), floor);
        const gsk = ctx.family === FAMILY_GROUP ? own(this.glue.group_new_state_key()) : null;
        const opened = await this.host.ownIdentity();
        try {
            const record = own(wasm(() => opened.identity.group_epoch(ctx.id, ctx.family, epoch, gsk === null ? undefined : Uint8Array.from(gsk), ctx.log.seq(), membersBytes, minute), 'group_epoch'));
            let sealedState: string | null = null;
            if (gsk !== null && ctx.state !== null) {
                const state = ctx.state;
                const view = wasm(() => this.glue.SignedStateView.from_parts(state.content, state.signature), 'group_state');
                try {
                    sealedState = encodeBase64Url(wasm(() => this.glue.group_state_seal(Uint8Array.from(gsk), epoch, view), 'group_state'));
                } finally {
                    release(view);
                }
            }
            for (let attempt = 0; attempt < 2; attempt += 1) {
                const targets = await this.devicesOf(ctx, users);
                const copies = gsk === null ? [] : await this.seal(ctx, targets, (target) => own(this.glue.group_state_key_share(ctx.id, epoch, this.host.user, uuidBytes(target.user), Uint8Array.from(gsk))), true);
                const reply = await this.host.call('POST', `/j/dm/groups/${ctx.gid}/epochs`, {
                    device: uuidText(this.host.deviceId()),
                    record: encodeBase64Url(concat([record, own(this.glue.group_members(membersBytes))])),
                    state: sealedState,
                    devices: targets.map((target) => uuidText(target.device.id)),
                    key_copies: copies,
                });
                if (reply.status >= 200 && reply.status <= 299) {
                    release(wasm(() => ctx.log.push_epoch(record, membersBytes), 'group_epoch'));
                    await this.rememberEpoch(ctx.gid, { record, members: membersBytes });
                    if (gsk !== null) {
                        ctx.keys.set(epoch, gsk);
                    }
                    await this.host.store.remove('group_outbound', ctx.gid);
                    await this.save(ctx);
                    return true;
                }
                const code = errorCode(reply.body);
                if (code !== 'group_devices_changed' && code !== 'dm_devices_changed') {
                    return false;
                }
            }
            return false;
        } finally {
            release(opened.identity, opened.view);
        }
    }

    private view(ctx: GroupCtx, state: GroupView['state']): GroupView {
        return { state, name: ctx.state?.name ?? null, topic: ctx.state?.topic ?? null, epoch: ctx.log.epoch(), role: ctx.log.role(this.host.user) };
    }

    private keyState(ctx: GroupCtx): GroupView['state'] {
        const current = ctx.log.current();
        try {
            if (current === undefined || !current.lists(this.host.user)) {
                return 'waiting_key';
            }
        } finally {
            release(current);
        }
        return ctx.family === FAMILY_GROUP && !ctx.keys.has(ctx.log.epoch()) ? 'waiting_key' : 'ok';
    }

    async rotateDue(): Promise<number> {
        if ((await this.host.loadDevice()) === null) {
            return 0;
        }
        let rotated = 0;
        for (const item of (await this.host.store.list('groups', '', shapedRecord)).slice(0, KEEPER_GROUPS)) {
            if (!GID.test(item.id)) {
                continue;
            }
            const summary = await this.summary(item.id).catch(() => null);
            if (summary === null || !summary.member || !summary.rotationDue) {
                continue;
            }
            const view = await this.sync(item.id, true).catch(() => null);
            if (view !== null && view.state !== 'failed' && view.state !== 'no_device') {
                rotated += 1;
            }
        }
        return rotated;
    }

    async sync(gid: string, rotate: boolean, force = false): Promise<GroupView> {
        if ((await this.host.loadDevice()) === null) {
            return { state: 'no_device', name: null, topic: null, epoch: 0, role: 0 };
        }
        await this.processCopies();
        let ctx: GroupCtx;
        try {
            ctx = await this.context(gid);
            await this.loadState(ctx);
        } catch (error) {
            if (error instanceof DmFailure && (error.code === 'network' || error.code === 'rate_limited' || error.code === 'not_found')) {
                throw error;
            }
            return { state: 'failed', name: null, topic: null, epoch: 0, role: 0 };
        }
        if (rotate && (ctx.summary.rotationDue || ctx.log.epoch() === 0 || force) && (await this.rotate(ctx))) {
            this.contexts.delete(gid);
            release(ctx.log);
            ctx = await this.context(gid);
            await this.loadState(ctx);
        }
        await this.save(ctx);
        return this.view(ctx, this.keyState(ctx));
    }

    private async decryptItem(ctx: GroupCtx, item: unknown): Promise<StoredGroupMessage> {
        const dxgm = bytesField(item, 'dxgm', 79, 22_094);
        const cf = bytesField(item, 'c_f', 32, 32);
        const header = wasm(() => this.glue.dxgm_parse(dxgm), 'group_header');
        let key: string;
        try {
            key = `in/${ctx.gid}/${encodeBase64Url(header.session_id())}`;
        } finally {
            release(header);
        }
        const stored = await this.host.store.get('group_sessions', key, readBytes);
        if (stored === null) {
            throw new DmFailure('group_waiting');
        }
        const session = wasm(() => this.glue.GroupInboundSession.restore(stored.value), 'group_key');
        try {
            const opened = wasm(() => session.decrypt(dxgm, cf), 'decrypt');
            try {
                if (opened.index() === session.first_known_index()) {
                    session.advance_to(opened.index() + 1);
                }
                await this.host.store.put('group_sessions', key, this.host.deviceId(), own(session.pickle()), stored.v);
                const from = uuidText(opened.from_user());
                const rt: unknown = Reflect.get(item as object, 'rt');
                return {
                    id: hex(opened.message_id()),
                    mine: from === this.me,
                    seq: intField(item, 'seq'),
                    sentAt: Number(opened.sent_at()),
                    minute: intField(item, 'minute'),
                    text: opened.text(),
                    state: from === this.me ? 'sent' : 'received',
                    clientId: null,
                    from,
                    fromName: ctx.members.get(from)?.username || null,
                    e: opened.epoch(),
                    record: own(opened.record()),
                    fk: own(opened.fk()),
                    cf,
                    rt: typeof rt === 'string' ? bytesField(item, 'rt', 32, 32) : null,
                    fromDevice: uuidText(opened.sender_device()),
                    outgoing: null,
                };
            } finally {
                release(opened);
            }
        } finally {
            release(session);
        }
    }

    private async keepMessage(gid: string, message: StoredGroupMessage): Promise<void> {
        const previous = await this.host.store.get('group_messages', `${gid}/${message.id}`, readGroupMessage);
        await this.host.store.put('group_messages', `${gid}/${message.id}`, this.host.deviceId(), message, previous?.v ?? 0);
    }

    async receive(gid: string): Promise<number> {
        if ((await this.host.loadDevice()) === null) {
            return 0;
        }
        const ctx = await this.context(gid);
        const device = uuidText(this.host.deviceId());
        let count = 0;
        let after: number | null = null;
        for (let page = 0; page < MESSAGE_PAGES; page += 1) {
            const reply = await this.host.call('GET', after === null ? `/j/dm/groups/${gid}/messages/${device}` : `/j/dm/groups/${gid}/messages/${device}/after/${String(after)}`);
            if (reply.status === 404 || reply.status === 403) {
                return count;
            }
            if (reply.status < 200 || reply.status > 299) {
                throw new DmFailure(errorCode(reply.body));
            }
            const items = listOf(reply.body, 'items', 500);
            for (const item of items) {
                count += 1;
                try {
                    await this.keepMessage(gid, await this.decryptItem(ctx, item));
                } catch (error) {
                    const seq = intField(item, 'seq');
                    if (error instanceof DmFailure && error.code === 'group_waiting') {
                        await this.host.store.put('group_pending', `${gid}/${String(seq).padStart(20, '0')}`, this.host.deviceId(), { at: this.host.now(), item } satisfies PendingItem, 0).catch(() => 0);
                    } else {
                        await this.keepMessage(gid, this.unreadable(item, seq));
                    }
                }
            }
            const last = intField(reply.body, 'last_seq');
            const cursor: unknown = Reflect.get(reply.body as object, 'cursor');
            if (last > (typeof cursor === 'number' ? cursor : 0)) {
                await this.host.ok('PUT', `/j/dm/groups/${gid}/cursor`, { device, seq: last });
            }
            if (Reflect.get(reply.body as object, 'more') !== true || items.length === 0) {
                break;
            }
            after = last;
        }
        for (const pending of await this.host.store.list('group_pending', `${gid}/`, readPending)) {
            try {
                await this.keepMessage(gid, await this.decryptItem(ctx, pending.value.item));
                await this.host.store.remove('group_pending', pending.id);
            } catch (error) {
                if (!(error instanceof DmFailure && error.code === 'group_waiting') || this.host.now() - pending.value.at > PENDING_MS) {
                    const seq = typeof Reflect.get(pending.value.item as object, 'seq') === 'number' ? (Reflect.get(pending.value.item as object, 'seq') as number) : null;
                    await this.keepMessage(gid, this.unreadable(pending.value.item, seq));
                    await this.host.store.remove('group_pending', pending.id);
                }
            }
        }
        return count;
    }

    private unreadable(item: unknown, seq: number | null): StoredGroupMessage {
        const minute: unknown = typeof item === 'object' && item !== null ? Reflect.get(item, 'minute') : null;
        return { id: hex(this.host.random(16)), mine: false, seq, sentAt: this.host.now(), minute: typeof minute === 'number' ? minute : null, text: null, state: 'unreadable', clientId: null, from: null, fromName: null, e: 0, record: null, fk: null, cf: null, rt: null, fromDevice: null, outgoing: null };
    }

    async history(gid: string): Promise<GroupMessage[]> {
        const items = await this.host.store.list('group_messages', `${gid}/`, readGroupMessage);
        return items
            .map((item) => item.value)
            .sort((a, b) => (a.seq ?? Number.MAX_SAFE_INTEGER) - (b.seq ?? Number.MAX_SAFE_INTEGER) || a.sentAt - b.sentAt)
            .slice(-HISTORY_MAX)
            .map((item): GroupMessage => ({ id: item.id, mine: item.mine, seq: item.seq, sentAt: item.sentAt, minute: item.minute, text: item.text, state: item.state, clientId: item.clientId, from: item.fromName }));
    }

    private async heldOutside(ctx: GroupCtx, devices: Uint8Array<ArrayBuffer>): Promise<boolean> {
        const stored = await this.host.store.get('group_outbound', ctx.gid, readBytes);
        if (stored === null) {
            return false;
        }
        const sender = wasm(() => this.glue.GroupSender.restore(stored.value), 'group_key');
        try {
            return sender.epoch() === ctx.log.epoch() && sender.held_outside(devices);
        } finally {
            release(sender);
        }
    }

    private async sender(ctx: GroupCtx, targets: readonly Target[]): Promise<{ readonly sender: Glue.GroupSender; readonly v: number }> {
        const e = ctx.log.epoch();
        const now = minuteOf(this.host.now());
        const devices = concat(targets.map((target) => target.device.id));
        const stored = await this.host.store.get('group_outbound', ctx.gid, readBytes);
        if (stored !== null) {
            const restored = wasm(() => this.glue.GroupSender.restore(stored.value), 'group_key');
            if (restored.epoch() === e && !restored.expired(now) && !restored.held_outside(devices)) {
                return { sender: restored, v: stored.v };
            }
            release(restored);
        }
        const fresh = wasm(() => new this.glue.GroupSender(ctx.id, ctx.family, e, now), 'group_key');
        const v = await this.host.store.put('group_outbound', ctx.gid, this.host.deviceId(), own(fresh.pickle()), stored?.v ?? 0);
        return { sender: fresh, v };
    }

    async send(gid: string, text: string, clientId: string): Promise<{ readonly id: string; readonly state: 'sent' | 'failed'; readonly code: string | null }> {
        if ((await this.host.loadDevice()) === null) {
            throw new DmFailure('dm_no_device');
        }
        const existing = (await this.host.store.list('group_messages', `${gid}/`, readGroupMessage)).find((item) => item.value.clientId === clientId);
        let messageId = existing?.value.id ?? hex(this.host.random(16));
        const sentAt = existing?.value.sentAt ?? this.host.now();
        let code: string | null = null;
        let force = false;
        for (let attempt = 0; attempt < SEND_ATTEMPTS; attempt += 1) {
            this.contexts.get(gid)?.log.free();
            this.contexts.delete(gid);
            const view = await this.sync(gid, true, force);
            force = false;
            if (view.state !== 'ok') {
                code = view.state === 'failed' ? 'group_log' : 'group_rotation_due';
                break;
            }
            const ctx = await this.context(gid);
            const users = this.recipients(ctx);
            if (!users.includes(this.me)) {
                code = 'group_rotation_due';
                break;
            }
            const targets = await this.devicesOf(ctx, users);
            const deviceIds = concat(targets.map((target) => target.device.id));
            if (await this.heldOutside(ctx, deviceIds)) {
                force = true;
                code = 'group_rotation_due';
                continue;
            }
            const { sender, v } = await this.sender(ctx, targets);
            try {
                const missing = new Set(idsOf(wasm(() => sender.missing(deviceIds), 'group_key')));
                const sharing = targets.filter((target) => missing.has(uuidText(target.device.id)));
                const copies = await this.seal(ctx, sharing, (target) => own(wasm(() => sender.share(this.host.user, uuidBytes(target.user), undefined), 'group_key')), false);
                for (const target of sharing) {
                    sender.mark_shared(target.device.id);
                }
                const outgoing = wasm(() => this.glue.outgoing_group_text(unhex(messageId), this.host.user, ctx.id, ctx.log.epoch(), BigInt(sentAt), text), 'dm_too_long');
                let dxgm: Uint8Array<ArrayBuffer>;
                let message: StoredGroupMessage;
                try {
                    dxgm = own(wasm(() => outgoing.encrypt_group(sender, this.host.deviceId(), deviceIds, minuteOf(this.host.now())), 'group_key'));
                    message = { id: messageId, mine: true, seq: null, sentAt, minute: null, text, state: 'sending', clientId, from: this.me, fromName: null, e: ctx.log.epoch(), record: own(outgoing.record()), fk: own(outgoing.fk()), cf: own(outgoing.c_f()), rt: null, fromDevice: uuidText(this.host.deviceId()), outgoing: { dxgm, devices: targets.map((target) => uuidText(target.device.id)), copies } };
                } finally {
                    release(outgoing);
                }
                await this.host.store.put('group_outbound', gid, this.host.deviceId(), own(sender.pickle()), v);
                await this.keepMessage(gid, message);
                const reply = await this.host.call('POST', `/j/dm/groups/${gid}/messages`, {
                    client_id: clientId,
                    device: uuidText(this.host.deviceId()),
                    e: message.e,
                    devices: message.outgoing?.devices ?? [],
                    key_copies: copies,
                    dxgm: encodeBase64Url(dxgm),
                    c_f: encodeBase64Url(message.cf ?? new Uint8Array(32)),
                    photos: [],
                });
                if (reply.status >= 200 && reply.status <= 299) {
                    await this.keepMessage(gid, { ...message, state: 'sent', seq: intField(reply.body, 'seq'), minute: intField(reply.body, 'minute'), outgoing: null });
                    return { id: messageId, state: 'sent', code: null };
                }
                code = reply.status === 0 || reply.status >= 500 ? 'network' : errorCode(reply.body);
                await this.host.store.remove('group_outbound', gid);
                await this.host.store.remove('group_messages', `${gid}/${messageId}`);
                messageId = hex(this.host.random(16));
                if (code !== 'group_rotation_due' && code !== 'group_devices_changed' && code !== 'group_state_reused' && code !== 'group_epoch_conflict') {
                    break;
                }
                force = code === 'group_rotation_due';
            } finally {
                release(sender);
            }
        }
        await this.keepMessage(gid, { id: messageId, mine: true, seq: null, sentAt, minute: null, text, state: 'failed', clientId, from: this.me, fromName: null, e: 0, record: null, fk: null, cf: null, rt: null, fromDevice: null, outgoing: null });
        return { id: messageId, state: 'failed', code };
    }

    async drop(gid: string, id: string): Promise<void> {
        const stored = await this.host.store.get('group_messages', `${gid}/${id}`, readGroupMessage);
        if (stored === null || !stored.value.mine || stored.value.state !== 'failed') {
            throw new DmFailure('dm_header');
        }
        await this.host.store.remove('group_messages', `${gid}/${id}`);
    }

    async create(name: string, topic: string, friends: readonly string[]): Promise<string> {
        if ((await this.host.loadDevice()) === null) {
            throw new DmFailure('dm_no_device');
        }
        const cleanName = wasm(() => this.glue.group_clean_name(name), 'group_state');
        const cleanTopic = wasm(() => this.glue.group_clean_topic(topic), 'group_state');
        const reserved = await this.host.ok('POST', '/j/dm/groups/reserve', {});
        const gid = stringField(reserved, 'gid', GID);
        const id = gidBytes(gid);
        const opened = await this.host.ownIdentity();
        const identity = await this.host.ok('GET', '/j/dm/identity');
        const myDxid = bytesField(Reflect.get(identity as object, 'identity'), 'dxid', 153, 153);
        const minute = minuteOf(this.host.now());
        const log = wasm(() => new this.glue.GroupLog(FAMILY_GROUP, id, id), 'group_log');
        const gsk = own(this.glue.group_new_state_key());
        try {
            const entry = own(wasm(() => opened.identity.group_log_entry(id, 0n, new Uint8Array(32), minute, ACTION_CREATE, this.host.user, myDxid, ROLE_OWNER), 'group_log'));
            wasm(() => {
                log.push(entry, myDxid);
            }, 'group_log');
            const stateView = wasm(() => opened.identity.sign_group_state(id, 1, 0n, cleanName, cleanTopic, undefined), 'group_state');
            let sealed: Uint8Array<ArrayBuffer>;
            let state: StoredState;
            try {
                sealed = own(wasm(() => this.glue.group_state_seal(Uint8Array.from(gsk), 1, stateView), 'group_state'));
                state = { version: 1, name: stateView.name(), topic: stateView.topic(), content: own(stateView.content()), signature: own(stateView.signature()) };
            } finally {
                release(stateView);
            }
            const members = Uint8Array.from(this.host.user);
            const record = own(wasm(() => opened.identity.group_epoch(id, FAMILY_GROUP, 1, Uint8Array.from(gsk), 0n, members, minute), 'group_epoch'));
            const mine = uuidText(this.host.deviceId());
            const targets = (await this.host.ownDevices()).filter((device) => uuidText(device.id) !== mine).map((device) => ({ user: this.me, device }));
            const ctx: GroupCtx = { gid, id, family: FAMILY_GROUP, tag: null, log, keys: new Map([[1, gsk]]), members: new Map(), summary: { family: FAMILY_GROUP, tag: null, role: 'owner', member: true, rotationDue: false, epoch: 1, stateVersion: 1 }, state, stored: 0 };
            const copies = await this.seal(ctx, targets, (target) => own(this.glue.group_state_key_share(id, 1, this.host.user, uuidBytes(target.user), Uint8Array.from(gsk))), true);
            await this.host.ok('POST', '/j/dm/groups', {
                gid,
                ticket: stringField(reserved, 'ticket', /^[A-Za-z0-9_-]{43}$/),
                expires: intField(reserved, 'expires'),
                device: mine,
                log: [encodeBase64Url(entry)],
                adds: [],
                state: encodeBase64Url(sealed),
                epoch: encodeBase64Url(concat([record, own(this.glue.group_members(members))])),
                devices: targets.map((target) => uuidText(target.device.id)),
                key_copies: copies,
            });
            release(wasm(() => log.push_epoch(record, members), 'group_epoch'));
            this.epochs.set(gid, { current: { record, members }, previous: null });
            const value: GroupRecord = { checkpoint: own(log.checkpoint()), current: { record, members }, previous: null, keys: [{ e: 1, gsk }], state };
            await this.host.store.put('groups', gid, ZERO_DEVICE, value, 0);
        } finally {
            release(log, opened.identity, opened.view);
        }
        for (const friend of friends) {
            await this.member(gid, 'add', friend).catch(() => null);
        }
        if (friends.length > 0) {
            this.close();
            await this.sync(gid, true).catch(() => null);
        }
        return gid;
    }

    async member(gid: string, action: GroupMemberAction, username: string): Promise<'added' | 'invited' | 'done'> {
        if ((await this.host.loadDevice()) === null) {
            throw new DmFailure('dm_no_device');
        }
        const ctx = await this.context(gid);
        if (ctx.family !== FAMILY_GROUP) {
            throw new DmFailure('group_log');
        }
        let subject: Uint8Array<ArrayBuffer>;
        let dxid: Uint8Array<ArrayBuffer> | undefined;
        if (action === 'add' || action === 'reaffirm') {
            const reply = await this.host.call('GET', `/j/dm/friends/${username}/identity`);
            const body = reply.status === 200 ? reply.body : await this.host.ok('GET', `/j/dm/users/${username}/identity`);
            subject = uuidBytes(stringField(body, 'user_id', UUID_TEXT));
            dxid = bytesField(body, 'dxid', 153, 153);
        } else if (action === 'leave' || action === 'delete') {
            subject = Uint8Array.from(this.host.user);
        } else {
            const found = [...ctx.members.values()].find((member) => member.username === username);
            if (found === undefined) {
                throw new DmFailure('not_found');
            }
            subject = uuidBytes(found.user);
        }
        const [code, role] = ((): readonly [number, number] => {
            switch (action) {
                case 'add':
                    return [ACTION_ADD, ROLE_MEMBER];
                case 'reaffirm':
                    return [ACTION_REAFFIRM, ROLE_NONE];
                case 'remove':
                case 'leave':
                    return [ACTION_REMOVE, ROLE_NONE];
                case 'admin':
                    return [ACTION_ROLE, ROLE_ADMIN];
                case 'member':
                    return [ACTION_ROLE, ROLE_MEMBER];
                case 'transfer':
                    return [ACTION_TRANSFER, ROLE_OWNER];
                case 'delete':
                    return [ACTION_DELETE, ROLE_NONE];
            }
        })();
        const opened = await this.host.ownIdentity();
        let applied: unknown;
        try {
            const head = ctx.log.seq();
            const entry = own(wasm(() => opened.identity.group_log_entry(ctx.id, head + 1n, ctx.log.head(), minuteOf(this.host.now()), code, subject, dxid, role), 'group_log'));
            applied = await this.host.ok('POST', `/j/dm/groups/${gid}/log`, { head: Number(head), entry: encodeBase64Url(entry) });
            wasm(() => {
                ctx.log.push(entry, dxid);
            }, 'group_log');
        } finally {
            release(opened.identity, opened.view);
        }
        if (action === 'leave' || action === 'delete') {
            for (const item of await this.host.store.list('group_sessions', `in/${gid}/`, readBytes)) {
                await this.host.store.remove('group_sessions', item.id);
            }
            await this.host.store.remove('group_outbound', gid);
            await this.host.store.remove('groups', gid);
            this.contexts.delete(gid);
            release(ctx.log);
            return 'done';
        }
        await this.save(ctx);
        const outcome: unknown = typeof applied === 'object' && applied !== null ? Reflect.get(applied, 'applied') : null;
        if (action === 'add') {
            const direct = typeof outcome === 'object' && outcome !== null && Reflect.get(outcome, 'kind') === 'added' && Reflect.get(outcome, 'direct') === true;
            return direct ? 'added' : 'invited';
        }
        return 'done';
    }

    async edit(gid: string, name: string, topic: string): Promise<void> {
        await this.sync(gid, true);
        const ctx = await this.context(gid);
        const e = ctx.log.epoch();
        const gsk = ctx.keys.get(e);
        if (ctx.family !== FAMILY_GROUP || gsk === undefined || ctx.state === null) {
            throw new DmFailure('group_state');
        }
        const opened = await this.host.ownIdentity();
        try {
            const version = ctx.state.version + 1;
            const view = wasm(() => opened.identity.sign_group_state(ctx.id, version, ctx.log.seq(), name, topic, undefined), 'group_state');
            try {
                const sealed = own(wasm(() => this.glue.group_state_seal(Uint8Array.from(gsk), e, view), 'group_state'));
                await this.host.ok('PUT', `/j/dm/groups/${gid}/state`, { state_version: version, state: encodeBase64Url(sealed) });
                ctx.state = { version, name: view.name(), topic: view.topic(), content: own(view.content()), signature: own(view.signature()) };
                await this.save(ctx);
            } finally {
                release(view);
            }
        } finally {
            release(opened.identity, opened.view);
        }
    }

    async report(gid: string, ids: readonly string[], state: boolean): Promise<{ readonly report: 'messages' | 'state'; readonly items: GroupReportItem[] }> {
        if (state) {
            const stored = (await this.host.store.get('groups', gid, shapedRecord))?.value.state ?? null;
            if (stored === null) {
                throw new DmFailure('dm_report_empty');
            }
            const view = wasm(() => this.glue.SignedStateView.from_parts(stored.content, stored.signature), 'group_state');
            try {
                return { report: 'state', items: [{ editor: uuidText(view.editor()), content: encodeBase64Url(stored.content), sig: encodeBase64Url(stored.signature) }] };
            } finally {
                release(view);
            }
        }
        const items: GroupReportItem[] = [];
        for (const id of ids) {
            const message = (await this.host.store.get('group_messages', `${gid}/${id}`, readGroupMessage))?.value;
            if (message === undefined || message.mine || message.record === null || message.fk === null || message.cf === null || message.rt === null || message.seq === null || message.minute === null || message.from === null || message.fromDevice === null || message.e < 1) {
                continue;
            }
            items.push({ seq: message.seq, minute: message.minute, e: message.e, from_user: message.from, from_device: message.fromDevice, record: encodeBase64Url(message.record), fk: encodeBase64Url(message.fk), c_f: encodeBase64Url(message.cf), rt: encodeBase64Url(message.rt) });
        }
        if (items.length === 0) {
            throw new DmFailure('dm_report_empty');
        }
        return { report: 'messages', items };
    }

    async join(gid: string): Promise<void> {
        await this.host.ok('POST', `/j/dm/groups/invites/${gid}/join`, {});
    }

    async names(gids: readonly string[]): Promise<(string | null)[]> {
        if ((await this.host.loadDevice()) === null) {
            return gids.map(() => null);
        }
        await this.processCopies().catch(() => 0);
        const out: (string | null)[] = [];
        for (const gid of gids) {
            try {
                const ctx = await this.context(gid);
                await this.loadState(ctx);
                await this.save(ctx);
                out.push(ctx.state?.name ?? null);
            } catch {
                out.push(null);
            }
        }
        return out;
    }
}

export function memberAction(value: unknown): value is GroupMemberAction {
    return value === 'add' || value === 'remove' || value === 'admin' || value === 'member' || value === 'transfer' || value === 'reaffirm' || value === 'leave' || value === 'delete';
}

