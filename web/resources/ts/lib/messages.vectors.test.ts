import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import * as glue from 'virtual:doxland-messages-glue';
import { beforeAll, describe, expect, it } from 'vitest';

import { fromHex, toHex } from '../test/vectors';

type Row = Record<string, unknown>;

const vectors = JSON.parse(readFileSync(resolve(import.meta.dirname, '../../../../docs/vectors/messages-v1.json'), 'utf8')) as Row;

function rows(value: unknown): Row[] {
    return Array.isArray(value) ? (value as Row[]) : [];
}

function hex(row: Row, key: string): Uint8Array<ArrayBuffer> {
    const value = row[key];
    return fromHex(typeof value === 'string' ? value : '');
}

function num(row: Row, key: string): number {
    const value = row[key];
    return typeof value === 'number' ? value : -1;
}

function section(key: string): Row {
    const value = vectors[key];
    return typeof value === 'object' && value !== null ? (value as Row) : {};
}

async function sealed(ikm: Uint8Array, salt: Uint8Array, info: Uint8Array, nonce: Uint8Array, aad: Uint8Array, plaintext: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
    const base = await crypto.subtle.importKey('raw', Uint8Array.from(ikm), 'HKDF', false, ['deriveKey']);
    const key = await crypto.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: Uint8Array.from(salt), info: Uint8Array.from(info) }, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt']);
    return new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: Uint8Array.from(nonce), additionalData: Uint8Array.from(aad), tagLength: 128 }, key, Uint8Array.from(plaintext)));
}

function code(run: () => unknown): string {
    try {
        run();
        return 'ok';
    } catch (error) {
        return error instanceof Error ? error.message : 'thrown';
    }
}

function identityOf(user: Uint8Array<ArrayBuffer>, version: number, plaintext: Uint8Array<ArrayBuffer>): glue.Identity {
    const draft = new glue.IdentityDraft(user, version, plaintext.slice(0, 32), plaintext.slice(32));
    const view = glue.dxid_parse(draft.dxid(), user);
    draft.free();
    return glue.Identity.open(view, plaintext);
}

beforeAll(() => {
    glue.initSync({ module: readFileSync(resolve(import.meta.dirname, '../../wasm/messages/doxland_messages_bg.wasm')) });
});

