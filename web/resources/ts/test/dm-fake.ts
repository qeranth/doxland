import type { DmGlue } from '../lib/dm-tasks';

const enc = new TextEncoder();
const dec = new TextDecoder();

function hex(bytes: Uint8Array): string {
    return Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function fromHex(text: string): Uint8Array<ArrayBuffer> {
    return Uint8Array.from({ length: text.length / 2 }, (_, index) => Number.parseInt(text.slice(index * 2, index * 2 + 2), 16));
}

function json(value: unknown): Uint8Array<ArrayBuffer> {
    return enc.encode(JSON.stringify(value));
}

function parse<T>(bytes: Uint8Array): T {
    try {
        return JSON.parse(dec.decode(bytes)) as T;
    } catch {
        throw new Error('dm_header');
    }
}

function mix(bytes: Uint8Array, salt: number): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(32);
    let state = 2166136261 ^ salt;
    for (let round = 0; round < 32; round += 1) {
        for (const byte of bytes) {
            state = Math.imul(state ^ byte ^ round, 16777619) >>> 0;
        }
        out[round] = state & 0xff;
    }
    return out;
}

interface DxidBody {
    readonly user: string;
    readonly version: number;
    readonly aik: string;
    readonly aek: string;
}

interface RosterBody {
    readonly user: string;
    readonly version: number;
    readonly roster: string;
    readonly devices: string;
    readonly sig: string;
}

interface OlmBody {
    readonly sid: string;
    readonly ik: string;
    readonly n: number;
    readonly pt: string;
}

class FakeSession {
    constructor(
        private sid: string,
        private ik: string,
        private sent: number,
        private received: number,
        private confirmed: boolean,
    ) {}

    free(): void {
        return;
    }

    pickle(): Uint8Array {
        return json({ sid: this.sid, ik: this.ik, sent: this.sent, received: this.received, confirmed: this.confirmed });
    }

    session_id(): string {
        return this.sid;
    }

    encrypt(plaintext: Uint8Array): Uint8Array {
        this.sent += 1;
        const body = json({ sid: this.sid, ik: this.ik, n: this.sent, pt: hex(plaintext) } satisfies OlmBody);
        return Uint8Array.of(this.confirmed ? 1 : 0, ...body);
    }

    decrypt(_type: number, olm: Uint8Array): Uint8Array {
        const body = parse<OlmBody>(olm);
        if (body.sid !== this.sid || body.n <= this.received) {
            throw new Error('decrypt');
        }
        this.received = body.n;
        this.confirmed = true;
        return fromHex(body.pt);
    }

    static restore(pickle: Uint8Array): FakeSession {
        const body = parse<{ sid: string; ik: string; sent: number; received: number; confirmed: boolean }>(pickle);
        return new FakeSession(body.sid, body.ik, body.sent, body.received, body.confirmed);
    }
}

class FakeDevice {
    constructor(
        private readonly id: Uint8Array,
        private published = false,
    ) {}

    free(): void {
        return;
    }

    ik(): Uint8Array {
        return mix(this.id, 1);
    }

    sk(): Uint8Array {
        return mix(this.id, 2);
    }

    pickle(): Uint8Array {
        return json({ id: hex(this.id), published: this.published });
    }

    one_time_keys(count: number): Uint8Array {
        return new Uint8Array(count * 102).fill(7);
    }

    fallback_key(): Uint8Array {
        return new Uint8Array(102).fill(9);
    }

    mark_published(): void {
        this.published = true;
    }

    outbound(peerIk: Uint8Array, prekey: Uint8Array): FakeSession {
        return new FakeSession(`${hex(this.ik()).slice(0, 8)}-${hex(peerIk).slice(0, 8)}-${hex(prekey).slice(0, 4)}-${String(Math.random()).slice(2, 8)}`, hex(this.ik()), 0, 0, false);
    }

    inbound(peerIk: Uint8Array, olm: Uint8Array): { session(): FakeSession; plaintext(): Uint8Array; free(): void } {
        const body = parse<OlmBody>(olm);
        if (body.ik !== hex(peerIk)) {
            throw new Error('dm_session');
        }
        const session = new FakeSession(body.sid, hex(this.ik()), 0, body.n, true);
        return { session: () => session, plaintext: () => fromHex(body.pt), free: () => undefined };
    }
}

export function fakeGlue(): DmGlue {
    const glue = {
        initSync: () => undefined,
        store_info: (_user: Uint8Array, store: string, id: string) => enc.encode(`info:${store}:${id}`),
        store_aad: (user: Uint8Array, device: Uint8Array, store: string, id: string, version: bigint) => enc.encode(`aad:${hex(user)}:${hex(device)}:${store}:${id}:${version.toString()}`),
        IdentityDraft: class {
            private readonly aik: Uint8Array;
            private readonly aek: Uint8Array;
            private readonly user: Uint8Array;
            private readonly version: number;
            private readonly seed: Uint8Array;
            private readonly secret: Uint8Array;
            constructor(user: Uint8Array, version: number, seed: Uint8Array, secret: Uint8Array) {
                this.user = Uint8Array.from(user);
                this.version = version;
                this.seed = Uint8Array.from(seed);
                this.secret = Uint8Array.from(secret);
                this.aik = mix(seed, 3);
                this.aek = mix(secret, 4);
            }
            free(): void {
                return;
            }
            aik_pub(): Uint8Array {
                return this.aik;
            }
            aek_pub(): Uint8Array {
                return this.aek;
            }
            dxid(): Uint8Array {
                return json({ user: hex(this.user), version: this.version, aik: hex(this.aik), aek: hex(this.aek) } satisfies DxidBody);
            }
            aki1_info(): Uint8Array {
                return enc.encode(`aki1:${String(this.version)}`);
            }
            aki1_aad(): Uint8Array {
                return enc.encode(`aki1aad:${hex(this.user)}:${hex(this.aik)}`);
            }
            aki1_plaintext(): Uint8Array {
                return Uint8Array.of(...this.seed, ...this.secret);
            }
            aki1_assemble(nonce: Uint8Array, ct: Uint8Array): Uint8Array {
                return json({ version: this.version, nonce: hex(nonce), ct: hex(ct) });
            }
        },
        aki1_parse: (bytes: Uint8Array) => {
            const body = parse<{ version: number; nonce: string; ct: string }>(bytes);
            return { aik_version: () => body.version, nonce: () => fromHex(body.nonce), ciphertext: () => fromHex(body.ct), free: () => undefined };
        },
        dxid_parse: (bytes: Uint8Array, user: Uint8Array) => {
            const body = parse<DxidBody>(bytes);
            if (body.user !== hex(user)) {
                throw new Error('dm_identity');
            }
            return {
                user: () => fromHex(body.user),
                aik_version: () => body.version,
                aik_pub: () => fromHex(body.aik),
                aek_pub: () => fromHex(body.aek),
                aki1_info: () => enc.encode(`aki1:${String(body.version)}`),
                aki1_aad: () => enc.encode(`aki1aad:${body.user}:${body.aik}`),
                free: () => undefined,
            };
        },
        Identity: {
            open: (view: { aik_pub(): Uint8Array; aek_pub(): Uint8Array }, secrets: Uint8Array) => {
                if (hex(mix(secrets.slice(0, 32), 3)) !== hex(view.aik_pub()) || hex(mix(secrets.slice(32), 4)) !== hex(view.aek_pub())) {
                    throw new Error('dm_identity');
                }
                const aik = hex(view.aik_pub());
                return {
                    free: () => undefined,
                    sign_roster: (roster: Uint8Array) => {
                        const body = parse<Omit<RosterBody, 'sig'>>(roster);
                        return json({ ...body, sig: aik });
                    },
                };
            },
        },
        roster_build: (user: Uint8Array, version: number, rosterVersion: bigint, devices: Uint8Array) => json({ user: hex(user), version, roster: rosterVersion.toString(), devices: hex(devices) }),
        roster_verify: (signed: Uint8Array, user: Uint8Array, aik: Uint8Array, version: number, min: bigint) => {
            const body = parse<RosterBody>(signed);
            if (body.user !== hex(user) || body.sig !== hex(aik) || body.version !== version || BigInt(body.roster) < min) {
                throw new Error('dm_roster');
            }
            const devices = fromHex(body.devices);
            const count = devices.length / 84;
            return {
                version: () => BigInt(body.roster),
                count: () => count,
                device_id: (index: number) => devices.slice(index * 84, index * 84 + 16),
                ik: (index: number) => devices.slice(index * 84 + 16, index * 84 + 48),
                sk: (index: number) => devices.slice(index * 84 + 48, index * 84 + 80),
                added_day: (index: number) => new DataView(devices.buffer, index * 84 + 80, 4).getUint32(0),
                free: () => undefined,
            };
        },
        Device: {
            create: (_user: Uint8Array, id: Uint8Array) => new FakeDevice(Uint8Array.from(id)),
            restore: (_user: Uint8Array, _id: Uint8Array, pickle: Uint8Array) => {
                const body = parse<{ id: string; published: boolean }>(pickle);
                return new FakeDevice(fromHex(body.id), body.published);
            },
        },
        Session: { restore: (pickle: Uint8Array) => FakeSession.restore(pickle) },
        prekey_verify: (dxok: Uint8Array) => {
            if (dxok.length !== 102) {
                throw new Error('dm_prekey');
            }
            return { kind: () => 1, key: () => dxok.slice(0, 32), free: () => undefined };
        },
        dxdm_build: (type: number, sender: Uint8Array, olm: Uint8Array) => Uint8Array.of(type, ...sender, ...olm),
        dxdm_parse: (bytes: Uint8Array) => {
            const olm = bytes.slice(17);
            const body = parse<OlmBody>(olm);
            return { olm_type: () => bytes[0] ?? 255, sender_device: () => bytes.slice(1, 17), olm: () => olm, prekey_identity: () => fromHex(body.ik), prekey_session_id: () => body.sid, free: () => undefined };
        },
        record_text: (id: Uint8Array, from: Uint8Array, to: Uint8Array, sent: bigint, text: string) => json({ id: hex(id), from: hex(from), to: hex(to), sent: sent.toString(), text, set: '' }),
        record_photos: (id: Uint8Array, from: Uint8Array, to: Uint8Array, sent: bigint, text: string, set: Uint8Array) => json({ id: hex(id), from: hex(from), to: hex(to), sent: sent.toString(), text, set: hex(set) }),
        plaintext_seal: (fk: Uint8Array, record: Uint8Array) => Uint8Array.of(...fk, ...record),
        plaintext_open: (bytes: Uint8Array) => ({ fk: () => bytes.slice(0, 32), record: () => bytes.slice(32), free: () => undefined }),
        record_parse: (record: Uint8Array) => {
            const body = parse<{ id: string; from: string; to: string; sent: string; text: string; set: string }>(record);
            return { kind: () => (body.set === '' ? 1 : 2), sent_at: () => BigInt(body.sent), message_id: () => fromHex(body.id), from_user: () => fromHex(body.from), to_user: () => fromHex(body.to), text: () => body.text, photo_set: () => fromHex(body.set), free: () => undefined };
        },
        frank: (fk: Uint8Array, record: Uint8Array) => mix(Uint8Array.of(...fk, ...record), 5),
        frank_check: (fk: Uint8Array, record: Uint8Array, cf: Uint8Array) => hex(mix(Uint8Array.of(...fk, ...record), 5)) === hex(cf),
        safety_number: (a: Uint8Array, aikA: Uint8Array, b: Uint8Array, aikB: Uint8Array) =>
            Array.from(mix(Uint8Array.of(...(hex(a) < hex(b) ? [...a, ...aikA, ...b, ...aikB] : [...b, ...aikB, ...a, ...aikA])), 6))
                .map((byte) => String(byte % 10))
                .join('')
                .repeat(2)
                .slice(0, 60),
    };
    return glue as unknown as DmGlue;
}