describe('messages-v1 vectors through the wasm module and WebCrypto', () => {
    it('reproduces the device store labels', () => {
        const cases = rows(vectors['store']);
        expect(cases.length).toBeGreaterThan(0);
        for (const item of cases) {
            const store = String(item['store']);
            const record = String(item['record']);
            expect(toHex(glue.store_info(hex(item, 'user'), store, record))).toBe(item['info']);
            expect(toHex(glue.store_aad(hex(item, 'user'), hex(item, 'device'), store, record, BigInt(num(item, 'version'))))).toBe(item['aad']);
        }
        expect(code(() => glue.store_info(hex(cases[0] ?? {}, 'user'), 'keys', 'self'))).toBe('dm_header');
    });

    it('builds identities and seals AKI1 with WebCrypto', async () => {
        for (const item of rows(section('identity')['cases'])) {
            const user = hex(item, 'user');
            const version = num(item, 'aik_version');
            const plaintext = hex(item, 'plaintext');
            const draft = new glue.IdentityDraft(user, version, plaintext.slice(0, 32), plaintext.slice(32));
            expect(toHex(draft.dxid())).toBe(item['dxid']);
            expect(toHex(draft.aki1_info())).toBe(item['info']);
            expect(toHex(draft.aki1_aad())).toBe(item['aad']);
            const ct = await sealed(hex(item, 'vk'), user, draft.aki1_info(), hex(item, 'nonce'), draft.aki1_aad(), draft.aki1_plaintext());
            expect(toHex(draft.aki1_assemble(hex(item, 'nonce'), ct))).toBe(item['aki1']);
            draft.free();
            const parsed = glue.aki1_parse(hex(item, 'aki1'));
            expect(parsed.aik_version()).toBe(version);
            parsed.free();
            const view = glue.dxid_parse(hex(item, 'dxid'), user);
            expect(toHex(view.aik_pub())).toBe(item['aik_pub']);
            expect(code(() => glue.Identity.open(view, new Uint8Array(64).fill(7)))).toBe('dm_identity');
            glue.Identity.open(view, plaintext).free();
            view.free();
        }
        const safety = section('identity')['safety_number'] as Row;
        expect(glue.safety_number(hex(safety, 'user_a'), hex(safety, 'aik_a'), hex(safety, 'user_b'), hex(safety, 'aik_b'))).toBe(safety['number']);
    });

    it('opens the recorded Olm conversation to the exact records', () => {
        const olm = section('olm');
        const bob = glue.Device.restore(hex(olm, 'bob_user'), hex(olm, 'bob_device'), new TextEncoder().encode(String(olm['bob_account'])));
        const messages = rows(olm['messages']);
        const first = messages[0] ?? {};
        const inbound = bob.inbound(hex(olm, 'alice_ik'), hex(first, 'olm'));
        const session = inbound.session();
        expect(toHex(inbound.plaintext())).toBe(first['plaintext']);
        expect(code(() => inbound.session())).toBe('dm_session');
        expect(code(() => bob.inbound(hex(olm, 'alice_ik'), hex(first, 'olm')))).toBe('dm_session');
        for (const message of [messages[2] ?? {}, messages[1] ?? {}]) {
            const opened = glue.plaintext_open(session.decrypt(num(message, 'olm_type'), hex(message, 'olm')));
            expect(toHex(opened.record())).toBe(message['record']);
            const record = glue.record_parse(opened.record());
            expect(toHex(record.from_user())).toBe(olm['alice_user']);
            record.free();
            opened.free();
        }
        expect(code(() => session.decrypt(0, hex(messages[1] ?? {}, 'olm')))).toBe('decrypt');
        const alice = glue.Session.restore(new TextEncoder().encode(String(olm['alice_session_after_sending'])));
        for (const reply of rows(olm['replies']).reverse()) {
            expect(toHex(alice.decrypt(num(reply, 'olm_type'), hex(reply, 'olm')))).toBe(reply['plaintext']);
        }
        for (const item of [session, alice, inbound, bob]) {
            item.free();
        }
    });

    it('replays the crew log, verifies epochs and opens grants, AKC1 and CPE1', async () => {
        const crews = section('crews');
        const crew = hex(crews, 'crew');
        const log = new glue.CrewLog(crew);
        for (const item of rows(crews['log'])) {
            log.push(hex(item, 'entry'), undefined);
            expect(toHex(log.head())).toBe(item['hash']);
        }
        expect(toHex(log.checkpoint())).toBe(crews['final_checkpoint']);
        expect(log.deleted()).toBe(true);
        const resumed = glue.CrewLog.resume(hex(crews, 'final_checkpoint'));
        expect(resumed.seq()).toBe(log.seq());
        const epochs = rows(crews['epochs']);
        epochs.forEach((item, index) => {
            const view = glue.epoch_verify(hex(item, 'record'), log);
            expect(toHex(view.kid())).toBe(item['kid']);
            view.free();
            expect(toHex(glue.epoch_kid(hex(item, 'cck'), crew, num(item, 'epoch')))).toBe(item['kid']);
            const previous = epochs[index - 1];
            if (previous !== undefined) {
                expect(toHex(glue.link_open(hex(item, 'link'), crew, num(item, 'epoch'), hex(item, 'cck'), hex(previous, 'kid')))).toBe(previous['cck']);
            }
        });
        const people = rows(crews['people']);
        for (const grant of rows(crews['grants'])) {
            const version = num(grant, 'recipient_aik_version');
            const person = people.find((item) => item['name'] === grant['recipient']) ?? {};
            const plaintext = version === 2 ? hex(crews, 'owner_renewed_plaintext') : hex(person, 'plaintext');
            const epoch = epochs[num(grant, 'epoch') - 1] ?? {};
            const identity = identityOf(hex(grant, 'recipient_user'), version, plaintext);
            expect(toHex(identity.open_grant(hex(grant, 'grant'), crew, num(grant, 'epoch'), hex(epoch, 'kid')))).toBe(epoch['cck']);
            expect(code(() => identity.open_grant(hex(grant, 'grant'), crew, num(grant, 'epoch') + 1, hex(epoch, 'kid')))).toBe('crew_key');
            identity.free();
        }
        for (const key of rows(crews['keys'])) {
            const epoch = epochs[num(key, 'epoch') - 1] ?? {};
            const info = glue.akc1_info(crew, num(key, 'epoch'));
            const aad = glue.akc1_aad(hex(key, 'user'), crew, num(key, 'epoch'), hex(epoch, 'kid'));
            expect(toHex(info)).toBe(key['info']);
            const ct = await sealed(hex(key, 'vk'), hex(key, 'user'), info, hex(key, 'nonce'), aad, hex(epoch, 'cck'));
            expect(toHex(glue.akc1_assemble(num(key, 'epoch'), hex(key, 'nonce'), ct))).toBe(key['akc1']);
        }
        for (const entry of rows(crews['entries'])) {
            const epoch = epochs[num(entry, 'epoch') - 1] ?? {};
            const record = glue.cpe1_record(hex(entry, 'key'), num(entry, 'revision'), hex(entry, 'title_record'));
            expect(toHex(record)).toBe(entry['record']);
            const ct = await sealed(hex(epoch, 'cck'), crew, glue.cpe1_info(hex(entry, 'root'), num(entry, 'epoch')), hex(entry, 'nonce'), glue.cpe1_aad(crew, hex(entry, 'root'), num(entry, 'epoch')), record);
            expect(toHex(glue.cpe1_assemble(num(entry, 'epoch'), hex(entry, 'nonce'), ct))).toBe(entry['cpe1']);
            const opened = glue.cpe1_open_record(record);
            expect(opened.title()).toBe(entry['title']);
            opened.free();
        }
        log.free();
        resumed.free();
    });

    it('refuses every negative case with its code', () => {
        const cases = rows(vectors['negative']);
        expect(cases.length).toBeGreaterThan(9);
        for (const item of cases) {
            const input = hex(item, 'input');
            const outcome = code(() => {
                switch (item['format']) {
                    case 'dxid':
                        return glue.dxid_parse(input, hex(item, 'user'));
                    case 'plaintext':
                        return glue.plaintext_open(input);
                    case 'record':
                        return glue.record_parse(input);
                    default:
                        return glue.dxdm_parse(input);
                }
            });
            expect(outcome === 'ok' ? 'ok' : 'refused', String(item['name'])).toBe('refused');
        }
    });
});