export interface FakeAccount {
    readonly user: string;
    readonly username: string;
    identity: { dxid: string; aki1: string; version: number; rosterVersion: number; roster: string | null } | null;
    devices: Map<string, { ik: string; sk: string; keys: number }>;
    pending: Map<string, { id: string; conv: string; with: string; seq: number; from_user: string; from_device: string; c_f: string; rt: string; minute: number; dxdm: string }[]>;
}

export interface FakeDmServer {
    readonly accounts: Map<string, FakeAccount>;
    readonly log: string[];
    devicesChangedOnce: boolean;
    tamperFrank: boolean;
    handle(as: string, method: string, path: string, body: unknown): { status: number; body: unknown };
}

export function fakeDmServer(): FakeDmServer {
    const accounts = new Map<string, FakeAccount>();
    let seq = 0;
    let copyId = 0;
    const server: FakeDmServer = {
        accounts,
        log: [],
        devicesChangedOnce: false,
        tamperFrank: false,
        handle(as, method, path, body) {
            server.log.push(`${as} ${method} ${path}`);
            const me = accounts.get(as);
            if (me === undefined) {
                return { status: 401, body: null };
            }
            const field = (name: string): unknown => (typeof body === 'object' && body !== null ? Reflect.get(body, name) : undefined);
            if (path === '/j/dm/identity' && method === 'GET') {
                const identity = me.identity;
                return { status: 200, body: { identity: identity === null ? null : { aik_version: identity.version, roster_version: identity.rosterVersion, dxid: identity.dxid, aki1: identity.aki1, roster: identity.roster, devices: [...me.devices.entries()].map(([device, value]) => ({ device, added_day: 1, last_fetch_day: 20_400, one_time_keys: value.keys, fallback_day: 20_400 })) } } };
            }
            if (path === '/j/dm/identity' && method === 'POST') {
                me.identity = { dxid: String(field('dxid')), aki1: String(field('aki1')), version: 1, rosterVersion: 0, roster: null };
                return { status: 201, body: { aik_version: 1, roster_version: 0 } };
            }
            if (path === '/j/dm/devices' && method === 'POST') {
                if (me.identity === null) {
                    return { status: 409, body: { error: { code: 'dm_identity' } } };
                }
                me.identity.rosterVersion += 1;
                me.identity.roster = String(field('roster'));
                me.devices.set(String(field('device')), { ik: String(field('ik')), sk: String(field('sk')), keys: (field('one_time_keys') as unknown[]).length });
                me.pending.set(String(field('device')), []);
                return { status: 201, body: { roster_version: me.identity.rosterVersion } };
            }
            const userIdentity = /^\/j\/dm\/users\/([A-Za-z0-9_]+)\/identity$/.exec(path);
            if (userIdentity !== null) {
                const other = [...accounts.values()].find((account) => account.username === userIdentity[1]);
                return other?.identity === null || other === undefined ? { status: 403, body: { error: { code: 'dm_not_allowed' } } } : { status: 200, body: { user_id: other.user, aik_version: other.identity.version, dxid: other.identity.dxid, roster: other.identity.roster } };
            }
            const bundle = /^\/j\/dm\/users\/([A-Za-z0-9_]+)\/devices\/([0-9a-f-]+)\/bundle$/.exec(path);
            if (bundle !== null) {
                return { status: 200, body: { device: bundle[2], prekey: 'Bw'.repeat(68) } };
            }
            if (path === '/j/dm/send') {
                const to = [...accounts.values()].find((account) => account.username === field('to'));
                if (to === undefined) {
                    return { status: 403, body: { error: { code: 'dm_not_allowed' } } };
                }
                if (server.devicesChangedOnce) {
                    server.devicesChangedOnce = false;
                    return { status: 409, body: { error: { code: 'dm_devices_changed' } } };
                }
                const envelopes = field('envelopes') as { device: string; dxdm: string }[];
                const sender = envelopes[0] === undefined ? '' : deviceOf(envelopes[0].dxdm);
                const required = [...to.devices.keys(), ...[...me.devices.keys()].filter((device) => device !== sender)];
                const targets = new Set(envelopes.map((item) => item.device));
                if (required.length !== targets.size || !required.every((device) => targets.has(device))) {
                    return { status: 409, body: { error: { code: 'dm_devices_changed' } } };
                }
                seq += 1;
                for (const item of envelopes) {
                    const owner = to.devices.has(item.device) ? to : me;
                    copyId += 1;
                    owner.pending.get(item.device)?.push({
                        id: `00000000-0000-4000-8000-${String(copyId).padStart(12, '0')}`,
                        conv: '11111111-1111-4111-8111-111111111111',
                        with: owner === to ? me.username : to.username,
                        seq,
                        from_user: me.user,
                        from_device: deviceOf(item.dxdm),
                        c_f: server.tamperFrank ? 'B'.repeat(42) + 'A' : String(field('c_f')),
                        rt: 'Q'.repeat(42) + 'A',
                        minute: 29_000_000,
                        dxdm: item.dxdm,
                    });
                }
                return { status: 200, body: { conv: '11111111-1111-4111-8111-111111111111', seq, minute: 29_000_000 } };
            }
            const pending = /^\/j\/dm\/pending\/([0-9a-f-]+)$/.exec(path);
            if (pending !== null) {
                return me.devices.has(pending[1] ?? '') ? { status: 200, body: { items: me.pending.get(pending[1] ?? '') ?? [] } } : { status: 410, body: { error: { code: 'dm_device_removed' } } };
            }
            const ack = /^\/j\/dm\/pending\/([0-9a-f-]+)\/ack$/.exec(path);
            if (ack !== null) {
                const ids = new Set(field('ids') as string[]);
                me.pending.set(ack[1] ?? '', (me.pending.get(ack[1] ?? '') ?? []).filter((item) => !ids.has(item.id)));
                return { status: 200, body: {} };
            }
            return { status: 404, body: { error: { code: 'not_found' } } };
        },
    };
    return server;
}

function deviceOf(dxdm: string): string {
    const bytes = Uint8Array.from(atob(dxdm.replaceAll('-', '+').replaceAll('_', '/') + '='.repeat((4 - (dxdm.length % 4)) % 4)), (char) => char.charCodeAt(0));
    const id = hex(bytes.slice(1, 17));
    return `${id.slice(0, 8)}-${id.slice(8, 12)}-${id.slice(12, 16)}-${id.slice(16, 20)}-${id.slice(20)}`;
}
